//! Shadows of the lamps that matter most: the scene as such a lamp sees it, in six directions.

use std::f32::consts::FRAC_PI_2;

use glam::{Mat4, Vec3, camera::rh};

use crate::{
    camera::Camera,
    profiler::Profiler,
    scene::{Beam, Light},
    scene_data::SceneData,
    shadows::{self, Caster},
    visibility::{FIRST_LAMP_VIEW, Visibility},
};

/// How many lamps can cast shadows at once. Must match `SHADOWED_LAMPS` in common.wgsl.
pub const LAMPS: usize = 2;
/// One for each side of a cube around the lamp.
pub const FACES: usize = 6;
pub const VIEWS: usize = LAMPS * FACES;
/// The width and height of each side, in texels.
const SIZE: u32 = 1024;
/// Nothing closer to the lamp than this casts a shadow.
const NEAR: f32 = 0.05;
/// How many texels a side sees beyond its edges, so that soft edges don't stop there.
const BORDER: f32 = 4.0;
/// Which way each side looks, and which way is up there. Must match `lamp_visibility` in
/// lighting.wgsl.
const DIRECTIONS: [(Vec3, Vec3); FACES] = [
    (Vec3::X, Vec3::Y),
    (Vec3::NEG_X, Vec3::Y),
    (Vec3::Y, Vec3::Z),
    (Vec3::NEG_Y, Vec3::Z),
    (Vec3::Z, Vec3::Y),
    (Vec3::NEG_Z, Vec3::Y),
];

/// Stands for no lamp. Must match the check in lighting.wgsl.
pub const NONE: u32 = u32::MAX;

/// The lamps that light most of what is around the camera.
pub fn choose(lamps: &[Light], camera: &Camera) -> [u32; LAMPS] {
    let strength = |lamp: &Light| {
        let (middle, radius) = lit_ball(lamp);
        if (middle - camera.position).dot(camera.forward()) < -radius {
            // It only lights what is behind the camera.
            return 0.0;
        }
        let distance = middle.distance(camera.position);
        // The same up to a few meters, so that lamps in a room don't take turns.
        lamp.color.max_element() / (distance - radius * 0.5).max(3.0).powi(2)
    };
    let mut order: Vec<_> = (0..lamps.len()).collect();
    let count = LAMPS.min(order.len());
    if count == 0 {
        return [NONE; LAMPS];
    }
    let by_strength = |a: &usize, b: &usize| {
        strength(&lamps[*b])
            .total_cmp(&strength(&lamps[*a]))
            .then(a.cmp(b))
    };
    order.select_nth_unstable_by(count - 1, by_strength);
    let mut chosen = [NONE; LAMPS];
    order.truncate(count);
    order.sort_unstable();
    for (place, index) in chosen.iter_mut().zip(order) {
        *place = index as u32;
    }
    chosen
}

/// A ball around everything that a lamp lights: its middle and its radius.
fn lit_ball(lamp: &Light) -> (Vec3, f32) {
    let Beam::Cone { angle, .. } = lamp.beam else {
        return (lamp.position, lamp.range);
    };
    let (sin, cos) = (angle * 0.5).sin_cos();
    let (ahead, radius) = match cos > sin {
        // Through the lamp and the far edge of the cone.
        true => (0.5 / cos, 0.5 / cos),
        false => (cos, sin),
    };
    let way = lamp.turn * Vec3::NEG_Z;
    (
        lamp.position + way * (ahead * lamp.range),
        radius * lamp.range,
    )
}

/// One bit for each side that gets some of the lamp's light.
pub fn lit_sides(lamp: &Light) -> u32 {
    let half = match lamp.beam {
        Beam::AllAround => return (1 << FACES) - 1,
        Beam::Cone { angle, .. } => angle * 0.5,
        Beam::Rectangle { .. } => FRAC_PI_2,
    };
    let way = lamp.turn * Vec3::NEG_Z;
    // From the middle of a side to its corners, with a little more for its border.
    let corner = 2_f32.sqrt().atan() + 0.01;
    let sides = DIRECTIONS.iter().enumerate();
    sides
        .filter(|(_, (along, _))| along.angle_between(way) < half + corner)
        .fold(0, |lit, (side, _)| lit | 1 << side)
}

/// What the lamp sees on each side.
pub fn views(lamp: &Light) -> [Mat4; FACES] {
    let slope = 1.0 + 2.0 * BORDER / SIZE as f32;
    let far = lamp.range.max(NEAR * 2.0);
    let projection = rh::proj::directx::perspective(2.0 * slope.atan(), 1.0, NEAR, far);
    DIRECTIONS.map(|(along, up)| projection * rh::view::look_to_mat4(lamp.position, along, up))
}

pub struct LampShadows {
    /// All sides of all lamps, for the lighting to read.
    pub map: wgpu::TextureView,
    parts: Vec<wgpu::TextureView>,
    bindings: Vec<shadows::Bindings>,
}

