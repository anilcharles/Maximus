//! Shows dark places brighter and bright ones darker, like a camera or an eye that gets used to the
//! light. See exposure.wgsl.

use wgpu::{BufferUsages as Usage, TextureView};

use crate::{
    gfx::{self, view},
    profiler::Profiler,
};

/// How many places of the picture it looks at. Must match `PLACES` in exposure.wgsl.
const PLACES: (u32, u32) = (160, 90);

pub struct Pipelines {
    count: wgpu::ComputePipeline,
    settle: wgpu::ComputePipeline,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = gfx::shader(device, "exposure", include_str!("shaders/exposure.wgsl"));
        let [count, settle] =
            ["count", "settle"].map(|name| gfx::compute_pipeline(device, name, &module, name));
        Self { count, settle }
    }
}

/// How bright a picture is shown, which the next frame needs to know.
pub struct Exposure {
    pub state: wgpu::Buffer,
    counts: wgpu::Buffer,
    steps: wgpu::Buffer,
}

impl Exposure {
    pub fn new(device: &wgpu::Device) -> Self {
        let usage = Usage::STORAGE | Usage::COPY_SRC;
        Self {
            state: gfx::buffer(device, "exposure", &[0u32; 2], usage),
            counts: gfx::buffer(device, "brightness", &[0u32; 128], Usage::STORAGE),
            steps: gfx::buffer(
                device,
                "exposure steps",
                &[1.0f32; 4],
                Usage::UNIFORM | Usage::COPY_DST,
            ),
        }
    }

    /// Says how much time went by. Without it, the next picture gets the right brightness at once.
    pub fn wait(&self, queue: &wgpu::Queue, seconds: Option<f32>) {
        // Getting used to the dark takes longer.
        let steps = [1.5, 4.0].map(|speed: f32| {
            seconds.map_or(1.0, |seconds| 1.0 - (-seconds.max(0.0) * speed).exp())
        });
        let steps = [steps[0], steps[1], 0.0, 0.0];
        queue.write_buffer(&self.steps, 0, bytemuck::cast_slice(&steps));
    }
}

/// Measures one picture.
pub struct Meter([wgpu::BindGroup; 2]);

impl Meter {
    pub fn new(
        device: &wgpu::Device,
        pipelines: &Pipelines,
        exposure: &Exposure,
        picture: &TextureView,
        sampler: &wgpu::Sampler,
    ) -> Self {
        let counts = (3, exposure.counts.as_entire_binding());
        let count = [
            (1, view(picture)),
            (2, wgpu::BindingResource::Sampler(sampler)),
            counts.clone(),
        ];
        let settle = [
            counts,
            (4, exposure.state.as_entire_binding()),
            (5, exposure.steps.as_entire_binding()),
        ];
        Self([
            gfx::bind(device, &pipelines.count.get_bind_group_layout(0), &count),
            gfx::bind(device, &pipelines.settle.get_bind_group_layout(0), &settle),
        ])
    }

    pub fn measure(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &Pipelines,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let [count, settle] = &self.0;
        gfx::compute(
            encoder,
            profiler,
            "brightness",
            &pipelines.count,
            count,
            PLACES,
        );
        gfx::compute(
            encoder,
            profiler,
            "exposure",
            &pipelines.settle,
            settle,
            (1, 1),
        );
    }
}
