//! Water with waves, drawn on the lit picture. See water.wgsl.

use glam::{Mat4, Vec3, Vec4};
use wgpu::TextureView;

use crate::{
    gfx::{self, view},
    profiler::Profiler,
    renderer::{DEPTH_FORMAT, HDR_FORMAT, MOTION_FORMAT},
    scene_data::SceneData,
};

/// Each water has this many squares along its sides, which move up and down. Must match `SIDE` in
/// water.wgsl.
const SIDE: u32 = 160;
/// Must match water.wgsl.
const LIES_FLAT: u32 = 1 << 31;
/// The longest wave in water.wgsl, in meters, and how high all of them together get in a wind of 3
/// meters per second.
const LONGEST: f32 = 9.0;
const HIGHEST: f32 = 0.16;

/// What is drawn of a water.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Seen {
    Nothing,
    /// From so far away that nobody sees the waves move up and down. Their light is still there.
    Flat,
    Waves,
}

/// Where the camera is, and how wide a pixel is there for each meter of distance.
pub struct View {
    pub planes: [Vec4; 6],
    pub position: Vec3,
    pub pixel: f32,
}

impl View {
    /// `wave` is how high waves are, as a part of `HIGHEST`.
    fn sees(&self, water: Mat4, wave: f32) -> Seen {
        let high = HIGHEST * wave;
        let corners = [(-0.5, -0.5), (-0.5, 0.5), (0.5, -0.5), (0.5, 0.5)]
            .map(|(x, z)| water.transform_point3(Vec3::new(x, 0.0, z)));
        let rise = |plane: &Vec4| high * plane.truncate().length();
        let is_behind = |plane: &Vec4| {
            (corners.iter()).all(|corner| plane.dot(corner.extend(1.0)) < -rise(plane))
        };
        if self.planes.iter().any(is_behind) {
            return Seen::Nothing;
        }
        let low = corners.iter().copied().fold(Vec3::INFINITY, Vec3::min);
        let top = corners.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max);
        let distance = self.position.distance(self.position.clamp(low, top));
        // As in water.wgsl, a square of the grid has to be much shorter than a wave.
        let side = water.x_axis.length().max(water.y_axis.length());
        let square = side.max(water.z_axis.length()) / SIDE as f32;
        if LONGEST <= 4.0 * square || high < distance * self.pixel * 0.5 {
            return Seen::Flat;
        }
        Seen::Waves
    }
}

/// The corners of the triangles of a grid, and then of a single square.
fn grid() -> Vec<u32> {
    let squares = |side: u32| {
        (0..side * side).flat_map(move |cell| {
            let first = cell / side * (side + 1) + cell % side;
            let below = first + side + 1;
            [first, below, first + 1, first + 1, below, below + 1]
        })
    };
    squares(SIDE).chain(squares(1)).collect()
}

pub struct Water {
    pipeline: wgpu::RenderPipeline,
    /// Copies of the picture and its depths without water.
    below: TextureView,
    depth_below: TextureView,
    bindings: wgpu::BindGroup,
    grid: wgpu::Buffer,
}

pub struct Inputs<'a> {
    pub data: &'a SceneData,
    pub frame_buffer: &'a wgpu::Buffer,
    pub views: wgpu::BindingResource<'a>,
    pub shadow_map: &'a TextureView,
    pub shadow_sampler: &'a wgpu::Sampler,
    pub linear_sampler: &'a wgpu::Sampler,
    pub environment: &'a TextureView,
    pub environment_sampler: &'a wgpu::Sampler,
    pub cloud_noise: &'a crate::air::CloudNoise,
    pub lit: &'a TextureView,
    pub depth: &'a TextureView,
    pub motion: &'a TextureView,
}

pub fn create_pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let module = gfx::shader(device, "water", include_str!("shaders/water.wgsl"));
    gfx::render_pipeline(
        device,
        "water",
        &module,
        // It is seen from below too.
        Default::default(),
        Some(gfx::closest_wins(DEPTH_FORMAT)),
        &[Some(HDR_FORMAT.into()), Some(MOTION_FORMAT.into())],
    )
}

