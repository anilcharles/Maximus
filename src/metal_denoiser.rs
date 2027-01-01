//! Lets MetalFX make a smooth picture from the few paths of a moving one, instead of the passes in
//! denoiser.rs. Apple trained it for this. It needs an M3 or later, and only works on macOS.
//!
//! It isn't in the settings yet. `MAXIMUS_METALFX_DENOISER=1` turns it on, to compare the two.

use glam::{Mat4, UVec2};

/// What it reads, all as large as the picture, and where it writes.
#[cfg_attr(
    not(all(target_os = "macos", target_arch = "aarch64")),
    expect(dead_code, reason = "only MetalFX reads it")
)]
pub struct Input<'a> {
    /// The picture with all its noise.
    pub color: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    pub motion: &'a wgpu::TextureView,
    pub matte_color: &'a wgpu::TextureView,
    pub glossy_color: &'a wgpu::TextureView,
    /// In the world, from -1 to 1.
    pub normal: &'a wgpu::TextureView,
    pub roughness: &'a wgpu::TextureView,
    pub output: &'a wgpu::TextureView,
    pub size: UVec2,
    /// From the world to the camera, and from there to the screen.
    pub view: Mat4,
    pub projection: Mat4,
    /// True if there is no earlier frame to use.
    pub reset: bool,
}

