//! Makes a smooth picture from very few paths of light, so that a scene can be played while it is
//! path traced. See denoise.wgsl for how.

use bytemuck::{Pod, Zeroable};
use wgpu::{BufferUsages, TextureUsages};

use crate::{
    gfx::{self, view},
    profiler::Profiler,
    renderer::{HDR_FORMAT, Renderer},
};

/// The gaps between the pixels that each pass blurs with. For a picture that starts from blocks of
/// pixels, the passes work at half the size and leave out the first.
const GAPS: [u32; 5] = [1, 2, 4, 8, 16];

/// Must match `Work` in denoise.wgsl, which explains it.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Work {
    pub first_row: u32,
    pub end_row: u32,
    pub block: u32,
    pub seed: u32,
    pub moved: u32,
    pub longest: f32,
    pub exact: f32,
    pub preview_block: u32,
    pub samples: u32,
    pub padding: [u32; 3],
}

/// Where the path tracer leaves matte and glossy light, and particles, which are put on top without any noise.
pub type Samples = [wgpu::TextureView; 3];

/// `size` is a single pixel if there is no denoiser.
pub fn create_samples(device: &wgpu::Device, size: (u32, u32)) -> Samples {
    ["new matte light", "new glossy light", "particle veil"]
        .map(|label| texture(device, label, size))
}

fn texture(device: &wgpu::Device, label: &str, size: (u32, u32)) -> wgpu::TextureView {
    gfx::texture(
        device,
        label,
        size,
        HDR_FORMAT,
        TextureUsages::STORAGE_BINDING,
    )
}

/// Its textures are as large as the picture, so another size needs a new one.
pub struct Denoiser {
    accumulate: wgpu::ComputePipeline,
    estimate: wgpu::ComputePipeline,
    smooth: wgpu::ComputePipeline,
    compose: wgpu::ComputePipeline,
    work: wgpu::Buffer,
    /// Each for writing to one half of the history, and reading the other.
    accumulate_bindings: [wgpu::BindGroup; 2],
    /// Also one for each of the two places where the first pass to run may read from.
    estimate_bindings: [[wgpu::BindGroup; 2]; 2],
    smooth_bindings: Vec<wgpu::BindGroup>,
    /// Each for one half of the history, which has what is still sharp.
    compose_bindings: [wgpu::BindGroup; 2],
    /// The half of the history that is written next.
    next: usize,
}

