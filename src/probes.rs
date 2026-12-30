//! Bounced light from probes: points in a grid that know how much light arrives from every
//! direction.
//!
//! From "Dynamic Diffuse Global Illumination with Ray-Traced Irradiance Fields" (Majercik et al.,
//! 2019). In every frame, each probe sends out some rays and mixes what they find with what it
//! knew. The rays look at the probes themselves for light that bounced before, so that after a few
//! frames all bounces are there. How far things are is stored too, so that a probe behind a wall
//! doesn't count.

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat3, Quat, UVec3, Vec3, Vec4};
use wgpu::{BufferUsages, TextureFormat as Format, TextureUsages as Usage};

use crate::{
    bounced_light::{BouncedLight, Moment, Views},
    bvh::Bounds,
    gfx::{self, view},
    profiler::Profiler,
    random::Random,
    scene::Scene,
    tracing::TracedScene,
};

/// The most probes along each axis.
const MOST: UVec3 = UVec3::new(16, 8, 16);
/// How far apart they are, in meters, in a small and in a large scene.
const SPACING: [f32; 2] = [0.5, 1.5];
/// How many directions a probe looks at in each frame. Must match `RAYS` in probes.wgsl.
const RAYS: u32 = 64;
/// The width of the square that holds all directions around a probe, with a border of one texel.
/// Must match the constants in probes.wgsl.
const LIGHT_TILE: u32 = 8;
const DISTANCE_TILE: u32 = 16;
/// How much of what a probe knew stays in each frame.
const MEMORY: f32 = 0.96;
const FORMAT: Format = Format::Rgba16Float;

/// Must match `Volume` in probes.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct VolumeUniform {
    first: [i32; 3],
    memory: f32,
    previous_first: [i32; 3],
    padding_a: u32,
    counts: [u32; 3],
    padding_b: u32,
    spacing: [f32; 3],
    padding_c: u32,
    corner: [f32; 3],
    padding_d: u32,
    rotation: [Vec4; 3],
}

/// Where the probes are.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Volume {
    /// The probe with the number 0, 0, 0, which can be outside.
    corner: Vec3,
    spacing: Vec3,
    counts: UVec3,
    /// The number of the first probe. It moves along with the camera if the scene is too large.
    first: IVec3,
    follows: bool,
}

impl Volume {
    /// Fills a small scene, with every probe in the middle of its part of it. In a large one, the
    /// probes are around the camera.
    fn new(bounds: Bounds, camera: Vec3) -> Self {
        let size = bounds.high - bounds.low;
        let [close, far] = SPACING;
        if size.cmpgt(MOST.as_vec3() * far).any() || !size.is_finite() {
            let volume = Self {
                corner: Vec3::ZERO,
                spacing: Vec3::splat(far),
                counts: MOST,
                first: IVec3::ZERO,
                follows: true,
            };
            return volume.around(camera);
        }
        let counts = (size / close)
            .ceil()
            .as_uvec3()
            .clamp(UVec3::splat(2), MOST);
        let spacing = (size / counts.as_vec3()).max(Vec3::splat(0.1));
        Self {
            corner: bounds.low + spacing * 0.5,
            spacing,
            counts,
            first: IVec3::ZERO,
            follows: false,
        }
    }

    fn around(self, camera: Vec3) -> Self {
        let middle = ((camera - self.corner) / self.spacing).floor().as_ivec3();
        Self {
            first: middle - self.counts.as_ivec3() / 2 + 1,
            ..self
        }
    }

    /// True if the scene still is about where the probes are.
    fn fits(&self, bounds: Bounds) -> bool {
        let low = self.corner - self.spacing;
        let high = self.corner + self.spacing * self.counts.as_vec3();
        self.follows || bounds.low.cmpge(low).all() && bounds.high.cmple(high).all()
    }