/// True if it was asked for and this computer can do it.
pub fn is_wanted(device: &wgpu::Device) -> bool {
    std::env::var_os("MAXIMUS_METALFX_DENOISER").is_some_and(|value| value != "0")
        && MetalDenoiser::is_possible(device)
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub use metal::MetalDenoiser;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod metal {
    use glam::Mat4;
    use objc2::{
        encode::{Encode, Encoding},
        msg_send,
        rc::Retained,
        runtime::{NSObjectProtocol, ProtocolObject},
        sel,
    };
    use objc2_metal::MTLPixelFormat;
    use objc2_metal_fx::{
        MTLFXTemporalDenoisedScaler, MTLFXTemporalDenoisedScalerBase,
        MTLFXTemporalDenoisedScalerDescriptor,
    };
    use wgpu::hal::api::Metal;

    use super::{Input, UVec2};

    /// `simd_float4x4`, which `objc2` doesn't know.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Matrix([std::arch::aarch64::float32x4_t; 4]);

    // SAFETY: this is how clang describes `simd_float4x4`: it has no code for the vectors in it.
    unsafe impl Encode for Matrix {
        const ENCODING: Encoding = Encoding::Struct("?", &[Encoding::Array(4, &Encoding::None)]);
    }

    impl From<Mat4> for Matrix {
        fn from(matrix: Mat4) -> Self {
            // SAFETY: each column is four numbers, as the vector is.
            Self(
                matrix
                    .to_cols_array_2d()
                    .map(|column| unsafe { std::arch::aarch64::vld1q_f32(column.as_ptr()) }),
            )
        }
    }

    pub struct MetalDenoiser(Retained<ProtocolObject<dyn MTLFXTemporalDenoisedScaler>>);

    // SAFETY: as for `Upscaler` in upscaler.rs.
    unsafe impl Send for MetalDenoiser {}

    impl MetalDenoiser {
        pub fn is_possible(device: &wgpu::Device) -> bool {
            // SAFETY: the raw device is only asked what it can do.
            unsafe {
                let device = device.as_hal::<Metal>();
                device.is_some_and(|device| {
                    MTLFXTemporalDenoisedScalerDescriptor::supportsDevice(device.raw_device())
                })
            }
        }

        /// `None` if this computer can't do it.
        pub fn new(device: &wgpu::Device, size: UVec2) -> Option<Self> {
            // SAFETY: the raw device is only used to create the scaler. The formats are those of
            // the textures in denoiser.rs and renderer.rs, and the sizes are not zero.
            unsafe {
                let device = device.as_hal::<Metal>()?;
                let device = device.raw_device();
                if !MTLFXTemporalDenoisedScalerDescriptor::supportsDevice(device) {
                    return None;
                }
                let descriptor = MTLFXTemporalDenoisedScalerDescriptor::new();
                descriptor.setColorTextureFormat(MTLPixelFormat::RGBA16Float);
                descriptor.setDepthTextureFormat(MTLPixelFormat::Depth32Float);
                descriptor.setMotionTextureFormat(MTLPixelFormat::RG16Float);
                descriptor.setDiffuseAlbedoTextureFormat(MTLPixelFormat::RGBA16Float);
                descriptor.setSpecularAlbedoTextureFormat(MTLPixelFormat::RGBA16Float);
                descriptor.setNormalTextureFormat(MTLPixelFormat::RGBA16Float);
                descriptor.setRoughnessTextureFormat(MTLPixelFormat::RGBA16Float);
                descriptor.setOutputTextureFormat(MTLPixelFormat::RGBA16Float);
                descriptor.setInputWidth(size.x as usize);
                descriptor.setInputHeight(size.y as usize);
                descriptor.setOutputWidth(size.x as usize);
                descriptor.setOutputHeight(size.y as usize);
                descriptor.setAutoExposureEnabled(true);
                descriptor.setRequiresSynchronousInitialization(true);
                descriptor
                    .newTemporalDenoisedScalerWithDevice(device)
                    .map(Self)
            }
        }

        /// Returns commands that must be submitted between those that make the input and those
        /// that use the output.
        pub fn encode(&self, device: &wgpu::Device, input: &Input) -> wgpu::CommandBuffer {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("MetalFX denoiser"),
            });
            let scaler = &*self.0;
            // SAFETY: the textures have the formats and sizes given to `new`. They stay alive
            // because the command buffers around this one use them too. This encoder is used
            // for nothing else. The matrices are only given to a scaler that takes them.
            unsafe {
                let raw = |view: &wgpu::TextureView| {
                    view.texture()
                        .as_hal::<Metal>()
                        .map(|texture| Retained::from(texture.raw_handle()))
                };
                scaler.setColorTexture(raw(input.color).as_deref());
                scaler.setDepthTexture(raw(input.depth).as_deref());
                scaler.setMotionTexture(raw(input.motion).as_deref());
                scaler.setDiffuseAlbedoTexture(raw(input.matte_color).as_deref());
                scaler.setSpecularAlbedoTexture(raw(input.glossy_color).as_deref());
                scaler.setNormalTexture(raw(input.normal).as_deref());
                scaler.setRoughnessTexture(raw(input.roughness).as_deref());
                scaler.setOutputTexture(raw(input.output).as_deref());
                // Path-traced frames aren't drawn to the side of each other.
                scaler.setJitterOffsetX(0.0);
                scaler.setJitterOffsetY(0.0);
                // As in upscaler.rs.
                scaler.setMotionVectorScaleX(-(input.size.x as f32));
                scaler.setMotionVectorScaleY(-(input.size.y as f32));
                scaler.setDepthReversed(true);
                scaler.setShouldResetHistory(input.reset);
                if scaler.respondsToSelector(sel!(setWorldToViewMatrix:)) {
                    let _: () = msg_send![scaler, setWorldToViewMatrix: Matrix::from(input.view)];
                }
                if scaler.respondsToSelector(sel!(setViewToClipMatrix:)) {
                    let _: () =
                        msg_send![scaler, setViewToClipMatrix: Matrix::from(input.projection)];
                }
                encoder.as_hal_mut::<Metal, _, _>(|encoder| {
                    if let Some(commands) = encoder.and_then(|e| e.raw_command_buffer()) {
                        scaler.encodeToCommandBuffer(commands);
                    }
                });
            }
            encoder.finish()
        }
    }
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
pub struct MetalDenoiser(std::convert::Infallible);

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
impl MetalDenoiser {
    pub fn is_possible(_: &wgpu::Device) -> bool {
        false
    }

    pub fn new(_: &wgpu::Device, _: UVec2) -> Option<Self> {
        None
    }

    pub fn encode(&self, _: &wgpu::Device, _: &Input) -> wgpu::CommandBuffer {
        match self.0 {}
    }
}
