//! Smoke, dust and sparks.
//!
//! Where a particle is follows from the time alone, so nothing has to be kept from one picture to the
//! next, and any time can be shown at once. See particles.wgsl for how they look.

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Vec2, Vec3};
use wgpu::{BufferUsages, TextureView};

use crate::{
    gfx::{self, view},
    profiler::Profiler,
    renderer::HDR_FORMAT,
    scene::{Object, Scene},
    scene_data::SceneData,
};

/// The most of one emitter, and of all of them. More emitters than that share what there is.
const MOST_OF_ONE: usize = 4096;
const MOST: usize = 16384;

const GRAVITY: f32 = 9.81;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Smoke,
    Dust,
    Sparks,
}

/// A box that particles come out of. Dust stays in it.
#[derive(Clone)]
pub struct Emitter {
    pub kind: Kind,
    /// `sway` is how much the wind takes them along.
    pub source: Object,
    /// 1 is usual.
    pub amount: f32,
    /// How far they get, in meters.
    pub reach: f32,
}

/// Must match `Particle` in particles.wgsl.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug, Pod, Zeroable)]
struct Particle {
    position: Vec3,
    radius: f32,
    /// Where it was a moment ago. Sparks are drawn from there to `position`.
    tail: Vec3,
    kind: u32,
    /// How much it hides, before its shape.
    alpha: f32,
    /// In seconds for smoke. For sparks, how much of their life is over.
    age: f32,
    seed: f32,
    material: u32,
}