    /// True if probes could be much closer together, because the scene got smaller. The spare room
    /// that `replaced` leaves is not enough for that.
    fn is_wasteful(&self, bounds: Bounds) -> bool {
        // Around the camera, the scene would soon leave a volume without spare room, and the light
        // would start again and again while something is dragged.
        let bounds = if self.follows {
            with_spare_room(bounds)
        } else {
            bounds
        };
        let new = Self::new(bounds, Vec3::ZERO);
        self.follows != new.follows || new.spacing.cmplt(self.spacing * 0.6).any()
    }

    /// Where the probes have to be instead, for a scene that changed. `None` if they can stay.
    fn replaced(&self, bounds: Bounds, camera: Vec3, edited: bool) -> Option<Self> {
        if edited && self.is_wasteful(bounds) {
            Some(Self::new(bounds, camera))
        } else if !self.fits(bounds) {
            // Something moved out. With room to spare, this doesn't happen again soon.
            Some(Self::new(with_spare_room(bounds), camera))
        } else {
            None
        }
    }
}

fn with_spare_room(bounds: Bounds) -> Bounds {
    let spare = (bounds.high - bounds.low) * 0.25;
    Bounds {
        low: bounds.low - spare,
        high: bounds.high + spare,
    }
}

#[derive(Clone)]
pub struct Pipelines {
    rays: wgpu::ComputePipeline,
    light: wgpu::ComputePipeline,
    distance: wgpu::ComputePipeline,
    pixels: wgpu::ComputePipeline,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device) -> Self {
        let rays = gfx::shader(
            device,
            "probe rays",
            include_str!("shaders/probe_rays.wgsl"),
        );
        let update = gfx::shader(
            device,
            "probe update",
            include_str!("shaders/probe_update.wgsl"),
        );
        let pixels = gfx::shader(
            device,
            "probe pixels",
            include_str!("shaders/probe_pixels.wgsl"),
        );
        Self {
            rays: gfx::compute_pipeline(device, "probe rays", &rays, "main"),
            light: gfx::compute_pipeline(device, "probe light", &update, "update_light"),
            distance: gfx::compute_pipeline(device, "probe distance", &update, "update_distance"),
            pixels: gfx::compute_pipeline(device, "probe pixels", &pixels, "main"),
        }
    }
}

/// What the probes know: from the last frame, and from this one. They take turns.
struct Knowledge {
    light: wgpu::TextureView,
    distance: wgpu::TextureView,
}

/// What depends on the renderer's textures and buffers.
struct Bound {
    light: wgpu::TextureView,
    /// Two of each, for the two ways to take turns.
    rays: [wgpu::BindGroup; 2],
    update_light: [wgpu::BindGroup; 2],
    update_distance: [wgpu::BindGroup; 2],
    pixels: [wgpu::BindGroup; 2],
}

pub struct Probes {
    pipelines: Pipelines,
    scene: TracedScene,
    uniform: wgpu::Buffer,
    rays: wgpu::TextureView,
    knowledge: [Knowledge; 2],
    sampler: wgpu::Sampler,
    volume: Volume,
    random: Random,
    /// How many frames the probes have looked around for.
    age: u32,
    layout_step: Option<(u64, u64)>,
    bound: Option<Bound>,
}