impl Water {
    pub fn new(device: &wgpu::Device, pipeline: wgpu::RenderPipeline, inputs: &Inputs) -> Self {
        let below = gfx::copy_of(device, "below water", inputs.lit);
        let depth_below = gfx::copy_of(device, "depth below water", inputs.depth);
        let sampler = wgpu::BindingResource::Sampler;
        let bindings = gfx::bind(
            device,
            &pipeline.get_bind_group_layout(0),
            &[
                (0, inputs.frame_buffer.as_entire_binding()),
                (1, inputs.data.waters.as_entire_binding()),
                (2, inputs.data.materials.as_entire_binding()),
                (3, view(&below)),
                (4, view(&depth_below)),
                (5, sampler(inputs.linear_sampler)),
                (6, inputs.views.clone()),
                (7, view(inputs.shadow_map)),
                (8, sampler(inputs.shadow_sampler)),
                (20, view(inputs.environment)),
                (21, sampler(inputs.environment_sampler)),
                (24, view(&inputs.cloud_noise.texture)),
                (25, sampler(&inputs.cloud_noise.sampler)),
            ],
        );
        Self {
            pipeline,
            below,
            depth_below,
            bindings,
            grid: gfx::buffer(device, "water grid", &grid(), wgpu::BufferUsages::INDEX),
        }
    }

    /// `waters` are where they are, and how high their waves are in a wind of 3 meters per second.
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &Inputs,
        view: &View,
        waters: impl Iterator<Item = (Mat4, f32)>,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let seen: Vec<_> = (0..)
            .zip(waters)
            .map(|(number, (water, wave))| (number, view.sees(water, wave)))
            .filter(|(_, seen)| *seen != Seen::Nothing)
            .collect();
        if seen.is_empty() {
            return;
        }
        gfx::copy(encoder, inputs.lit, &self.below);
        gfx::copy(encoder, inputs.depth, &self.depth_below);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("water"),
            color_attachments: &[inputs.lit, inputs.motion].map(gfx::draw_on),
            depth_stencil_attachment: gfx::draw_on_depth(inputs.depth),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.render("water")),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bindings, &[]);
        pass.set_index_buffer(self.grid.slice(..), wgpu::IndexFormat::Uint32);
        let all = SIDE * SIDE * 6;
        for (number, seen) in seen {
            let (indices, number) = match seen {
                Seen::Flat => (all..all + 6, number | LIES_FLAT),
                _ => (0..all, number),
            };
            pass.draw_indexed(indices, 0, number..number + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{camera::Camera, visibility};

    fn view(from: Vec3, to: Vec3) -> View {
        View {
            planes: visibility::planes(Camera::new(from, to).view_projection(1.5)),
            position: from,
            pixel: 0.001,
        }
    }

    #[test]
    fn waves_are_only_drawn_where_they_can_be_seen() {
        let pond = Mat4::from_scale(Vec3::new(30.0, 1.0, 20.0));
        let close = view(Vec3::new(0.0, 2.0, 15.0), Vec3::ZERO);
        assert_eq!(close.sees(pond, 1.0), Seen::Waves);
        // No wind.
        assert_eq!(close.sees(pond, 0.0), Seen::Flat);
        // Each square is longer than a wave.
        assert_eq!(
            close.sees(Mat4::from_scale(Vec3::splat(900.0)), 1.0),
            Seen::Flat
        );
        let far = view(Vec3::new(0.0, 50.0, 900.0), Vec3::ZERO);
        assert_eq!(far.sees(pond, 1.0), Seen::Flat);
        let away = view(Vec3::new(0.0, 2.0, 15.0), Vec3::new(0.0, 2.0, 30.0));
        assert_eq!(away.sees(pond, 1.0), Seen::Nothing);
        // In the middle of it, looking up at the crest of a wave.
        let inside = view(Vec3::new(0.0, 0.01, 0.0), Vec3::new(0.0, 0.01, -5.0));
        assert_eq!(inside.sees(pond, 1.0), Seen::Waves);
    }

    #[test]
    fn a_grid_covers_all_squares() {
        let grid = grid();
        assert_eq!(grid.len() as u32, SIDE * SIDE * 6 + 6);
        let (many, one) = grid.split_at(grid.len() - 6);
        assert_eq!(many.iter().max(), Some(&((SIDE + 1) * (SIDE + 1) - 1)));
        assert_eq!(one, [0, 2, 1, 1, 2, 3]);
    }
}
