//! What rain and snow leave on the ground: water, puddles and snow. They are put on everything that was drawn
//! before it is lit, and on what rays hit. What has something above it stays dry: where graphics cards can
//! trace rays, a map says how high the highest thing is at each place around the camera.

use bytemuck::{Pod, Zeroable};
use glam::{IVec4, Vec3};
use wgpu::{BufferUsages, TextureFormat as Format, TextureView};

use crate::{
    gfx::{self, view},
    particle_settings::Kind,
    particles::Emitter,
    profiler::Profiler,
    rays::World,
    scene::Scene,
};

/// How much there is on surfaces, each from 0 to 1.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Cover {
    pub wet: f32,
    pub snow: f32,
    /// How many drops fall into puddles.
    pub drops: f32,
}

/// What the scene's settings and its rain and snow have left at a time.
pub fn cover(scene: &Scene, time: f32) -> Cover {
    let weather = (scene.sky)(time).weather;
    let mut cover = Cover {
        wet: weather.wet,
        snow: weather.snow,
        drops: 0.0,
    };
    for emitter in scene.emitters.iter().filter(|emitter| settles(emitter)) {
        let left = emitter.gathered(f64::from(time)) as f32;
        if emitter.kind == Kind::Snow {
            cover.snow = cover.snow.max(left);
        } else {
            cover.wet = cover.wet.max(left);
            cover.drops = cover
                .drops
                .max(emitter.gives_off(time, None).clamp(0.0, 1.0));
        }
    }
    cover
}

/// Only what falls everywhere. Rain in a small box would make the whole world wet.
fn settles(emitter: &Emitter) -> bool {
    emitter.settings.settles && emitter.settings.around_camera && emitter.kind.falls()
}

/// If shaders need to know about it.
pub fn is_there(scene: &Scene) -> bool {
    let weather = (scene.sky)(0.0).weather;
    weather.wet > 0.0 || weather.snow > 0.0 || scene.emitters.iter().any(settles)
}

// Must match roofs.wgsl.
const LEVELS: usize = 3;
const SIDE: i32 = 256;
const CELL: f32 = 0.25;
/// Each row is looked at again after so many pictures.
const STRIDE: u32 = 16;
/// How far above the camera something can be that keeps rain away.
const ABOVE: f32 = 800.0;

/// Must match `Roofs` in roofs.wgsl.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct RoofsData {
    middle: [IVec4; LEVELS],
    stride: u32,
    first: u32,
    top: f32,
    unused: u32,
}

/// What is above the ground around the camera. Cameras that look at other places take turns with it.
pub struct Roofs {
    pipeline: wgpu::ComputePipeline,
    place: wgpu::Buffer,
    heights: wgpu::Buffer,
    /// What is known, and for which version of the scene.
    known: Option<(RoofsData, u32)>,
    turn: u32,
}

impl Roofs {
    pub fn new(device: &wgpu::Device) -> Self {
        let source = include_str!("shaders/roofs_find.wgsl");
        let module = gfx::shader(device, "roofs", source);
        let heights = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("roofs"),
            size: (LEVELS as u64) * (SIDE as u64).pow(2) * 8,
            usage: BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let usage = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
        Self {
            pipeline: gfx::compute_pipeline(device, "roofs", &module, "find"),
            place: gfx::buffer(device, "place of roofs", &[RoofsData::zeroed()], usage),
            heights,
            known: None,
            turn: 0,
        }
    }

    /// Looks down at a part of the places around the camera, or at all if most of them aren't known.
    pub fn find(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        world: &World,
        camera: Vec3,
        version: u32,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let middle = std::array::from_fn(|level| {
            let cell = CELL * 4f32.powi(level as i32);
            let at = (camera / cell).floor().as_ivec3();
            IVec4::new(at.x, at.z, 0, 0)
        });
        self.turn = (self.turn + 1) % STRIDE;
        let mut now = RoofsData {
            middle,
            stride: STRIDE,
            first: self.turn,
            top: camera.y + ABOVE,
            unused: 0,
        };
        let is_known = self.known.is_some_and(|(known, its_version)| {
            let mut moved = known.middle.iter().zip(&middle);
            its_version == version
                && moved.all(|(a, b)| (*a - *b).abs().max_element() < SIDE / STRIDE as i32)
        });
        if !is_known {
            (now.stride, now.first) = (1, 0);
        }
        self.known = Some((now, version));
        queue.write_buffer(&self.place, 0, bytemuck::bytes_of(&now));
        let bindings = gfx::bind(
            device,
            &self.pipeline.get_bind_group_layout(0),
            &[
                (1, world.tlas.as_binding()),
                (2, self.heights.as_entire_binding()),
                (41, self.place.as_entire_binding()),
            ],
        );
        let mut pass = gfx::compute_pass(encoder, profiler, "roofs");
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        let side = SIDE as u32;
        pass.dispatch_workgroups(side / 8, (side / now.stride).div_ceil(8), LEVELS as u32);
    }
}