/// Numbers from 0 to 1 that look random, and are always the same for a particle.
fn chances(number: i64, emitter: usize) -> [f32; 6] {
    let mut state = (number as u64) ^ ((emitter as u64 + 1) << 48);
    std::array::from_fn(|_| {
        // SplitMix64
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((mixed ^ (mixed >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    })
}

fn smooth(from: f32, to: f32, value: f32) -> f32 {
    let part = ((value - from) / (to - from)).clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

impl Emitter {
    /// How long one lasts, in seconds, and how many come each second.
    fn pace(&self) -> (f64, f64) {
        let (life, rate) = match self.kind {
            Kind::Smoke => (1.5 + 1.5 * self.reach.sqrt(), 14.0),
            Kind::Sparks => ((8.0 * self.reach / GRAVITY).sqrt() * 1.1, 90.0),
            Kind::Dust => unreachable!("it is always there"),
        };
        let most = MOST_OF_ONE as f32 / life;
        (life.into(), (rate * self.amount).min(most).into())
    }

    fn add_dust(&self, number: usize, time: f64, wind: Vec2, found: &mut Vec<Particle>) {
        let place = self.source.transform_at(time as f32);
        let size = place.to_scale_rotation_translation().0.abs();
        let count = 25.0 * self.amount * size.element_product();
        let count = count.min(MOST_OF_ONE as f32) as i64;
        let turn = place.to_scale_rotation_translation().1;
        // Indoors, air is nearly still.
        let drift = turn.inverse() * Vec3::new(wind.x, 0.0, wind.y) * 0.1 * self.source.sway;
        for index in 0..count {
            let [x, y, z, a, b, c] = chances(index, number);
            let slow = |chance: f32, speed: f64| {
                let phase =
                    (f64::from(chance) * 17.0 + time * speed * (0.5 + f64::from(chance))) as f32;
                phase.sin() * 0.12
            };
            let wander = Vec3::new(slow(a, 0.31), slow(b, 0.23), slow(c, 0.27));
            let moved =
                DVec3::from(drift + Vec3::new(0.0, -0.01, 0.0)) * time * (0.6 + 0.8 * f64::from(a))
                    + DVec3::from(wander);
            // Who leaves on one side comes back on the other.
            let part = (DVec3::from(Vec3::new(x, y, z))
                + moved / DVec3::from(size.max(Vec3::splat(1e-3))))
            .map(|part| part.rem_euclid(1.0))
            .as_vec3();
            let edge = (part.min(1.0 - part) * size / 0.15).min_element().min(1.0);
            let position = place.transform_point3(part - 0.5);
            found.push(Particle {
                position,
                radius: 0.002 + 0.004 * b * b,
                tail: position,
                kind: Kind::Dust as u32,
                alpha: 0.9 * edge,
                age: 0.0,
                seed: c,
                material: self.source.material as u32,
            });
        }
    }

    fn add(&self, number: usize, time: f64, wind: Vec2, found: &mut Vec<Particle>) {
        if self.amount <= 0.0 {
            return;
        }
        if self.kind == Kind::Dust {
            return self.add_dust(number, time, wind, found);
        }
        let (life, rate) = self.pace();
        let wind = Vec3::new(wind.x, 0.0, wind.y) * self.source.sway;
        // They come at the same distance in time, so these are the ones that are there now.
        let first = ((time - life) * rate).ceil() as i64;
        let last = (time * rate).floor() as i64;
        for index in first..=last {
            let born = index as f64 / rate;
            let age = (time - born) as f32;
            let part = age / life as f32;
            let [x, y, z, a, b, c] = chances(index, number);
            // From where the box was then, so what moves leaves a trail.
            let place = self.source.transform_at(born.max(0.0) as f32);
            let start = place.transform_point3(Vec3::new(x, y, z) - 0.5);
            let from_middle = Vec3::new(x - 0.5, 0.0, z - 0.5);
            // Air takes them along more and more.
            let taken =
                |age: f32, how_fast: f32| wind * (age - (1.0 - (-age * how_fast).exp()) / how_fast);
            let particle = match self.kind {
                Kind::Smoke => {
                    let height = self.reach * (1.0 - (1.0 - part).powf(1.6)) * (0.75 + 0.5 * a);
                    let turn = b * std::f32::consts::TAU;
                    let wide = 0.12 * height;
                    let curl = Vec3::new(
                        (turn + age * 1.1).sin(),
                        0.0,
                        (turn * 1.7 + age * 0.9).cos(),
                    );
                    let position = start
                        + Vec3::Y * height
                        + curl * wide
                        + from_middle * height * 0.15
                        + taken(age, 0.8);
                    let width = place.x_axis.length().min(place.z_axis.length());
                    Particle {
                        position,
                        radius: (0.45 * width + 0.05 + 0.2 * height) * (0.8 + 0.4 * c),
                        tail: position,
                        kind: 0,
                        alpha: 0.55 * smooth(0.0, 0.12, part) * (1.0 - part).powf(1.5),
                        age,
                        seed: c,
                        material: self.source.material as u32,
                    }
                }
                _ => {
                    let up = (2.0 * GRAVITY * self.reach).sqrt() * (0.35 + 0.65 * a);
                    let turn = b * std::f32::consts::TAU;
                    let aside = up * 0.45 * c.sqrt();
                    let start_speed = Vec3::new(turn.cos() * aside, up, turn.sin() * aside);
                    let start_speed = place.to_scale_rotation_translation().1 * start_speed;
                    let at = |age: f32| {
                        start + start_speed * age - Vec3::Y * (0.5 * GRAVITY * age * age)
                            + taken(age, 0.5)
                    };
                    // Some go out early.
                    let part = part / (0.4 + 0.6 * z);
                    if part >= 1.0 {
                        continue;
                    }
                    Particle {
                        position: at(age),
                        radius: 0.004,
                        tail: at((age - 1.0 / 60.0).max(0.0)),
                        kind: Kind::Sparks as u32,
                        alpha: 1.0,
                        age: part,
                        seed: c,
                        material: self.source.material as u32,
                    }
                }
            };
            found.push(particle);
        }
    }
}

/// All that are there at a time, the furthest first.
fn find(scene: &Scene, time: f32, wind: Vec2, camera: Vec3) -> Vec<Particle> {
    let mut found = Vec::new();
    for (number, emitter) in scene.emitters.iter().enumerate() {
        let before = found.len();
        emitter.add(number, time.into(), wind, &mut found);
        debug_assert!(found.len() - before <= MOST_OF_ONE + 1);
    }
    if found.len() > MOST {
        // Every emitter loses the same part.
        let every = found.len() as f32 / MOST as f32;
        found = (0..MOST)
            .map(|index| found[(index as f32 * every) as usize])
            .collect();
    }
    let far = |particle: &Particle| particle.position.distance_squared(camera);
    found.sort_by(|a, b| far(b).total_cmp(&far(a)));
    found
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
    pub depth: &'a TextureView,
    pub cloud_noise: &'a crate::air::CloudNoise,
    /// Of the technique `volumetrics`, or anything else without it.
    pub fog: &'a TextureView,
    pub hdr: &'a TextureView,
}

pub struct Particles {
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
}

impl Particles {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = gfx::shader(device, "particles", include_str!("shaders/particles.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("particles"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: HDR_FORMAT,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("particles"),
                size: (MOST * size_of::<Particle>()) as u64,
                usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        }
    }

    /// Finds where they are and draws them.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &Inputs,
        scene: &Scene,
        (time, wind, camera): (f32, Vec2, Vec3),
        profiler: &mut Option<&mut Profiler>,
    ) {
        let found = find(scene, time, wind, camera);
        if found.is_empty() {
            return;
        }
        queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&found));
        let sampler = wgpu::BindingResource::Sampler;
        let bindings = gfx::bind(
            device,
            &self.pipeline.get_bind_group_layout(0),
            &[
                (0, inputs.frame_buffer.as_entire_binding()),
                (1, self.buffer.as_entire_binding()),
                (2, inputs.data.materials.as_entire_binding()),
                (3, inputs.data.lights.as_entire_binding()),
                (4, view(inputs.depth)),
                (5, sampler(inputs.linear_sampler)),
                (6, inputs.views.clone()),
                (7, view(inputs.shadow_map)),
                (8, sampler(inputs.shadow_sampler)),
                (9, view(inputs.fog)),
                (20, view(inputs.environment)),
                (21, sampler(inputs.environment_sampler)),
                (24, view(&inputs.cloud_noise.texture)),
                (25, sampler(&inputs.cloud_noise.sampler)),
            ],
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("particles"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: inputs.hdr,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: (profiler.as_mut()).map(|profiler| profiler.render("particles")),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.draw(0..6, 0..found.len() as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        animation::Moves,
        document::{self, Document, Library, Shape},
    };

    fn scene(change: impl Fn(&mut Vec<document::Object>)) -> Scene {
        let mut document = Document::default();
        document.objects.clear();
        change(&mut document.objects);
        Library::new().scene(&document, Moves::Game)
    }

    fn at(scene: &Scene, time: f32, wind: Vec2) -> Vec<Particle> {
        find(scene, time, wind, Vec3::new(0.0, 1.0, 5.0))
    }

    #[test]
    fn particles_only_follow_from_the_time() {
        let shapes = [Shape::Smoke, Shape::Dust, Shape::Sparks];
        for shape in shapes {
            let scene = scene(|objects| objects.push(document::Object::new(shape)));
            let wind = Vec2::new(2.0, 0.0);
            // Also at the start, there are as many as later.
            let [start, later] = [0.0, 100.0].map(|time| at(&scene, time, wind));
            assert!(start.len() > 20, "{shape:?}: {}", start.len());
            assert!(start.len().abs_diff(later.len()) <= start.len() / 3 + 2);
            assert_eq!(later, at(&scene, 100.0, wind));
            assert_ne!(later, at(&scene, 100.1, wind));
            for pair in later.windows(2) {
                let far = |one: &Particle| one.position.distance(Vec3::new(0.0, 1.0, 5.0));
                assert!(far(&pair[0]) >= far(&pair[1]));
            }
        }
    }

    #[test]
    fn dust_stays_in_its_box() {
        let scene = scene(|objects| {
            let mut dust = document::Object::new(Shape::Dust);
            dust.scale = Vec3::new(4.0, 2.0, 3.0);
            objects.push(dust);
        });
        for time in [0.0, 77.0, 5000.0] {
            let found = at(&scene, time, Vec2::new(9.0, 4.0));
            assert_eq!(found.len(), 25 * 24);
            assert!(
                (found.iter()).all(|one| one
                    .position
                    .abs()
                    .cmple(Vec3::new(2.01, 1.01, 1.51))
                    .all())
            );
        }
    }

    #[test]
    fn smoke_goes_up_and_with_the_wind() {
        let scene = scene(|objects| objects.push(document::Object::new(Shape::Smoke)));
        let middle = |wind| {
            let found = at(&scene, 20.0, wind);
            found.iter().map(|one| one.position).sum::<Vec3>() / found.len() as f32
        };
        let calm = middle(Vec2::ZERO);
        assert!(calm.y > 1.0 && calm.x.abs() < 0.3, "{calm}");
        assert!(middle(Vec2::new(5.0, 0.0)).x > 1.0);
    }

    #[test]
    fn too_many_are_shared_fairly() {
        let scene = scene(|objects| {
            for number in 0..6 {
                let mut dust = document::Object::new(Shape::Dust);
                dust.position.x = number as f32 * 100.0;
                dust.scale = Vec3::splat(20.0);
                objects.push(dust);
            }
        });
        let found = at(&scene, 1.0, Vec2::ZERO);
        assert_eq!(found.len(), MOST);
        let in_last = found.iter().filter(|one| one.position.x > 450.0).count();
        assert!(in_last.abs_diff(MOST / 6) < 10, "{in_last}");
    }
}
