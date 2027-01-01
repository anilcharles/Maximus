//! Makes a small picture large, using earlier frames to fill in the details.
//!
//! Every frame is drawn a fraction of a pixel to the side of the one before, so together they
//! show more than one frame could. This uses MetalFX, so for now it only works on macOS. If MetalFX
//! can't go on, `Own` takes over, which needs nothing but a graphics card.

use glam::{UVec2, Vec2, vec2};
use wgpu::{BufferUsages, TextureView};

use crate::{
    gfx::{self, view},
    profiler::Profiler,
};

/// What is needed to upscale one frame.
#[cfg_attr(
    not(target_os = "macos"),
    expect(dead_code, reason = "only MetalFX reads it")
)]
pub struct Input<'a> {
    pub color: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    pub motion: &'a wgpu::TextureView,
    pub output: &'a wgpu::TextureView,
    pub size: UVec2,
    /// How far this frame is drawn to the side, in pixels.
    pub jitter: Vec2,
    /// True if there is no earlier frame to use.
    pub reset: bool,
}

/// How far to the side a frame is drawn, from -0.5 to 0.5 pixels to the right and down.
pub fn jitter(number: u32, input: UVec2, output: UVec2) -> Vec2 {
    // Eight places for each pixel of the finished picture.
    let scale = output.as_vec2() / input.as_vec2();
    let count = (8.0 * scale.element_product()).ceil() as u32;
    let index = number % count + 1;
    vec2(halton(index, 2), halton(index, 3)) - 0.5
}

/// Spreads numbers evenly between 0 and 1, however many there are.
fn halton(mut index: u32, base: u32) -> f32 {
    let (mut result, mut part) = (0.0, 1.0);
    while index > 0 {
        part /= base as f32;
        result += part * (index % base) as f32;
        index /= base;
    }
    result
}

/// Does the same as MetalFX with a shader of our own. See upscale.wgsl.
pub struct Own {
    pipeline: wgpu::ComputePipeline,
    bindings: wgpu::BindGroup,
    start: wgpu::Buffer,
    history: TextureView,
}

impl Own {
    /// `output` has to be readable by shaders, writable by them and copyable.
    pub fn new(
        device: &wgpu::Device,
        frame_buffer: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
        [color, depth, motion]: [&TextureView; 3],
        output: &TextureView,
    ) -> Self {
        let module = gfx::shader(device, "upscale", include_str!("shaders/upscale.wgsl"));
        let pipeline = gfx::compute_pipeline(device, "upscale", &module, "upscale");
        let large = output.texture();
        let size = (large.width(), large.height());
        let usage = wgpu::TextureUsages::COPY_DST;
        let history = gfx::texture(device, "upscaled before", size, large.format(), usage);
        let usage = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
        let start = gfx::buffer(device, "upscaling starts", &[1.0f32; 4], usage);
        let bindings = gfx::bind(
            device,
            &pipeline.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (1, view(color)),
                (2, view(depth)),
                (3, view(motion)),
                (4, wgpu::BindingResource::Sampler(sampler)),
                (5, view(&history)),
                (6, view(output)),
                (7, start.as_entire_binding()),
            ],
        );
        Self {
            pipeline,
            bindings,
            start,
            history,
        }
    }

    /// `reset` if there is no earlier frame to use.
    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        output: &TextureView,
        reset: bool,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let start = [f32::from(reset), 0.0, 0.0, 0.0];
        queue.write_buffer(&self.start, 0, bytemuck::bytes_of(&start));
        let output = output.texture();
        let size = (output.width(), output.height());
        let (pipeline, bindings) = (&self.pipeline, &self.bindings);
        gfx::compute(encoder, profiler, "upscale", pipeline, bindings, size);
        let known = self.history.texture().as_image_copy();
        encoder.copy_texture_to_texture(output.as_image_copy(), known, output.size());
    }
}

#[cfg(target_os = "macos")]
pub use metal::{Sent, Upscaler};