/// What the pass draws on.
pub struct Inputs<'a> {
    pub frame_buffer: &'a wgpu::Buffer,
    pub color: &'a TextureView,
    pub normal: &'a TextureView,
    pub depth: &'a TextureView,
    pub roofs: Option<&'a Roofs>,
}

/// Puts water and snow on the picture.
pub struct Wetting {
    pipeline: wgpu::RenderPipeline,
    /// Copies of what it draws on.
    below: [TextureView; 2],
    /// Instead of `Roofs`, if there are none.
    nothing: [wgpu::Buffer; 2],
}

pub fn create_pipeline(device: &wgpu::Device, formats: [Format; 2]) -> wgpu::RenderPipeline {
    let source = include_str!("shaders/weather_draw.wgsl");
    let module = gfx::shader(device, "weather", source);
    let masks = [wgpu::ColorWrites::ALL, wgpu::ColorWrites::COLOR];
    let targets = [0, 1].map(|index| {
        Some(wgpu::ColorTargetState {
            format: formats[index],
            blend: None,
            write_mask: masks[index],
        })
    });
    let primitive = wgpu::PrimitiveState::default();
    gfx::render_pipeline(device, "weather", &module, primitive, None, &targets)
}

impl Wetting {
    pub fn new(device: &wgpu::Device, pipeline: wgpu::RenderPipeline, inputs: &Inputs) -> Self {
        let place = [RoofsData::zeroed()];
        Self {
            pipeline,
            below: [inputs.normal, inputs.color]
                .map(|texture| gfx::copy_of(device, "below weather", texture)),
            nothing: [
                gfx::buffer(device, "no roofs", &place, BufferUsages::UNIFORM),
                gfx::buffer(device, "no heights", &[[0u32; 2]], BufferUsages::STORAGE),
            ],
        }
    }

    pub fn draw(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &Inputs,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let [normal, color] = &self.below;
        gfx::copy(encoder, inputs.normal, normal);
        gfx::copy(encoder, inputs.color, color);
        let [no_place, no_heights] = &self.nothing;
        let (place, heights) = match inputs.roofs {
            Some(roofs) => (&roofs.place, &roofs.heights),
            None => (no_place, no_heights),
        };
        let bindings = gfx::bind(
            device,
            &self.pipeline.get_bind_group_layout(0),
            &[
                (0, inputs.frame_buffer.as_entire_binding()),
                (1, view(inputs.depth)),
                (2, view(normal)),
                (3, view(color)),
                (4, heights.as_entire_binding()),
                (41, place.as_entire_binding()),
            ],
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("weather"),
            color_attachments: &[inputs.color, inputs.normal].map(gfx::draw_on),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.render("weather")),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        animation::Moves,
        document::{Document, Library, Object, Shape},
    };

    #[test]
    fn rain_gathers_and_dries() {
        let mut document = Document::default();
        document.objects = vec![Object::new(Shape::Rain)];
        let new = |document: &Document| Library::new().scene(document, Moves::Game);
        let scene = new(&document);
        assert!(scene.graphs.weather);
        // It looks as if it had always rained.
        let full = cover(&scene, 0.0);
        assert!(full.wet > 0.9 && full.drops > 0.9 && full.snow == 0.0);
        // It starts later, and a script stops it.
        document.objects[0].particles.as_mut().unwrap().start = 10.0;
        let scene = new(&document);
        let wet = |time| cover(&scene, time).wet;
        assert_eq!(wet(5.0), 0.0);
        assert!(wet(15.0) < wet(30.0) && wet(100.0) > 0.9);
        scene.emitters[0].said.write().unwrap().amounts = vec![(100.0, 0.0)];
        assert!(cover(&scene, 110.0).drops == 0.0);
        assert!(wet(110.0) > 0.8 && wet(800.0) < 0.01);
        // What was forgotten still lies there.
        let snow = {
            let mut document = Document::default();
            document.objects = vec![Object::new(Shape::Snow)];
            new(&document)
        };
        let falls = &snow.emitters[0];
        let changes = (0..8191).map(|i| (f64::from(i) / 60.0, if i % 2 == 0 { 0.8 } else { 1.0 }));
        falls.said.write().unwrap().amounts = changes.collect();
        let before = cover(&snow, 136.6).snow;
        falls.said.write().unwrap().amounts.push((136.6, 0.9));
        falls.forget();
        assert!(falls.said.read().unwrap().before.is_some());
        assert!((cover(&snow, 136.6).snow - before).abs() < 0.001);
        // In a small box, it leaves the world as it is.
        let settings = document.objects[0].particles.as_mut().unwrap();
        settings.around_camera = false;
        assert!(!new(&document).graphs.weather);
    }
}
