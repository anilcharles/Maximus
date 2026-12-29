//! The camera, which flies freely or turns around a point.

use std::f32::consts::FRAC_PI_2;

use glam::{
    Mat4, Vec2, Vec3,
    camera::rh::{proj::directx, view},
};

const SPEED: f32 = 4.0;
const FAST_MULTIPLIER: f32 = 4.0;
const SENSITIVITY: f32 = 0.002;
/// From the bottom of the picture to the top.
const FIELD_OF_VIEW: f32 = std::f32::consts::FRAC_PI_3;
/// Anything closer than this is not drawn.
pub const NEAR: f32 = 0.05;
/// Stops just short of straight up or down, where the view would flip.
const MAX_PITCH: f32 = FRAC_PI_2 - 0.01;

#[derive(Clone, Copy, PartialEq)]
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

    /// To the right and up in the picture.
    pub fn sides(&self) -> [Vec3; 2] {
        let right = self.forward().cross(Vec3::Y).normalize();
        [right, right.cross(self.forward())]
    }

    /// Turns like `look`, but around the point `distance` in front of the camera.
    pub fn orbit(&mut self, dx: f32, dy: f32, distance: f32) {
        let center = self.position + self.forward() * distance;
        self.look(dx, dy);
        self.position = center - self.forward() * distance;
    }

    /// Moves the camera. `input` is (right, up, forward), each from -1 to 1.
    pub fn fly(&mut self, input: Vec3, fast: bool, dt: f32) {
        let forward = self.forward();
        let right = forward.cross(Vec3::Y).normalize();
        let direction = right * input.x + Vec3::Y * input.y + forward * input.z;
        let speed = if fast { SPEED * FAST_MULTIPLIER } else { SPEED };
        self.position += direction.normalize_or_zero() * speed * dt;
    }

    /// From the world to the camera: x is right, y is up and z is towards the viewer.
    pub fn view(&self) -> Mat4 {
        view::look_to_mat4(self.position, self.forward(), Vec3::Y)
    }

    /// How far the edges of the picture are from its center, at a distance of 1.
    pub fn slopes(&self, aspect: f32) -> Vec2 {
        let up = (FIELD_OF_VIEW / 2.0).tan();
        Vec2::new(up * aspect, up)
    }

    /// How far the corners of the picture are from its center, at a distance of 1.
    pub fn corner_slope(&self, aspect: f32) -> f32 {
        self.slopes(aspect).length()
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        // wgpu uses the same clip space as DirectX. Depth goes from 1 at the closest point to
        // 0 at infinity, which is precise at any distance.
        directx::perspective_infinite_reverse(FIELD_OF_VIEW, aspect, NEAR) * self.view()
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
