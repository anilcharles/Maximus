//! Shadows of the lamps that matter most: the scene as such a lamp sees it, in six directions.

use glam::{Mat4, Vec3, camera::rh};
use wgpu::TextureUsages as Usage;

use crate::{
    camera::Camera,
    profiler::Profiler,
    scene::Light,
    scene_data::SceneData,
    shadows::{self, Caster, FORMAT},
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
        let distance = lamp.position.distance(camera.position);
        // The same up to a few meters, so that lamps in a room don't take turns.
        lamp.color.max_element() / (distance - lamp.range * 0.5).max(3.0).powi(2)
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
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lamp shadows"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: VIEWS as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        Self {
            map: texture.create_view(&Default::default()),
            parts: shadows::layers(&texture),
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

    /// Draws the shadows of the first `count` lamps that were chosen.
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        caster: &Caster,
        data: &SceneData,
        visibility: &Visibility,
        count: usize,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let last = count * FACES;
        for index in 0..last {
            // Timed as one, from the first to the last.
            let timer = (profiler.as_mut())
                .and_then(|timer| timer.render_part("lamp shadows", index == 0, index + 1 == last));
            caster.draw(
                encoder,
                "lamp shadows",
                &self.parts[index],
                &self.bindings[index],
                (data, visibility, FIRST_LAMP_VIEW + index),
                None,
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
    use glam::vec3;

    fn lamp(x: f32, strength: f32) -> Light {
        Light {
            position: vec3(x, 1.0, 0.0),
            color: Vec3::splat(strength),
            range: 10.0,
            size: 0.0,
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