/// Other systems report a lost graphics card themselves.
#[cfg(not(target_os = "macos"))]
#[derive(Default)]
pub struct Sent {}

#[cfg(not(target_os = "macos"))]
impl Sent {
    pub fn watch(&self, _: &wgpu::Device) -> Option<wgpu::CommandBuffer> {
        None
    }

    pub fn has_failed(&self) -> bool {
        false
    }
}

#[cfg(target_os = "macos")]
mod metal {
    use objc2::{rc::Retained, runtime::ProtocolObject};
    use std::{cell::RefCell, collections::VecDeque};

    use objc2_metal::{MTLCommandBuffer, MTLCommandBufferStatus, MTLPixelFormat};
    use objc2_metal_fx::{
        MTLFXTemporalScaler, MTLFXTemporalScalerBase, MTLFXTemporalScalerDescriptor,
    };
    use wgpu::hal::api::Metal;

    use super::{Input, UVec2};

    type Commands = Retained<ProtocolObject<dyn MTLCommandBuffer>>;

    pub struct Upscaler {
        scaler: Retained<ProtocolObject<dyn MTLFXTemporalScaler>>,
        sent: Sent,
    }

    /// The commands of the last few frames, to notice when the graphics card gives up on one.
    #[derive(Default)]
    pub struct Sent(RefCell<VecDeque<Commands>>);

    /// More frames than are ever drawn at the same time.
    const KEPT: usize = 8;

    impl Sent {
        fn keep(&self, commands: &ProtocolObject<dyn MTLCommandBuffer>) {
            let mut sent = self.0.borrow_mut();
            sent.push_back(Retained::from(commands));
            if sent.len() > KEPT {
                sent.pop_front();
            }
        }

        /// Gives commands that do nothing, to be submitted after those of a frame. If the graphics
        /// card has given up, they fail as well. They are apart from the frame because `wgpu`
        /// doesn't let anyone see the raw commands of an encoder that it wrote to.
        pub fn watch(&self, device: &wgpu::Device) -> Option<wgpu::CommandBuffer> {
            let mut encoder = device.create_command_encoder(&Default::default());
            // SAFETY: the raw commands are only asked how they went.
            unsafe {
                encoder.as_hal_mut::<Metal, _, _>(|encoder| {
                    if let Some(commands) = encoder.and_then(|e| e.raw_command_buffer()) {
                        self.keep(commands);
                    }
                });
            }
            Some(encoder.finish())
        }

        /// True once the graphics card gave up on a frame. It then draws nothing more for this
        /// device.
        pub fn has_failed(&self) -> bool {
            let failed = |commands: &Commands| commands.status() == MTLCommandBufferStatus::Error;
            self.0.borrow().iter().any(failed)
        }
    }

    // SAFETY: a whole renderer can be made by one thread and handed to another, see
    // material_preview.rs. Only the one that has it uses the scaler, and Metal does not tie it to
    // the thread that made it.
    unsafe impl Send for Upscaler {}

    impl Upscaler {
        pub fn is_possible(device: &wgpu::Device) -> bool {
            // SAFETY: the raw device is only asked what it can do.
            unsafe {
                let device = device.as_hal::<Metal>();
                device.is_some_and(|device| {
                    MTLFXTemporalScalerDescriptor::supportsDevice(device.raw_device())
                })
            }
        }

