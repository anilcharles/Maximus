//! Finds what is hidden behind other things, so that it isn't drawn.
//!
//! First comes everything that was seen in the last frame. The depth of that picture is made
//! smaller and smaller, and each other object is compared with the size that shows it in a few
//! pixels. Those that aren't behind it are drawn, too. So nothing is ever missing. After "GPU-Driven
//! Rendering Pipelines" (Haar and Aaltonen, 2015).

use glam::UVec2;
use wgpu::TextureView;

use crate::{
    gfx::{self, view},
    profiler::Profiler,
};

pub struct Pipelines {
    first: wgpu::ComputePipeline,
    next: wgpu::ComputePipeline,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device) -> Self {
        let source = include_str!("shaders/depth_pyramid.wgsl");
        let module = gfx::shader(device, "depth pyramid", source);
        Self {
            first: gfx::compute_pipeline(device, "depth pyramid", &module, "shrink_depth"),
            next: gfx::compute_pipeline(device, "depth pyramid", &module, "shrink"),
        }
    }
}

/// The depth in smaller and smaller sizes.
pub struct Pyramid {
    pub all: TextureView,
    /// What makes each size, and how large it is.
    steps: Vec<(wgpu::BindGroup, UVec2)>,
}

/// The largest power of two below each side, so that every other size has exactly half as many.
fn first_size(size: UVec2) -> UVec2 {
    let side = |length: u32| (length.max(2).next_power_of_two() / 2).max(1);
    UVec2::new(side(size.x), side(size.y))
}

impl Pyramid {
    pub fn new(
        device: &wgpu::Device,
        pipelines: &Pipelines,
        size: UVec2,
        depth: &TextureView,
    ) -> Self {
        let first = first_size(size);
        let count = first.max_element().ilog2() + 1;
        let sizes = gfx::levels(
            device,
            "depth pyramid",
            first.into(),
            wgpu::TextureFormat::R32Float,
            count,
        );
        let steps = (sizes.each.iter().enumerate())
            .map(|(level, (output, size))| {
                let (pipeline, source) = match level {
                    0 => (&pipelines.first, (0, view(depth))),
                    _ => (&pipelines.next, (1, view(&sizes.each[level - 1].0))),
                };
                let layout = pipeline.get_bind_group_layout(0);
                let bindings = gfx::bind(device, &layout, &[source, (2, view(output))]);
                (bindings, UVec2::from(*size))
            })
            .collect();
        Self {
            all: sizes.all,
            steps,
        }
    }

    pub fn update(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &Pipelines,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let mut pass = gfx::compute_pass(encoder, profiler, "depth pyramid");
        for (step, (bindings, size)) in self.steps.iter().enumerate() {
            let pipeline = if step == 0 {
                &pipelines.first
            } else {
                &pipelines.next
            };
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bindings, &[]);
            pass.dispatch_workgroups(size.x.div_ceil(8), size.y.div_ceil(8), 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pyramid_starts_with_a_power_of_two() {
        for (size, expected) in [
            ((1920, 1080), (1024, 1024)),
            ((1024, 1), (512, 1)),
            ((3, 2), (2, 1)),
        ] {
            assert_eq!(first_size(size.into()), expected.into());
        }
    }
}
