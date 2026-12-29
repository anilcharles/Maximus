//! A free-flying first-person camera.

use std::f32::consts::FRAC_PI_2;

use glam::{
    Mat4, Vec3,
    camera::rh::{proj::directx, view},
};

const SPEED: f32 = 4.0;
const FAST_MULTIPLIER: f32 = 4.0;
const SENSITIVITY: f32 = 0.002;
/// Stops just short of straight up or down, where the view would flip.
const MAX_PITCH: f32 = FRAC_PI_2 - 0.01;

#[derive(Clone, Copy)]
pub struct Camera {
    pub position: Vec3,
    yaw: f32,
    pitch: f32,
}

impl Camera {
    pub fn new(position: Vec3, target: Vec3) -> Self {
        let direction = (target - position).normalize();
        Self {
            position,
            yaw: direction.x.atan2(-direction.z),
            pitch: direction.y.asin().clamp(-MAX_PITCH, MAX_PITCH),
        }
    }

    pub fn forward(&self) -> Vec3 {
        let (yaw_sin, yaw_cos) = self.yaw.sin_cos();
        let (pitch_sin, pitch_cos) = self.pitch.sin_cos();
        Vec3::new(yaw_sin * pitch_cos, pitch_sin, -yaw_cos * pitch_cos)
    }

    /// Turns the camera by a mouse movement (right and down are positive).
    pub fn look(&mut self, dx: f32, dy: f32) {
        self.yaw += dx * SENSITIVITY;
        self.pitch = (self.pitch - dy * SENSITIVITY).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Moves the camera. `input` is (right, up, forward), each from -1 to 1.
    pub fn fly(&mut self, input: Vec3, fast: bool, dt: f32) {
        let forward = self.forward();
        let right = forward.cross(Vec3::Y).normalize();
        let direction = right * input.x + Vec3::Y * input.y + forward * input.z;
        let speed = if fast { SPEED * FAST_MULTIPLIER } else { SPEED };
        self.position += direction.normalize_or_zero() * speed * dt;
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        let view = view::look_to_mat4(self.position, self.forward(), Vec3::Y);
        // wgpu uses the same clip space as DirectX. Depth goes from 1 at the closest point to
        // 0 at infinity, which is precise at any distance.
        directx::perspective_infinite_reverse(60f32.to_radians(), aspect, 0.05) * view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> Camera {
        Camera::new(Vec3::ZERO, Vec3::NEG_Z)
    }

    #[test]
    fn starts_facing_the_target() {
        let target = Vec3::new(-3.0, 1.0, 2.0);
        let camera = Camera::new(Vec3::new(1.0, 2.0, 3.0), target);
        let expected = (target - camera.position).normalize();
        assert!(camera.forward().abs_diff_eq(expected, 1e-5));
    }

    #[test]
    fn mouse_right_and_down_turns_right_and_down() {
        let mut camera = camera();
        camera.look(100.0, 100.0);
        assert!(camera.forward().x > 0.0);
        assert!(camera.forward().y < 0.0);
    }

    #[test]
    fn cannot_flip_over() {
        let mut camera = camera();
        camera.look(0.0, -1.0e6);
        assert!(camera.forward().y < 1.0 && camera.forward().z < 0.0);
    }

    #[test]
    fn diagonal_flight_is_not_faster() {
        let mut camera = camera();
        camera.fly(Vec3::new(1.0, 0.0, 1.0), false, 1.0);
        assert!((camera.position.length() - SPEED).abs() < 1e-4);
        assert!(camera.position.x > 0.0 && camera.position.z < 0.0);
    }
}
