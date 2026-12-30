//! Bounced light from the picture itself: rays that look for lit things among the pixels.
//!
//! Each pixel sends a few rays across the depth of the picture, and takes the light of what they
//! hit from the frame before. Nothing outside of the picture, or behind something in it, can give
//! light. The result is noisy, so it is mixed with that of earlier frames, and then with the
//! pixels around it.

use wgpu::{TextureFormat as Format, TextureUsages as Usage};

use crate::{
    bounced_light::{BouncedLight, Moment, Views},
    gfx::{self, view},
    profiler::Profiler,
};

const FORMAT: Format = Format::Rgba16Float;

#[derive(Clone)]
pub struct Pipelines {
    rays: wgpu::ComputePipeline,
    memory: wgpu::ComputePipeline,
    blur: wgpu::ComputePipeline,
    pixels: wgpu::ComputePipeline,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device) -> Self {
        let rays = gfx::shader(
            device,
            "screen rays",
            include_str!("shaders/screen_rays.wgsl"),
        );
        let filter = gfx::shader(
            device,
            "screen filter",
            include_str!("shaders/screen_filter.wgsl"),
        );
        let pipeline = |label, shader, entry| gfx::compute_pipeline(device, label, shader, entry);
        Self {
            rays: pipeline("screen rays", &rays, "main"),
            memory: pipeline("screen memory", &filter, "remember"),
            blur: pipeline("screen blur", &filter, "blur"),
            pixels: pipeline("screen pixels", &filter, "enlarge"),
        }
    }
}

struct Bound {
    light: wgpu::TextureView,
    /// Half the size of the picture. The rays are drawn at this size.
    half: (u32, u32),
    rays: wgpu::BindGroup,
    /// Two of each. What was there before and what is new take turns.
    memory: [wgpu::BindGroup; 2],
    blur: [wgpu::BindGroup; 2],
    pixels: wgpu::BindGroup,
}

pub struct ScreenLight {
    pipelines: Pipelines,
    sampler: wgpu::Sampler,
    frame: usize,
    bound: Option<Bound>,
}

impl ScreenLight {
    pub fn new(device: &wgpu::Device, pipelines: &Pipelines) -> Self {
        Self {
            pipelines: pipelines.clone(),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("screen light"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            frame: 0,
            bound: None,
        }
    }
}

impl BouncedLight for ScreenLight {
    fn update(&mut self, _: &wgpu::Device, _: &wgpu::Queue, _: &Moment) {
        self.frame += 1;
    }

    fn is_bound(&self) -> bool {
        self.bound.is_some()
    }

    fn bind(&mut self, device: &wgpu::Device, views: &Views) {
        let half = views.size.map(|side| side.div_ceil(2)).into();
        let texture =
            |label, size| gfx::texture(device, label, size, FORMAT, Usage::STORAGE_BINDING);
        let found = texture("screen rays", half);
        let blurred = texture("screen blur", half);
        // Light, and how many frames it is from.
        let memory = [(); 2].map(|_| (texture("screen light", half), texture("screen age", half)));
        let light = texture("bounced light", views.size.into());
        let pipelines = &self.pipelines;
        let bind = |pipeline: &wgpu::ComputePipeline, more: &[_]| {
            let mut entries = vec![
                (0, views.frame_buffer.as_entire_binding()),
                (2, view(views.depth)),
            ];
            entries.extend_from_slice(more);
            gfx::bind(device, &pipeline.get_bind_group_layout(0), &entries)
        };
        let sampler = || wgpu::BindingResource::Sampler(&self.sampler);
        let [a, b] = &memory;
        let turns = [(a, b), (b, a)];
        self.bound = Some(Bound {
            rays: bind(
                &pipelines.rays,
                &[
                    (1, view(views.normal)),
                    (3, view(views.motion)),
                    (4, view(views.lit)),
                    (5, sampler()),
                    (6, view(&found)),
                ],
            ),
            memory: turns.map(|(old, new)| {
                bind(
                    &pipelines.memory,
                    &[
                        (3, view(views.motion)),
                        (4, view(&found)),
                        (5, view(&old.0)),
                        (6, view(&old.1)),
                        (7, view(&new.0)),
                        (8, view(&new.1)),
                    ],
                )
            }),
            blur: turns.map(|(_, new)| {
                bind(
                    &pipelines.blur,
                    &[
                        (1, view(views.normal)),
                        (4, view(&new.0)),
                        (6, view(&new.1)),
                        (7, view(&blurred)),
                    ],
                )
            }),
            pixels: bind(
                &pipelines.pixels,
                &[
                    (1, view(views.normal)),
                    (4, view(&blurred)),
                    (7, view(&light)),
                ],
            ),
            light,
            half,
        });
    }

    fn draw(&self, encoder: &mut wgpu::CommandEncoder, profiler: &mut Option<&mut Profiler>) {
        let Some(bound) = &self.bound else { return };
        let (turn, pipelines) = (self.frame % 2, &self.pipelines);
        let size = bound.light.texture().size();
        let full = (size.width, size.height);
        for (name, pipeline, bindings, size) in [
            ("screen rays", &pipelines.rays, &bound.rays, bound.half),
            (
                "screen memory",
                &pipelines.memory,
                &bound.memory[turn],
                bound.half,
            ),
            (
                "screen blur",
                &pipelines.blur,
                &bound.blur[turn],
                bound.half,
            ),
            ("screen pixels", &pipelines.pixels, &bound.pixels, full),
        ] {
            gfx::compute(encoder, profiler, name, pipeline, bindings, size);
        }
    }

    fn light(&self) -> Option<&wgpu::TextureView> {
        self.bound.as_ref().map(|bound| &bound.light)
    }
}
