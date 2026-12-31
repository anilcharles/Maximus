//! Depth of field and motion blur, as a camera's lens and shutter make them. See lens.wgsl.

use glam::UVec2;
use wgpu::{BufferUsages, TextureUsages as Usage, TextureView};

use crate::{
    gfx::{self, view},
    profiler::Profiler,
    renderer::HDR_FORMAT,
    settings::Settings,
};

/// The side of the squares of pixels that are looked at together. Must match `TILE` in lens.wgsl.
const TILE: u32 = 32;

pub struct Pipelines {
    find_focus: wgpu::ComputePipeline,
    find_tiles: wgpu::ComputePipeline,
    spread_tiles: wgpu::ComputePipeline,
    blur_by_focus: wgpu::ComputePipeline,
    smooth_focus: wgpu::ComputePipeline,
    blur_by_motion: wgpu::ComputePipeline,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = gfx::shader(device, "lens", include_str!("shaders/lens.wgsl"));
        let new = |name| gfx::compute_pipeline(device, name, &module, name);
        Self {
            find_focus: new("find_focus"),
            find_tiles: new("find_tiles"),
            spread_tiles: new("spread_tiles"),
            blur_by_focus: new("blur_by_focus"),
            smooth_focus: new("smooth_focus"),
            blur_by_motion: new("blur_by_motion"),
        }
    }
}

pub struct Inputs<'a> {
    pub frame_buffer: &'a wgpu::Buffer,
    pub sampler: &'a wgpu::Sampler,
    pub picture: &'a TextureView,
    pub depth: &'a TextureView,
    pub motion: &'a TextureView,
}

struct Pass {
    name: &'static str,
    pipeline: wgpu::ComputePipeline,
    bindings: wgpu::BindGroup,
    size: (u32, u32),
}

impl Pass {
    fn new(
        device: &wgpu::Device,
        name: &'static str,
        pipeline: &wgpu::ComputePipeline,
        bindings: &[(u32, wgpu::BindingResource)],
        size: UVec2,
    ) -> Self {
        Self {
            name,
            pipeline: pipeline.clone(),
            bindings: gfx::bind(device, &pipeline.get_bind_group_layout(0), bindings),
            size: size.into(),
        }
    }
}

pub struct Lens {
    passes: Vec<Pass>,
    steps: wgpu::Buffer,
    /// The finished picture.
    pub shown: TextureView,
}

/// True if something is blurred.
pub fn is_wanted(settings: Settings) -> bool {
    settings.has("depthoffield") || settings.has("motionblur")
}

impl Lens {
    /// Only if `is_wanted`. `size` is that of the finished picture.
    pub fn new(
        device: &wgpu::Device,
        pipelines: &Pipelines,
        size: UVec2,
        settings: Settings,
        inputs: Inputs,
    ) -> Self {
        let small = size.map(|side| side.div_ceil(TILE));
        let texture = |label, size: UVec2| {
            gfx::texture(
                device,
                label,
                size.into(),
                HDR_FORMAT,
                Usage::STORAGE_BINDING,
            )
        };
        let [own, around] = ["blur of tiles", "blur around tiles"].map(|name| texture(name, small));
        let usage = BufferUsages::STORAGE;
        let focus = gfx::buffer(device, "focus", &[0u32; 2], usage);
        let usage = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
        let steps = gfx::buffer(device, "focus steps", &[1.0f32; 4], usage);
        let mut passes = Vec::new();
        let frame = (0, inputs.frame_buffer.as_entire_binding());
        let depth = (2, view(inputs.depth));
        let motion = (3, view(inputs.motion));
        let sampler = (4, wgpu::BindingResource::Sampler(inputs.sampler));
        let focus = (8, focus.as_entire_binding());
        if settings.has("depthoffield") {
            let steps = (9, steps.as_entire_binding());
            let bindings = [frame.clone(), depth.clone(), focus.clone(), steps];
            passes.push(Pass::new(
                device,
                "focus",
                &pipelines.find_focus,
                &bindings,
                UVec2::ONE,
            ));
        }
        passes.push(Pass::new(
            device,
            "blur of tiles",
            &pipelines.find_tiles,
            &[
                frame.clone(),
                (1, view(inputs.picture)),
                depth.clone(),
                motion.clone(),
                (6, view(&own)),
                focus.clone(),
            ],
            small,
        ));
        passes.push(Pass::new(
            device,
            "blur around tiles",
            &pipelines.spread_tiles,
            &[(5, view(&own)), (6, view(&around))],
            small,
        ));
        let mut shown = inputs.picture.clone();
        if settings.has("depthoffield") {
            let [blurred, smooth] =
                ["out of focus", "smooth focus"].map(|name| texture(name, size));
            passes.push(Pass::new(
                device,
                "depth of field",
                &pipelines.blur_by_focus,
                &[
                    frame.clone(),
                    (1, view(&shown)),
                    depth.clone(),
                    sampler.clone(),
                    (5, view(&around)),
                    (7, view(&blurred)),
                    focus,
                ],
                size,
            ));
            passes.push(Pass::new(
                device,
                "smooth focus",
                &pipelines.smooth_focus,
                &[(1, view(&blurred)), (7, view(&smooth))],
                size,
            ));
            shown = smooth;
        }
        if settings.has("motionblur") {
            let moved = texture("motion blur", size);
            passes.push(Pass::new(
                device,
                "motion blur",
                &pipelines.blur_by_motion,
                &[
                    frame,
                    (1, view(&shown)),
                    depth,
                    motion,
                    sampler,
                    (5, view(&around)),
                    (7, view(&moved)),
                ],
                size,
            ));
            shown = moved;
        }
        Self {
            passes,
            steps,
            shown,
        }
    }

    /// Says how much time went by, because a lens takes a while to focus on something else. Without
    /// it, the next picture is sharp at once.
    pub fn wait(&self, queue: &wgpu::Queue, seconds: Option<f32>) {
        let step = seconds.map_or(1.0, |seconds| 1.0 - (-seconds.max(0.0) * 6.0).exp());
        queue.write_buffer(&self.steps, 0, bytemuck::cast_slice(&[step; 4]));
    }

    pub fn draw(&self, encoder: &mut wgpu::CommandEncoder, profiler: &mut Option<&mut Profiler>) {
        for pass in &self.passes {
            let (pipeline, bindings) = (&pass.pipeline, &pass.bindings);
            gfx::compute(encoder, profiler, pass.name, pipeline, bindings, pass.size);
        }
    }
}