        /// `None` if this computer can't do it.
        pub fn new(device: &wgpu::Device, input: UVec2, output: UVec2) -> Option<Self> {
            // SAFETY: the raw device is only used to create the scaler. The formats are those
            // of the textures in renderer.rs, and the sizes are not zero.
            unsafe {
                let device = device.as_hal::<Metal>()?;
                let device = device.raw_device();
                if !MTLFXTemporalScalerDescriptor::supportsDevice(device) {
                    return None;
                }
                let descriptor = MTLFXTemporalScalerDescriptor::new();
                descriptor.setColorTextureFormat(MTLPixelFormat::RGBA16Float);
                descriptor.setDepthTextureFormat(MTLPixelFormat::Depth32Float);
                descriptor.setMotionTextureFormat(MTLPixelFormat::RG16Float);
                descriptor.setOutputTextureFormat(MTLPixelFormat::RGBA16Float);
                descriptor.setInputWidth(input.x as usize);
                descriptor.setInputHeight(input.y as usize);
                descriptor.setOutputWidth(output.x as usize);
                descriptor.setOutputHeight(output.y as usize);
                // Otherwise the first frames use a slower version, which would disturb timing.
                descriptor.setRequiresSynchronousInitialization(true);
                let scaler = descriptor.newTemporalScalerWithDevice(device)?;
                Some(Self {
                    scaler,
                    sent: Sent::default(),
                })
            }
        }

        /// True once the graphics card gave up on a frame, which it does after a few seconds.
        /// MetalFX must not be used after that: a part of it runs on the neural engine, waits for
        /// the frame that never came, and then ends the whole program.
        pub fn has_failed(&self) -> bool {
            self.sent.has_failed()
        }

        /// Returns commands that must be submitted between those that draw the input and those
        /// that use the output.
        pub fn encode(&self, device: &wgpu::Device, input: &Input) -> wgpu::CommandBuffer {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("upscale"),
            });
            let scaler = &self.scaler;
            // SAFETY: the textures have the formats and sizes given to `new`. They stay alive
            // because the command buffers around this one use them too. This encoder is used
            // for nothing else.
            unsafe {
                let raw = |view: &wgpu::TextureView| {
                    view.texture()
                        .as_hal::<Metal>()
                        .map(|texture| Retained::from(texture.raw_handle()))
                };
                scaler.setColorTexture(raw(input.color).as_deref());
                scaler.setDepthTexture(raw(input.depth).as_deref());
                scaler.setMotionTexture(raw(input.motion).as_deref());
                scaler.setOutputTexture(raw(input.output).as_deref());
                scaler.setInputContentWidth(input.size.x as usize);
                scaler.setInputContentHeight(input.size.y as usize);
                scaler.setJitterOffsetX(input.jitter.x);
                scaler.setJitterOffsetY(input.jitter.y);
                // MetalFX wants the way back to the previous frame, in pixels. The signs here
                // and above gave the sharpest edges out of all combinations.
                scaler.setMotionVectorScaleX(-(input.size.x as f32));
                scaler.setMotionVectorScaleY(-(input.size.y as f32));
                scaler.setDepthReversed(true);
                scaler.setReset(input.reset);
                encoder.as_hal_mut::<Metal, _, _>(|encoder| {
                    if let Some(commands) = encoder.and_then(|e| e.raw_command_buffer()) {
                        scaler.encodeToCommandBuffer(commands);
                        self.sent.keep(commands);
                    }
                });
            }
            encoder.finish()
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub struct Upscaler(std::convert::Infallible);

#[cfg(not(target_os = "macos"))]
impl Upscaler {
    pub fn is_possible(_: &wgpu::Device) -> bool {
        false
    }

    pub fn new(_: &wgpu::Device, _: UVec2, _: UVec2) -> Option<Self> {
        None
    }

    pub fn has_failed(&self) -> bool {
        match self.0 {}
    }

    pub fn encode(&self, _: &wgpu::Device, _: &Input) -> wgpu::CommandBuffer {
        match self.0 {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_spread_evenly_around_the_pixel() {
        let (input, output) = (UVec2::splat(100), UVec2::splat(200));
        let all: Vec<_> = (0..32).map(|i| jitter(i, input, output)).collect();
        assert!(all.iter().all(|j| j.abs().max_element() <= 0.5));
        let average = all.iter().sum::<Vec2>() / 32.0;
        assert!(average.length() < 0.05, "{average}");
        assert_eq!(jitter(0, input, output), jitter(32, input, output));
    }
}
