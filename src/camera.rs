//! The camera, which flies freely or turns around a point.

use std::f32::consts::FRAC_PI_2;

use glam::{
    EulerRot, Mat4, Quat, Vec2, Vec3,
    camera::rh::{proj::directx, view},
};

/// How far it turns for each step of the mouse, in radians.
pub const SENSITIVITY: f32 = 0.002;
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
    /// Keeps upright lines upright in the picture, also when it looks up or down. See `film`.
    straight: bool,
    /// Sees everything around it, in a picture twice as wide as high. Only the path tracer can.
    panorama: bool,
}

/// The steepest that a camera can look with upright lines staying so. Beyond that, a picture would
/// be stretched too much, so it becomes a usual one.
pub const STEEPEST_STRAIGHT: f32 = std::f32::consts::FRAC_PI_4;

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
            straight: false,
            panorama: false,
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
            straight: false,
            panorama: false,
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

    pub fn with_straight_lines(self, straight: bool) -> Self {
        Self { straight, ..self }
    }

    /// A camera that sees everything around it. The middle of the picture is the
    /// horizon in the direction where it looks.
    pub fn with_panorama(self, panorama: bool) -> Self {
        // For the shaders, which ask how large a pixel is: half the circle is as high as the picture.
        let slope = if panorama { FRAC_PI_2 } else { self.slope };
        Self {
            panorama,
            slope,
            ..self
        }
    }

    pub fn is_panorama(&self) -> bool {
        self.panorama
    }

    /// Standing upright, with the usual lens.
    pub fn upright(self) -> Self {
        Self {
            roll: 0.0,
            straight: false,
            panorama: false,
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
        let plain = |camera: &Self| Self {
            straight: false,
            panorama: false,
            ..camera.with_slope(1.0).with_lens(0.0, 0.0)
        };
        plain(self) == plain(other)
    }

    pub fn forward(&self) -> Vec3 {
        let (yaw_sin, yaw_cos) = self.yaw.sin_cos();
        let (pitch_sin, pitch_cos) = self.pitch.sin_cos();
        Vec3::new(yaw_sin * pitch_cos, pitch_sin, -yaw_cos * pitch_cos)
    }

    /// Which way the film faces. Lines along it stay parallel in the picture, so to keep upright lines
    /// so, a film stays upright and is moved up or down instead, as in a camera for buildings. What is
    /// in the middle of the picture is the same: `forward`.
    pub fn film(&self) -> Vec3 {
        if self.panorama || self.keeps_straight() {
            self.level().forward()
        } else {
            self.forward()
        }
    }

    fn keeps_straight(&self) -> bool {
        self.straight && !self.panorama && self.pitch.abs() <= STEEPEST_STRAIGHT
    }

    /// How far the middle of the picture is above where the film faces, at a distance of 1.
    pub fn rise(&self) -> f32 {
        if self.keeps_straight() {
            self.pitch.tan()
        } else {
            0.0
        }
    }

    /// To the right and up on the film.
    pub fn film_sides(&self) -> [Vec3; 2] {
        if self.panorama || self.keeps_straight() {
            Self {
                roll: 0.0,
                ..self.level()
            }
            .sides()
        } else {
            self.sides()
        }
    }

    /// The direction to a place in the picture, where -1 and 1 are its edges. As far along `film` as 1.
    pub fn ray(&self, place: Vec2, aspect: f32) -> Vec3 {
        let [right, up] = self.film_sides();
        let slopes = self.slopes(aspect);
        self.film() + right * place.x * slopes.x + up * (place.y * slopes.y + self.rise())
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

    /// Which way keys move the camera, at most 1 long. `input` is (right, up, forward), each from
    /// -1 to 1.
    pub fn way(&self, input: Vec3) -> Vec3 {
        let forward = self.forward();
        let right = forward.cross(Vec3::Y).normalize();
        let direction = right * input.x + Vec3::Y * input.y + forward * input.z;
        direction.clamp_length_max(1.0)
    }

    /// From the world to the camera: x is right, y is up and z is towards the viewer.
    pub fn view(&self) -> Mat4 {
        let [_, up] = self.film_sides();
        view::look_to_mat4(self.position, self.film(), up)
    }

    /// How far the edges of the picture are from its center, at a distance of 1.
    pub fn slopes(&self, aspect: f32) -> Vec2 {
        Vec2::new(self.slope * aspect, self.slope)
    }

    /// How far the corners of the picture are at most from where the film faces, at a distance of 1.
    pub fn corner_slope(&self, aspect: f32) -> f32 {
        self.reach(aspect).length()
    }

    /// The same for its sides.
    pub fn reach(&self, aspect: f32) -> Vec2 {
        self.slopes(aspect) + Vec2::new(0.0, self.rise().abs())
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        self.projection(aspect) * self.view()
    }

    /// From the camera to the picture.
    pub fn projection(&self, aspect: f32) -> Mat4 {
        // wgpu uses the same clip space as DirectX. Depth goes from 1 at the closest point to
        // 0 at infinity, which is precise at any distance.
        let mut lens = directx::perspective_infinite_reverse(self.slope.atan() * 2.0, aspect, NEAR);
        lens.z_axis.y += self.rise() / self.slope;
        lens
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
    fn upright_lines_stay_upright() {
        let usual = Camera::new(Vec3::new(1.0, 1.6, 9.0), Vec3::new(-2.0, 5.0, 0.0));
        let straight = usual.with_slope(0.6).with_straight_lines(true);
        let place = |camera: &Camera, point: Vec3| {
            let clip = camera.view_projection(1.5) * point.extend(1.0);
            Vec2::new(clip.x, clip.y) / clip.w
        };
        let (foot, top) = (Vec3::new(-4.0, 0.0, 1.0), Vec3::new(-4.0, 8.0, 1.0));
        assert!((place(&usual, foot).x - place(&usual, top).x).abs() > 0.05);
        assert!((place(&straight, foot).x - place(&straight, top).x).abs() < 1e-5);
        // What it looks at is still in the middle.
        let middle = place(&straight, straight.position + straight.forward() * 7.0);
        assert!(middle.length() < 1e-5);
        // A ray goes to what is drawn there.
        for camera in [usual, straight] {
            let seen = place(&camera, top);
            let along = camera.ray(seen, 1.5).normalize();
            assert!(along.distance((top - camera.position).normalize()) < 1e-5);
        }
        // Looking almost straight up, it would be stretched without end.
        let steep = Camera::new(Vec3::ZERO, Vec3::new(0.0, 5.0, -1.0)).with_straight_lines(true);
        assert_eq!(steep.rise(), 0.0);
        assert!(steep.is_like(&steep.with_straight_lines(false)));
    }

    #[test]
    fn diagonal_flight_is_not_faster() {
        let way = camera().way(Vec3::new(1.0, 0.0, 1.0));
        assert!((way.length() - 1.0).abs() < 1e-4);
        assert!(way.x > 0.0 && way.z < 0.0);
    }
}
