//! The camera, which flies freely or turns around a point.

use std::f32::consts::FRAC_PI_2;

use glam::{
    EulerRot, Mat4, Quat, Vec2, Vec3,
    camera::rh::{proj::directx, view},
};

const SPEED: f32 = 4.0;
const FAST_MULTIPLIER: f32 = 4.0;
const SENSITIVITY: f32 = 0.002;
/// From the bottom of the picture to the top.
pub const FIELD_OF_VIEW: f32 = std::f32::consts::FRAC_PI_3;
/// Anything closer than this is not drawn.
pub const NEAR: f32 = 0.05;
/// Stops just short of straight up or down, where the view would flip.
const MAX_PITCH: f32 = FRAC_PI_2 - 0.01;

#[derive(Clone, Copy, PartialEq)]
pub struct Camera {
    pub position: Vec3,
    yaw: f32,
    pitch: f32,
    /// How far it leans to the left.
    roll: f32,
    /// How far the top of the picture is from its center, at a distance of 1.
    slope: f32,
    /// How wide the hole that light comes through is, in meters, and how far away the picture is
    /// sharp. 0 is as far as what is in its middle. Only with the technique `depthoffield`.
    pub aperture: f32,
    pub focus: f32,
}

/// f/2.8 on a lens that sees as much as `FIELD_OF_VIEW` in front of a film.
const APERTURE: f32 = 0.0207 / 2.8;

impl Camera {
    pub fn new(position: Vec3, target: Vec3) -> Self {
        let direction = (target - position).normalize();
        Self {
            position,
            yaw: direction.x.atan2(-direction.z),
            pitch: direction.y.asin().clamp(-MAX_PITCH, MAX_PITCH),
            roll: 0.0,
            slope: (FIELD_OF_VIEW / 2.0).tan(),
            aperture: APERTURE,
            focus: 0.0,
        }
    }

    /// A camera that was turned around z, then x, then y. Without a turn, it looks along -z.
    pub fn turned(position: Vec3, turn: Quat) -> Self {
        let (y, x, z) = turn.to_euler(EulerRot::YXZ);
        Self {
            position,
            yaw: -y,
            pitch: x.clamp(-MAX_PITCH, MAX_PITCH),
            roll: z,
            slope: (FIELD_OF_VIEW / 2.0).tan(),
            aperture: APERTURE,
            focus: 0.0,
        }
    }

    /// The other way around from `turned`.
    pub fn turn(&self) -> Quat {
        Quat::from_euler(EulerRot::YXZ, -self.yaw, self.pitch, self.roll)
    }

    /// The same camera with another lens. `slope` is how far the top of the picture is from its
    /// center, at a distance of 1.
    pub fn with_slope(self, slope: f32) -> Self {
        Self { slope, ..self }
    }

    pub fn with_lens(self, aperture: f32, focus: f32) -> Self {
        Self {
            aperture,
            focus,
            ..self
        }
    }

    /// Standing upright, with the usual lens.
    pub fn upright(self) -> Self {
        Self {
            roll: 0.0,
            ..self
                .with_slope((FIELD_OF_VIEW / 2.0).tan())
                .with_lens(APERTURE, 0.0)
        }
    }

    /// Looking neither up nor down.
    pub fn level(self) -> Self {
        Self { pitch: 0.0, ..self }
    }

    /// If both are in the same place and look the same way, whatever their lenses.
    pub fn is_like(&self, other: &Self) -> bool {
        let plain = |camera: &Self| camera.with_slope(1.0).with_lens(0.0, 0.0);
        plain(self) == plain(other)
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
        let up = right.cross(self.forward());
        let (sin, cos) = self.roll.sin_cos();
        [right * cos + up * sin, up * cos - right * sin]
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
        let [_, up] = self.sides();
        view::look_to_mat4(self.position, self.forward(), up)
    }

    /// How far the edges of the picture are from its center, at a distance of 1.
    pub fn slopes(&self, aspect: f32) -> Vec2 {
        Vec2::new(self.slope * aspect, self.slope)
    }

    /// How far the corners of the picture are from its center, at a distance of 1.
    pub fn corner_slope(&self, aspect: f32) -> f32 {
        self.slopes(aspect).length()
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        // wgpu uses the same clip space as DirectX. Depth goes from 1 at the closest point to
        // 0 at infinity, which is precise at any distance.
        directx::perspective_infinite_reverse(self.slope.atan() * 2.0, aspect, NEAR) * self.view()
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