impl Probes {
    pub fn new(device: &wgpu::Device, pipelines: &Pipelines, scene: &Scene) -> Self {
        let atlas = |label, tile| {
            let size = (MOST.x * MOST.z * tile, MOST.y * tile);
            gfx::texture(device, label, size, FORMAT, Usage::STORAGE_BINDING)
        };
        let knowledge = || Knowledge {
            light: atlas("probe light", LIGHT_TILE),
            distance: atlas("probe distance", DISTANCE_TILE),
        };
        let uniform = [VolumeUniform::zeroed()];
        let usage = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
        Self {
            pipelines: pipelines.clone(),
            scene: TracedScene::new(device, scene),
            uniform: gfx::buffer(device, "probe volume", &uniform, usage),
            rays: gfx::texture(
                device,
                "probe rays",
                (RAYS, MOST.element_product()),
                FORMAT,
                Usage::STORAGE_BINDING,
            ),
            knowledge: [knowledge(), knowledge()],
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("probes"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            volume: Volume::new(Bounds::around([Vec3::ZERO, Vec3::ONE]), Vec3::ZERO),
            random: Random::new(3),
            age: 0,
            layout_step: None,
            bound: None,
        }
    }

    /// Which of the two ways to take turns this frame has.
    fn turn(&self) -> usize {
        self.age as usize % 2
    }
}

impl BouncedLight for Probes {
    fn update(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, moment: &Moment) {
        let snapshot = moment.snapshot;
        if self.scene.update(device, queue, snapshot) {
            self.bound = None;
        }
        let layout = Some((snapshot.id, snapshot.layout_step));
        let bounds = self.scene.bounds();
        let camera = moment.camera.position;
        let edited = self.layout_step != layout;
        if self.age == 0 {
            self.volume = Volume::new(bounds, camera);
        } else if let Some(volume) = self.volume.replaced(bounds, camera, edited) {
            self.volume = volume;
            self.age = 0;
        }
        self.layout_step = layout;
        let previous = self.volume;
        if previous.follows {
            self.volume = previous.around(camera);
        }
        self.age += 1;
        // At first every frame counts the same, so that new probes settle quickly.
        let memory = MEMORY.min(1.0 - 1.0 / self.age as f32);
        let turned = Quat::from_axis_angle(
            self.random.direction(),
            self.random.between(0.0, std::f32::consts::TAU),
        );
        let rotation = Mat3::from_quat(turned);
        let uniform = VolumeUniform {
            first: self.volume.first.to_array(),
            memory,
            previous_first: previous.first.to_array(),
            padding_a: 0,
            counts: self.volume.counts.to_array(),
            padding_b: 0,
            spacing: self.volume.spacing.to_array(),
            padding_c: 0,
            corner: self.volume.corner.to_array(),
            padding_d: 0,
            rotation: [0, 1, 2].map(|axis| rotation.col(axis).extend(0.0)),
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
    }

    fn is_bound(&self) -> bool {
        self.bound.is_some()
    }

    fn bind(&mut self, device: &wgpu::Device, views: &Views) {
        let usage = Usage::STORAGE_BINDING;
        let light = gfx::texture(device, "bounced light", views.size.into(), FORMAT, usage);
        let frame = views.frame_buffer.as_entire_binding();
        let volume = self.uniform.as_entire_binding();
        let sampler = wgpu::BindingResource::Sampler(&self.sampler);
        let turns = |make: &dyn Fn(&Knowledge, &Knowledge) -> wgpu::BindGroup| {
            let [a, b] = &self.knowledge;
            [make(a, b), make(b, a)]
        };
        let layout = |pipeline: &wgpu::ComputePipeline| pipeline.get_bind_group_layout(0);
        let (scene, pipelines) = (&self.scene, &self.pipelines);
        self.bound = Some(Bound {
            rays: turns(&|old, _| {
                gfx::bind(
                    device,
                    &layout(&pipelines.rays),
                    &[
                        (0, frame.clone()),
                        (1, view(&self.rays)),
                        (2, views.data.lights.as_entire_binding()),
                        (20, scene.nodes.as_entire_binding()),
                        (21, scene.instances.as_entire_binding()),
                        (22, scene.mesh_nodes.as_entire_binding()),
                        (23, scene.triangles.as_entire_binding()),
                        (30, volume.clone()),
                        (31, view(&old.light)),
                        (32, view(&old.distance)),
                        (33, sampler.clone()),
                    ],
                )
            }),
            update_light: turns(&|old, new| {
                gfx::bind(
                    device,
                    &layout(&pipelines.light),
                    &[
                        (1, view(&self.rays)),
                        (2, view(&old.light)),
                        (3, view(&new.light)),
                        (30, volume.clone()),
                    ],
                )
            }),
            update_distance: turns(&|old, new| {
                gfx::bind(
                    device,
                    &layout(&pipelines.distance),
                    &[
                        (1, view(&self.rays)),
                        (2, view(&old.distance)),
                        (3, view(&new.distance)),
                        (30, volume.clone()),
                    ],
                )
            }),
            pixels: turns(&|_, new| {
                gfx::bind(
                    device,
                    &layout(&pipelines.pixels),
                    &[
                        (0, frame.clone()),
                        (1, view(views.normal)),
                        (2, view(views.depth)),
                        (3, view(&light)),
                        (30, volume.clone()),
                        (31, view(&new.light)),
                        (32, view(&new.distance)),
                        (33, sampler.clone()),
                    ],
                )
            }),
            light,
        });
    }

    fn draw(&self, encoder: &mut wgpu::CommandEncoder, profiler: &mut Option<&mut Profiler>) {
        let Some(bound) = &self.bound else { return };
        let (turn, pipelines) = (self.turn(), &self.pipelines);
        let counts = self.volume.counts;
        let atlas = |tile| (counts.x * counts.z * tile, counts.y * tile);
        // One group of 64 rays for each probe, instead of 8 x 8 pixels.
        let rays = (counts.element_product() * 8, 1);
        let size = bound.light.texture().size();
        for (name, pipeline, bindings, size) in [
            ("probe rays", &pipelines.rays, &bound.rays, rays),
            (
                "probe light",
                &pipelines.light,
                &bound.update_light,
                atlas(LIGHT_TILE),
            ),
            (
                "probe distance",
                &pipelines.distance,
                &bound.update_distance,
                atlas(DISTANCE_TILE),
            ),
            (
                "probe pixels",
                &pipelines.pixels,
                &bound.pixels,
                (size.width, size.height),
            ),
        ] {
            gfx::compute(encoder, profiler, name, pipeline, &bindings[turn], size);
        }
    }

    fn light(&self) -> Option<&wgpu::TextureView> {
        self.bound.as_ref().map(|bound| &bound.light)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(size: f32) -> Bounds {
        Bounds::around([Vec3::splat(-size), Vec3::splat(size)])
    }

    #[test]
    fn a_small_scene_is_filled() {
        let volume = Volume::new(bounds(3.0), Vec3::ZERO);
        assert!(!volume.follows && volume.fits(bounds(3.0)) && volume.fits(bounds(2.0)));
        assert!(!volume.fits(bounds(5.0)));
        assert!(!volume.is_wasteful(bounds(3.0)) && !volume.is_wasteful(bounds(2.9)));
        assert!(Volume::new(bounds(8.0), Vec3::ZERO).is_wasteful(bounds(3.0)));
        let last = volume.corner + volume.spacing * (volume.counts.as_vec3() - 1.0);
        assert!(volume.corner.cmpgt(Vec3::splat(-3.0)).all());
        assert!(last.cmplt(Vec3::splat(3.0)).all());
    }

    #[test]
    fn dragging_something_away_rarely_starts_the_light_again() {
        for (from, to) in [(4.0, 14.0), (15.0, 25.0), (22.0, 40.0)] {
            let scene = |width| Bounds::around([Vec3::ZERO, Vec3::new(width, 3.0, 6.0)]);
            let mut volume = Volume::new(scene(from), Vec3::ZERO);
            let mut starts = 0;
            let mut width = from;
            while width < to {
                width += 0.05;
                if let Some(new) = volume.replaced(scene(width), Vec3::ZERO, true) {
                    volume = new;
                    starts += 1;
                }
            }
            assert!(starts <= 5, "{starts} times from {from} m to {to} m");
        }
    }

    #[test]
    fn in_a_large_scene_the_camera_is_in_the_middle() {
        for camera in [Vec3::new(100.0, 2.0, -31.0), Vec3::ZERO] {
            let volume = Volume::new(bounds(500.0), camera);
            assert!(volume.follows);
            let middle = volume.first.as_vec3() + (volume.counts.as_vec3() - 1.0) * 0.5;
            let from_camera = middle * volume.spacing + volume.corner - camera;
            assert!(
                from_camera.abs().max_element() <= volume.spacing.x,
                "{from_camera}"
            );
        }
    }
}
