//! What a film camera does to the finished picture: bright things glow, and the exposure follows how
//! bright the picture is. The rest is in tonemap.wgsl. `Look` in sky.rs has the settings.

use std::cell::OnceCell;

use wgpu::{BufferUsages, TextureView};

use crate::{
    gfx::{self, view},
    profiler::Profiler,
    renderer::HDR_FORMAT,
};

/// The smallest version of the picture is at least this high, in pixels.
const SMALLEST: u32 = 8;
const MOST_LEVELS: usize = 8;
/// The version that the brightness is measured in.
const MEASURED: usize = 2;

pub struct Pipelines {
    shrink: wgpu::ComputePipeline,
    shrink_first: wgpu::ComputePipeline,
    spread: wgpu::ComputePipeline,
    measure: wgpu::ComputePipeline,
    pub tonemap: wgpu::RenderPipeline,
    /// Stand in for the glow and the exposure while they are not needed.
    nothing: TextureView,
    unknown: wgpu::Buffer,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device, tonemap: wgpu::RenderPipeline) -> Self {
        let module = gfx::shader(device, "film", include_str!("shaders/film.wgsl"));
        let pipeline = |name| gfx::compute_pipeline(device, name, &module, name);
        let usage = wgpu::TextureUsages::empty();
        Self {
            shrink: pipeline("shrink"),
            shrink_first: pipeline("shrink_first"),
            spread: pipeline("spread"),
            measure: pipeline("measure"),
            tonemap,
            nothing: gfx::texture(device, "no glow", (1, 1), HDR_FORMAT, usage),
            unknown: exposure(device),
        }
    }
}

/// One number: what the picture is multiplied by, or 0 before the first.
fn exposure(device: &wgpu::Device) -> wgpu::Buffer {
    gfx::buffer(device, "exposure", &[0.0_f32], BufferUsages::STORAGE)
}

/// Smaller and smaller versions of a picture, and what is made of them.
struct Glow {
    /// Each with its size.
    shrinks: Vec<(wgpu::BindGroup, (u32, u32))>,
    /// From the smallest to the largest.
    spreads: Vec<(wgpu::BindGroup, (u32, u32))>,
    measure: wgpu::BindGroup,
    tonemap: wgpu::BindGroup,
}

/// A lit picture that gets shown.
pub struct Shown {
    frame_buffer: wgpu::Buffer,
    sampler: wgpu::Sampler,
    hdr: TextureView,
    plain: wgpu::BindGroup,
    /// Made when it is first needed.
    glow: OnceCell<Glow>,
}

impl Shown {
    pub fn new(
        device: &wgpu::Device,
        pipelines: &Pipelines,
        frame_buffer: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
        hdr: &TextureView,
    ) -> Self {
        Self {
            frame_buffer: frame_buffer.clone(),
            sampler: sampler.clone(),
            hdr: hdr.clone(),
            plain: shown_with(
                device,
                pipelines,
                (frame_buffer, sampler, hdr),
                &pipelines.nothing,
                &pipelines.unknown,
            ),
            glow: OnceCell::new(),
        }
    }

    /// Finds the glow and the exposure, if they are needed. Returns what tonemap.wgsl reads.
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
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("glow"),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.compute("glow")),
        });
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
        pass.set_pipeline(&pipelines.measure);
        pass.set_bind_group(0, &glow.measure, &[]);
        pass.dispatch_workgroups(1, 1, 1);
        &glow.tonemap
    }

    fn glow(&self, device: &wgpu::Device, pipelines: &Pipelines) -> Glow {
        let usage = wgpu::TextureUsages::STORAGE_BINDING;
        let texture = |label, size| gfx::texture(device, label, size, HDR_FORMAT, usage);
        let full = self.hdr.texture().size();
        let mut size = (full.width, full.height);
        let mut small: Vec<(TextureView, (u32, u32))> = Vec::new();
        while small.len() < MOST_LEVELS && (small.is_empty() || size.1 >= SMALLEST * 2) {
            size = (size.0.div_ceil(2), size.1.div_ceil(2));
            small.push((texture("smaller picture", size), size));
        }
        let sampler = || wgpu::BindingResource::Sampler(&self.sampler);
        let shrinks = (small.iter().enumerate())
            .map(|(level, (output, size))| {
                let (pipeline, input) = match level {
                    0 => (&pipelines.shrink_first, &self.hdr),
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
        let exposure = exposure(device);
        let (measured, _) = &small[MEASURED.min(small.len() - 1)];
        let measure = gfx::bind(
            device,
            &pipelines.measure.get_bind_group_layout(0),
            &[
                (0, self.frame_buffer.as_entire_binding()),
                (1, view(measured)),
                (2, sampler()),
                (5, exposure.as_entire_binding()),
            ],
        );
        let lit = (&self.frame_buffer, &self.sampler, &self.hdr);
        Glow {
            shrinks,
            spreads,
            measure,
            tonemap: shown_with(device, pipelines, lit, &wide, &exposure),
        }
    }
}

fn shown_with(
    device: &wgpu::Device,
    pipelines: &Pipelines,
    (frame_buffer, sampler, hdr): (&wgpu::Buffer, &wgpu::Sampler, &TextureView),
    glow: &TextureView,
    exposure: &wgpu::Buffer,
) -> wgpu::BindGroup {
    gfx::bind(
        device,
        &pipelines.tonemap.get_bind_group_layout(0),
        &[
            (0, frame_buffer.as_entire_binding()),
            (1, view(hdr)),
            (2, wgpu::BindingResource::Sampler(sampler)),
            (3, view(glow)),
            (4, exposure.as_entire_binding()),
        ],
    )
}