impl LampShadows {
    /// Without `on` it takes almost no memory, and must not be drawn.
    pub fn new(
        device: &wgpu::Device,
        caster: &Caster,
        frame_buffer: &wgpu::Buffer,
        data: &SceneData,
        visibility: &Visibility,
        on: bool,
    ) -> Self {
        let size = if on { SIZE } else { 1 };
        let (_, map, parts) = shadows::layers(device, "lamp shadows", size, VIEWS);
        Self {
            map,
            parts,
            bindings: bind(device, caster, frame_buffer, data, visibility),
        }
    }

    pub fn is_on(&self) -> bool {
        self.map.texture().width() > 1
    }

    /// Call when `data` and `visibility` have new buffers.
    pub fn objects_replaced(
        &mut self,
        device: &wgpu::Device,
        caster: &Caster,
        frame_buffer: &wgpu::Buffer,
        data: &SceneData,
        visibility: &Visibility,
    ) {
        self.bindings = bind(device, caster, frame_buffer, data, visibility);
    }

    /// Draws the shadows of the chosen lamps, on the sides that have a bit in `sides`.
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        caster: &Caster,
        data: &SceneData,
        visibility: &Visibility,
        sides: u32,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let drawn = (0..VIEWS).filter(|index| sides >> index & 1 == 1);
        let (first, last) = (drawn.clone().min(), drawn.clone().max());
        for index in drawn {
            // Timed as one, from the first to the last.
            let timer = (profiler.as_mut()).and_then(|timer| {
                timer.render_part("lamp shadows", Some(index) == first, Some(index) == last)
            });
            caster.draw(
                encoder,
                "lamp shadows",
                (&self.parts[index], None),
                &self.bindings[index],
                (data, visibility, FIRST_LAMP_VIEW + index, None),
                timer,
            );
        }
    }
}

fn bind(
    device: &wgpu::Device,
    caster: &Caster,
    frame_buffer: &wgpu::Buffer,
    data: &SceneData,
    visibility: &Visibility,
) -> Vec<shadows::Bindings> {
    (0..VIEWS)
        .map(|index| {
            let view = FIRST_LAMP_VIEW + index;
            caster.bind(device, frame_buffer, data, visibility, view)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Quat, vec3};

    fn lamp(x: f32, strength: f32) -> Light {
        Light {
            position: vec3(x, 1.0, 0.0),
            color: Vec3::splat(strength),
            range: 10.0,
            size: 0.0,
            beam: Beam::AllAround,
            turn: Quat::IDENTITY,
            motion: None,
            keys: None,
        }
    }

    #[test]
    fn every_direction_is_on_a_side() {
        let lamp = lamp(3.0, 1.0);
        for direction in [
            vec3(1.0, 0.9, -0.9),
            vec3(-0.2, -1.0, 0.99),
            vec3(0.3, 0.2, 1.0),
        ] {
            let point = lamp.position + direction * 2.0;
            let seen = views(&lamp).iter().any(|view| {
                let place = *view * point.extend(1.0);
                place.w > 0.0 && place.x.abs() <= place.w && place.y.abs() <= place.w
            });
            assert!(seen, "{direction}");
        }
    }

    #[test]
    fn a_narrow_cone_lights_few_sides() {
        let spot = |turn, angle: f32| Light {
            beam: Beam::Cone {
                angle: angle.to_radians(),
                softness: 0.0,
            },
            turn,
            ..lamp(0.0, 1.0)
        };
        assert_eq!(lit_sides(&lamp(0.0, 1.0)), 0b111111);
        // Only toward -z, and everywhere but behind it.
        assert_eq!(lit_sides(&spot(Quat::IDENTITY, 40.0)), 0b100000);
        assert_eq!(lit_sides(&spot(Quat::IDENTITY, 120.0)), 0b101111);
        // One that lights only what is behind the camera needs no shadows.
        let camera = Camera::new(Vec3::ZERO, Vec3::NEG_Z);
        let mut behind = spot(Quat::from_rotation_y(std::f32::consts::PI), 40.0);
        behind.position.z = 1.0;
        let mut ahead = spot(Quat::IDENTITY, 40.0);
        ahead.color *= 0.01;
        let others = [behind.clone(), behind, ahead.clone(), ahead];
        assert_eq!(choose(&others, &camera), [2, 3]);
    }

    #[test]
    fn the_strongest_lamps_are_chosen() {
        let camera = Camera::new(Vec3::ZERO, Vec3::X);
        assert_eq!(choose(&[], &camera), [NONE; LAMPS]);
        assert_eq!(choose(&[lamp(0.0, 1.0)], &camera), [0, NONE]);
        let lamps = [
            lamp(0.0, 1.0),
            lamp(1.0, 5.0),
            lamp(90.0, 9.0),
            lamp(2.0, 3.0),
        ];
        assert_eq!(choose(&lamps, &camera), [1, 3]);
    }
}
