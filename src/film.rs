//! What a film camera does to the finished picture: bright things glow. The rest is in
//! tonemap.wgsl, and the exposure in exposure.rs. `Look` in sky.rs has the settings.

use std::cell::OnceCell;

use wgpu::TextureView;

use crate::{
    gfx::{self, view},
    profiler::Profiler,
    renderer::HDR_FORMAT,
};

/// The smallest version of the picture is at least this high, in pixels.
const SMALLEST: u32 = 8;
const MOST_LEVELS: usize = 8;

pub struct Pipelines {
    shrink: wgpu::ComputePipeline,
    shrink_first: wgpu::ComputePipeline,
    spread: wgpu::ComputePipeline,
    pub tonemap: wgpu::RenderPipeline,
    /// What both ways to show a picture read.
    layout: wgpu::BindGroupLayout,
    /// Stands in for the glow while it is not needed.
    nothing: TextureView,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = gfx::shader(device, "film", include_str!("shaders/film.wgsl"));
        let pipeline = |name| gfx::compute_pipeline(device, name, &module, name);
        let usage = wgpu::TextureUsages::empty();
        let image = gfx::texture_kind(wgpu::TextureSampleType::Float { filterable: true });
        let kinds = [
            (0, gfx::buffer_kind(wgpu::BufferBindingType::Uniform)),
            (1, image),
            (
                2,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            ),
            (
                3,
                gfx::buffer_kind(wgpu::BufferBindingType::Storage { read_only: true }),
            ),
            (4, image),
        ];
        let layout = gfx::fragment_layout(device, &kinds);
        Self {
            shrink: pipeline("shrink"),
            shrink_first: pipeline("shrink_first"),
            spread: pipeline("spread"),
            tonemap: tonemap(device, &layout, "fs_main", format),
            layout,
            nothing: gfx::texture(device, "no glow", (1, 1), HDR_FORMAT, usage),
        }
    }

    /// Shows pictures on a screen that gets brighter than the white of a page.
    pub fn bright(&self, device: &wgpu::Device) -> wgpu::RenderPipeline {
        tonemap(device, &self.layout, "fs_bright", HDR_FORMAT)
    }
}

fn tonemap(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    entry: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let source = include_str!("shaders/tonemap.wgsl");
    gfx::picture_pipeline(device, "tonemap", source, entry, layout, format.into())
}

/// Smaller and smaller versions of a picture, and what is made of them.
struct Glow {
    /// Each with its size.
    shrinks: Vec<(wgpu::BindGroup, (u32, u32))>,
    /// From the smallest to the largest.
    spreads: Vec<(wgpu::BindGroup, (u32, u32))>,
    tonemap: wgpu::BindGroup,
}

/// A lit picture, and what is needed to show it.
pub struct Lit {
    pub frame_buffer: wgpu::Buffer,
    pub sampler: wgpu::Sampler,
    pub hdr: TextureView,
    /// `Exposure::state`.
    pub stops: wgpu::Buffer,
}

impl Lit {
    fn bind(
        &self,
        device: &wgpu::Device,
        pipelines: &Pipelines,
        glow: &TextureView,
    ) -> wgpu::BindGroup {
        gfx::bind(
            device,
            &pipelines.layout,
            &[
                (0, self.frame_buffer.as_entire_binding()),
                (1, view(&self.hdr)),
                (2, wgpu::BindingResource::Sampler(&self.sampler)),
                (3, self.stops.as_entire_binding()),
                (4, view(glow)),
            ],
        )
    }
}

/// A lit picture that gets shown.
pub struct Shown {
    lit: Lit,
    plain: wgpu::BindGroup,
    /// Made when it is first needed.
    glow: OnceCell<Glow>,
}

impl Shown {
    pub fn new(device: &wgpu::Device, pipelines: &Pipelines, lit: Lit) -> Self {
        Self {
            plain: lit.bind(device, pipelines, &pipelines.nothing),
            lit,
            glow: OnceCell::new(),
        }
    }

    /// Makes the glow, if it is needed. Returns what tonemap.wgsl reads.
    pub fn prepare(
        &self,
        device: &wgpu::Device,
        pipelines: &Pipelines,
        needs_glow: bool,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &mut Option<&mut Profiler>,
    ) -> &wgpu::BindGroup {
        if !needs_glow {
            return &self.plain;
        }
        let glow = self.glow.get_or_init(|| self.glow(device, pipelines));
        let mut pass = gfx::compute_pass(encoder, profiler, "glow");
        let mut run = |pipeline, (bindings, size): &(wgpu::BindGroup, (u32, u32))| {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bindings, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
        };
        for (level, shrink) in glow.shrinks.iter().enumerate() {
            let is_first = level == 0;
            let pipeline = if is_first {
                &pipelines.shrink_first
            } else {
                &pipelines.shrink
            };
            run(pipeline, shrink);
        }
        for spread in &glow.spreads {
            run(&pipelines.spread, spread);
        }
        &glow.tonemap
    }

    fn glow(&self, device: &wgpu::Device, pipelines: &Pipelines) -> Glow {
        let usage = wgpu::TextureUsages::STORAGE_BINDING;
        let texture = |label, size| gfx::texture(device, label, size, HDR_FORMAT, usage);
        let full = self.lit.hdr.texture().size();
        let mut size = (full.width, full.height);
        let mut small: Vec<(TextureView, (u32, u32))> = Vec::new();
        while small.len() < MOST_LEVELS && (small.is_empty() || size.1 >= SMALLEST * 2) {
            size = (size.0.div_ceil(2), size.1.div_ceil(2));
            small.push((texture("smaller picture", size), size));
        }
        let sampler = || wgpu::BindingResource::Sampler(&self.lit.sampler);
        let shrinks = (small.iter().enumerate())
            .map(|(level, (output, size))| {
                let (pipeline, input) = match level {
                    0 => (&pipelines.shrink_first, &self.lit.hdr),
                    _ => (&pipelines.shrink, &small[level - 1].0),
                };
                let layout = pipeline.get_bind_group_layout(0);
                let resources = [(1, view(input)), (2, sampler()), (3, view(output))];
                (gfx::bind(device, &layout, &resources), *size)
            })
            .collect();
        // The smallest one is spread over the next larger one, and so on.
        let (mut wide, _) = small[small.len() - 1].clone();
        let mut spreads = Vec::new();
        for (sharp, size) in small.iter().rev().skip(1) {
            let output = texture("glow", *size);
            let layout = pipelines.spread.get_bind_group_layout(0);
            let resources = [
                (1, view(sharp)),
                (2, sampler()),
                (3, view(&output)),
                (4, view(&wide)),
            ];
            spreads.push((gfx::bind(device, &layout, &resources), *size));
            wide = output;
        }
        Glow {
            shrinks,
            spreads,
            tonemap: self.lit.bind(device, pipelines, &wide),
        }
    }
}