impl Denoiser {
    /// `total` is the exact picture so far, as in path_trace.wgsl.
    pub fn new(
        device: &wgpu::Device,
        renderer: &Renderer,
        samples: &Samples,
        total: &wgpu::Buffer,
    ) -> Self {
        let module = gfx::shader(device, "denoise", include_str!("shaders/denoise.wgsl"));
        let pipeline = |entry| gfx::compute_pipeline(device, entry, &module, entry);
        let accumulate = pipeline("accumulate");
        let estimate = pipeline("estimate");
        let smooth = pipeline("smooth_light");
        let compose = pipeline("compose");

        let size = renderer.size().into();
        let texture = |label| texture(device, label, size);
        let history =
            [(); 2].map(|()| ["matte history", "glossy history", "surface history"].map(texture));
        let smoothed = [(); 2].map(|()| ["smooth matte light", "smooth glossy light"].map(texture));
        let usage = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
        let work = gfx::buffer(device, "denoiser work", &[Work::zeroed()], usage);

        let frame = (0, renderer.frame_buffer().as_entire_binding());
        let work_binding = (1, work.as_entire_binding());
        let ([color, normal, motion], depth) = renderer.surfaces();
        let bind = |pipeline: &wgpu::ComputePipeline,
                    resources: &[(u32, wgpu::BindingResource)]| {
            gfx::bind(device, &pipeline.get_bind_group_layout(0), resources)
        };
        let accumulate_bindings = [0, 1].map(|next| {
            let (known, output) = (&history[1 - next], &history[next]);
            bind(
                &accumulate,
                &[
                    frame.clone(),
                    work_binding.clone(),
                    (4, view(normal)),
                    (5, view(depth)),
                    (6, view(motion)),
                    (7, view(&samples[0])),
                    (8, view(&samples[1])),
                    (9, view(&known[0])),
                    (10, view(&known[1])),
                    (11, view(&known[2])),
                    (12, view(&output[0])),
                    (13, view(&output[1])),
                    (14, view(&output[2])),
                ],
            )
        });
        let estimate_bindings = smoothed.each_ref().map(|to| {
            history.each_ref().map(|known| {
                bind(
                    &estimate,
                    &[
                        frame.clone(),
                        work_binding.clone(),
                        (4, view(normal)),
                        (5, view(depth)),
                        (9, view(&known[0])),
                        (10, view(&known[1])),
                        (11, view(&known[2])),
                        (12, view(&to[0])),
                        (13, view(&to[1])),
                    ],
                )
            })
        });
        let smooth_bindings = GAPS
            .iter()
            .enumerate()
            .map(|(pass, gap)| {
                let gap = [*gap, 0, 0, 0];
                let gap = gfx::buffer(device, "gap", &[gap], BufferUsages::UNIFORM);
                let (from, to) = (&smoothed[pass % 2], &smoothed[(pass + 1) % 2]);
                bind(
                    &smooth,
                    &[
                        frame.clone(),
                        work_binding.clone(),
                        (2, gap.as_entire_binding()),
                        (4, view(normal)),
                        (5, view(depth)),
                        (9, view(&from[0])),
                        (10, view(&from[1])),
                        (12, view(&to[0])),
                        (13, view(&to[1])),
                    ],
                )
            })
            .collect();
        let result = &smoothed[GAPS.len() % 2];
        let compose_bindings = history.each_ref().map(|known| {
            bind(
                &compose,
                &[
                    frame.clone(),
                    work_binding.clone(),
                    (3, view(color)),
                    (4, view(normal)),
                    (5, view(depth)),
                    (9, view(&result[0])),
                    (10, view(&result[1])),
                    (11, view(&known[2])),
                    (12, view(renderer.hdr())),
                    (15, total.as_entire_binding()),
                    (16, view(renderer.glow())),
                    (17, view(&known[0])),
                    (18, view(&known[1])),
                    (19, view(&samples[2])),
                    (20, view(&renderer.panorama().view)),
                    (
                        21,
                        wgpu::BindingResource::Sampler(&renderer.panorama().sampler),
                    ),
                ],
            )
        });
        Self {
            accumulate_bindings,
            estimate_bindings,
            smooth_bindings,
            compose_bindings,
            accumulate,
            estimate,
            smooth,
            compose,
            work,
            next: 0,
        }
    }

    /// Adds the new samples, and leaves a smooth picture in the renderer's `hdr`.
    pub fn draw(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        renderer: &Renderer,
        work: Work,
        profiler: &mut Option<&mut Profiler>,
    ) {
        queue.write_buffer(&self.work, 0, bytemuck::bytes_of(&work));
        let size: (u32, u32) = renderer.size().into();
        // As `spacing` in denoise.wgsl.
        let first = usize::from(work.preview_block > 1);
        let blurred = match first {
            0 => size,
            _ => (size.0.div_ceil(2), size.1.div_ceil(2)),
        };
        let mut run = |name, pipeline, bindings, size| {
            gfx::compute(encoder, profiler, name, pipeline, bindings, size);
        };
        let next = self.next;
        run(
            "accumulate",
            &self.accumulate,
            &self.accumulate_bindings[next],
            size,
        );
        let bindings = &self.estimate_bindings[first][next];
        run("estimate", &self.estimate, bindings, blurred);
        for bindings in &self.smooth_bindings[first..] {
            run("smooth", &self.smooth, bindings, blurred);
        }
        run("compose", &self.compose, &self.compose_bindings[next], size);
        self.next = 1 - next;
    }

    /// Leaves the exact picture in the renderer's `hdr` instead.
    pub fn show_exact(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        renderer: &Renderer,
    ) {
        let work = Work {
            exact: 1.0,
            ..Work::zeroed()
        };
        queue.write_buffer(&self.work, 0, bytemuck::bytes_of(&work));
        // Only the exact picture is seen, so either half of the history will do.
        let (pipeline, bindings) = (&self.compose, &self.compose_bindings[0]);
        let size = renderer.size().into();
        gfx::compute(encoder, &mut None, "compose", pipeline, bindings, size);
    }
}
