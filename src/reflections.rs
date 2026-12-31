//! Screen-space reflections: smooth surfaces mirror what else is in the picture.
//!
//! A ray is followed across the depth of the picture, and what it hits is looked up in the
//! previous picture, which is already lit. What the camera doesn't see can't be found this way.
//! There the sky and the probes are mirrored, as without this. Nothing here is random, so it needs
//! no denoiser.

use glam::UVec2;
use wgpu::{TextureFormat as Format, TextureUsages as Usage, TextureView};

use crate::{
    gfx::{self, view},
    profiler::Profiler,
    renderer::HDR_FORMAT,
};

/// How often the depth is made half as large. A ray can cross 64 pixels at once.
const DEPTH_LEVELS: u32 = 7;
/// The same for the previous picture, which rough surfaces mirror blurred.
const COLOR_LEVELS: u32 = 6;

pub struct Pipelines {
    start_depth: wgpu::ComputePipeline,
    shrink_depth: wgpu::ComputePipeline,
    follow_rays: wgpu::ComputePipeline,
    start_color: wgpu::ComputePipeline,
    shrink_color: wgpu::ComputePipeline,
    /// Also blends between versions of a texture.
    sampler: wgpu::Sampler,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device) -> Self {
        let source = include_str!("shaders/reflections.wgsl");
        let module = gfx::shader(device, "reflections", source);
        let pipeline = |entry| gfx::compute_pipeline(device, entry, &module, entry);
        Self {
            start_depth: pipeline("start_depth"),
            shrink_depth: pipeline("shrink_depth"),
            follow_rays: pipeline("follow_rays"),
            start_color: pipeline("start_color"),
            shrink_color: pipeline("shrink_color"),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("previous picture"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            }),
        }
    }
}

/// What the reflections are made from.
pub struct Inputs<'a> {
    pub frame_buffer: &'a wgpu::Buffer,
    pub depth: &'a TextureView,
    pub normal: &'a TextureView,
    pub motion: &'a TextureView,
    /// The finished light of a frame, for the next one.
    pub lit: &'a TextureView,
}

/// A step with the size of what it writes.
type Step = (wgpu::BindGroup, (u32, u32));

pub struct Reflections {
    /// What each pixel mirrors, and in alpha how much of that is known.
    pub mirrored: TextureView,
    depths: Vec<Step>,
    rays: Step,
    colors: Vec<Step>,
}

impl Reflections {
    pub fn new(device: &wgpu::Device, pipelines: &Pipelines, size: UVec2, inputs: Inputs) -> Self {
        // Each cell has four whole ones below it, which only works out for some sizes.
        let cell = 1 << (DEPTH_LEVELS - 1);
        let whole = (size.map(|side| side.next_multiple_of(cell))).into();
        let depth = levels(
            device,
            "closest depth",
            whole,
            Format::R32Float,
            DEPTH_LEVELS,
        );
        let most = size.max_element().ilog2() + 1;
        let history = levels(
            device,
            "previous picture",
            size.into(),
            HDR_FORMAT,
            COLOR_LEVELS.min(most),
        );
        let usage = Usage::STORAGE_BINDING;
        let mirrored = gfx::texture(device, "mirrored", size.into(), HDR_FORMAT, usage);
        let sampler = wgpu::BindingResource::Sampler(&pipelines.sampler);
        let bind = |pipeline: &wgpu::ComputePipeline, resources: &[_]| {
            gfx::bind(device, &pipeline.get_bind_group_layout(0), resources)
        };
        let depths = (depth.sides.iter().enumerate())
            .map(|(level, (side, size))| {
                let (pipeline, source) = match level {
                    0 => (&pipelines.start_depth, (1, view(inputs.depth))),
                    _ => {
                        let larger = view(&depth.sides[level - 1].0);
                        (&pipelines.shrink_depth, (8, larger))
                    }
                };
                (bind(pipeline, &[source, (9, view(side))]), *size)
            })
            .collect();
        let colors = (history.sides.iter().enumerate())
            .map(|(level, (side, size))| {
                let output = (11, view(side));
                let bindings = match level {
                    0 => {
                        let lit = (10, view(inputs.lit));
                        let normal = (2, view(inputs.normal));
                        bind(&pipelines.start_color, &[normal, lit, output])
                    }
                    _ => {
                        let larger = (10, view(&history.sides[level - 1].0));
                        let sampler = (6, sampler.clone());
                        bind(&pipelines.shrink_color, &[sampler, larger, output])
                    }
                };
                (bindings, *size)
            })
            .collect();
        let rays = bind(
            &pipelines.follow_rays,
            &[
                (0, inputs.frame_buffer.as_entire_binding()),
                (1, view(inputs.depth)),
                (2, view(inputs.normal)),
                (3, view(inputs.motion)),
                (4, view(&depth.all)),
                (5, view(&history.all)),
                (6, sampler.clone()),
                (7, view(&mirrored)),
            ],
        );
        Self {
            mirrored,
            depths,
            rays: (rays, size.into()),
            colors,
        }
    }

    /// Call when the surfaces are drawn, and before they are lit.
    pub fn follow_rays(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &Pipelines,
        profiler: &mut Option<&mut Profiler>,
    ) {
        for (index, (bindings, size)) in self.depths.iter().enumerate() {
            let pipeline = match index {
                0 => &pipelines.start_depth,
                _ => &pipelines.shrink_depth,
            };
            gfx::compute(
                encoder,
                profiler,
                "closest depth",
                pipeline,
                bindings,
                *size,
            );
        }
        let (bindings, size) = &self.rays;
        let pipeline = &pipelines.follow_rays;
        gfx::compute(encoder, profiler, "reflections", pipeline, bindings, *size);
    }

    /// Keeps the lit picture for the next frame.
    pub fn remember(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &Pipelines,
        profiler: &mut Option<&mut Profiler>,
    ) {
        for (index, (bindings, size)) in self.colors.iter().enumerate() {
            let pipeline = match index {
                0 => &pipelines.start_color,
                _ => &pipelines.shrink_color,
            };
            gfx::compute(encoder, profiler, "keep picture", pipeline, bindings, *size);
        }
    }
}

/// A texture with smaller versions of itself.
struct Levels {
    all: TextureView,
    /// Each version by itself, and its size.
    sides: Vec<(TextureView, (u32, u32))>,
}

fn levels(
    device: &wgpu::Device,
    label: &str,
    (width, height): (u32, u32),
    format: Format,
    count: u32,
) -> Levels {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: Usage::STORAGE_BINDING | Usage::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let side = |level: u32| {
        let side = texture.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: level,
            mip_level_count: Some(1),
            ..Default::default()
        });
        (side, ((width >> level).max(1), (height >> level).max(1)))
    };
    Levels {
        all: texture.create_view(&Default::default()),
        sides: (0..count).map(side).collect(),
    }
}
