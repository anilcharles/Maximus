//! DLSS itself. The crate `dlss_wgpu` does the upscaling. It knows no made-up pictures, so those talk
//! to NVIDIA's library, NGX, themselves. Both only work with Vulkan.

use std::{
    collections::HashSet,
    ffi::{CStr, c_char, c_int, c_uint, c_void},
    mem::ManuallyDrop,
    ptr,
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
};

use ash::vk;
use dlss_wgpu::{
    DlssPerfQualityMode as Quality, DlssSdk, FeatureSupport,
    super_resolution::{
        DlssSuperResolution, DlssSuperResolutionExposure, DlssSuperResolutionRenderParameters,
    },
};
use glam::{Mat4, UVec2};
use uuid::Uuid;
use wgpu::{TextureUsages as Usage, hal::api::Vulkan, wgt::TextureUses};

use super::Between;
use crate::{camera::NEAR, settings::FRAMES, upscaler::Input};

/// Tells NVIDIA's library which program this is. Random, and always the same.
const PROJECT: Uuid = Uuid::from_u128(0x8a41884df7e4cefaa1d7770a15a2293);
/// The number of NVIDIA among the makers of graphics cards.
const NVIDIA: u32 = 0x10de;
/// What pictures are made up in, and how Vulkan calls it. The colors are those of the screen.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const RAW_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;

/// NVIDIA's library, opened for one graphics card.
#[derive(Clone)]
pub struct Dlss {
    sdk: Arc<Mutex<DlssSdk>>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    most_frames: u32,
}

impl Dlss {
    /// Connects to Vulkan with what DLSS needs. `None` without a graphics card from NVIDIA.
    pub fn instance(wanted: &wgpu::InstanceDescriptor) -> Option<wgpu::Instance> {
        if !wanted.backends.contains(wgpu::Backends::VULKAN) {
            return None;
        }
        let mut support = FeatureSupport::default();
        let instance = dlss_wgpu::create_instance(PROJECT, wanted, &mut support)
            .inspect_err(|error| log::info!("no DLSS: {error}"))
            .ok()?;
        let cards = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
        let fits = support.super_resolution_supported
            && (cards.iter()).any(|card| card.get_info().vendor == NVIDIA);
        fits.then_some(instance)
    }

    /// Opens the graphics card with what DLSS needs. `None` if that doesn't work.
    pub fn open(
        adapter: &wgpu::Adapter,
        wanted: &wgpu::DeviceDescriptor,
    ) -> Option<(wgpu::Device, wgpu::Queue, Self)> {
        let info = adapter.get_info();
        if info.vendor != NVIDIA || info.backend != wgpu::Backend::Vulkan {
            return None;
        }
        let mut support = FeatureSupport::default();
        let limits = Some(wanted.required_limits.clone());
        let (device, queue) =
            dlss_wgpu::request_device(PROJECT, adapter, wanted, &mut support, limits)
                .inspect_err(|error| log::warn!("no DLSS: {error}"))
                .ok()?;
        if !support.super_resolution_supported {
            log::warn!("no DLSS: the graphics card or its driver can't do it");
            return None;
        }
        let sdk = DlssSdk::new(PROJECT, device.clone())
            .inspect_err(|error| log::warn!("no DLSS: {error}"))
            .ok()?;
        let most_frames = most_frames();
        log::info!("DLSS is there, with up to {most_frames} pictures for each that is drawn");
        let dlss = Self {
            sdk,
            adapter: adapter.clone(),
            device: device.clone(),
            most_frames,
        };
        Some((device, queue, dlss))
    }

    /// How many pictures can be shown for each one that is drawn. 1 if none can be made up.
    pub fn most_frames(&self) -> u32 {
        self.most_frames
    }

    /// Makes pictures of the size `output` out of smaller ones, in the mode at `place` in `MODES`.
    pub fn scaler(&self, queue: &wgpu::Queue, output: UVec2, place: usize) -> Option<Scaler> {
        use dlss_wgpu::DlssFeatureFlags as Flags;
        let quality = [
            Quality::Quality,
            Quality::Balanced,
            Quality::Performance,
            Quality::UltraPerformance,
            Quality::Dlaa,
        ][place];
        // The exposure of Maximus comes later, so DLSS has to find out itself how bright it is.
        let flags = Flags::HighDynamicRange
            | Flags::LowResolutionMotionVectors
            | Flags::InvertedDepth
            | Flags::AutoExposure;
        let sdk = self.sdk.clone();
        DlssSuperResolution::new(output.into(), quality, flags, sdk, &self.device, queue)
            .inspect_err(|error| log::warn!("could not start DLSS: {error}"))
            .ok()
            .map(|scaler| Scaler {
                size: scaler.render_resolution().into(),
                scaler,
                adapter: self.adapter.clone(),
            })
    }

    /// Makes up pictures of the first size, from depth and motion of the second.
    pub fn generator(&self, queue: &wgpu::Queue, sizes: [UVec2; 2]) -> Option<Generator> {
        if self.most_frames < 2 {
            return None;
        }
        Generator::new(self, queue, sizes)
            .inspect_err(|error| log::warn!("could not start DLSS Frame Generation: {error}"))
            .ok()
    }
}

/// Asks NGX, which has to be running.
fn most_frames() -> u32 {
    let Ok(parameters) = Parameters::new() else {
        return 1;
    };
    if parameters.get(c"FrameGeneration.Available") != Some(1) {
        let why = parameters.get(c"FrameGeneration.FeatureInitResult");
        log::info!("no DLSS Frame Generation: {:#x}", why.unwrap_or_default());
        return 1;
    }
    // How many are made up between two that are drawn.
    let most = parameters.get(c"DLSSG.MultiFrameCountMax").unwrap_or(1);
    (most.max(1) + 1).min(*FRAMES.end())
}

/// Makes a small picture large.
pub struct Scaler {
    scaler: DlssSuperResolution,
    size: UVec2,
    adapter: wgpu::Adapter,
}

impl Scaler {
    /// How large the picture has to be drawn.
    pub fn size(&self) -> UVec2 {
        self.size
    }

    /// Returns commands that must be submitted right after those of `encoder`.
    pub fn encode(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        input: &Input,
    ) -> Option<wgpu::CommandBuffer> {
        let parameters = DlssSuperResolutionRenderParameters {
            color: input.color,
            depth: input.depth,
            motion_vectors: input.motion,
            exposure: DlssSuperResolutionExposure::Automatic,
            bias: None,
            dlss_output: input.output,
            reset: input.reset,
            jitter_offset: input.jitter.into(),
            partial_texture_size: Some(input.size.into()),
            // It wants the way back to the previous frame, in pixels.
            motion_vector_scale: Some((-input.size.as_vec2()).into()),
        };
        (self.scaler.render(parameters, encoder, &self.adapter))
            .inspect_err(|error| warn_once(&format!("DLSS failed: {error}")))
            .ok()
    }
}

/// A frame that fails is followed by many more.
fn warn_once(text: &str) {
    static KNOWN: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if known.insert(text.into()) {
        log::warn!("{text}");
    }
}

/// Makes up pictures between two that were drawn.
pub struct Generator {
    feature: Arc<Feature>,
    device: wgpu::Device,
    /// What was drawn, and the same texture for writing linear colors to it.
    drawn: wgpu::TextureView,
    linear: wgpu::TextureView,
    copier: wgpu::util::TextureBlitter,
    made_up: wgpu::TextureView,
}

impl Generator {
    fn new(dlss: &Dlss, queue: &wgpu::Queue, [size, drawn]: [UVec2; 2]) -> Result<Self, Failed> {
        let device = &dlss.device;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("start making up pictures"),
        });
        let feature = {
            let _locked = lock(&dlss.sdk);
            let parameters = Parameters::new()?;
            parameters.set(c"CreationNodeMask", 1);
            parameters.set(c"VisibilityNodeMask", 1);
            parameters.set(c"Width", size.x);
            parameters.set(c"Height", size.y);
            parameters.set(c"DLSSG.InternalWidth", drawn.x);
            parameters.set(c"DLSSG.InternalHeight", drawn.y);
            parameters.set(c"DLSSG.DynamicResolution", 0);
            parameters.set(c"DLSSG.BackbufferFormat", RAW_FORMAT.as_raw() as u32);
            let mut handle = ptr::null_mut();
            // SAFETY: the commands are being recorded, and only for this. NGX was started for this
            // device, and is locked.
            let result = unsafe {
                encoder.as_hal_mut::<Vulkan, _, _>(|encoder| {
                    let commands = encoder.expect("DLSS runs on Vulkan").raw_handle();
                    NVSDK_NGX_VULKAN_CreateFeature(
                        commands,
                        FRAME_GENERATION,
                        parameters.0,
                        &mut handle,
                    )
                })
            };
            check(result)?;
            Arc::new(Feature {
                handle,
                parameters: ManuallyDrop::new(parameters),
                sdk: dlss.sdk.clone(),
            })
        };
        let kept = feature.clone();
        encoder.on_submitted_work_done(move || drop(kept));
        queue.submit([encoder.finish()]);

        let texture = |label, usage, view_formats: &[_]| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: usage | Usage::TEXTURE_BINDING,
                view_formats,
                texture_binding_view_dimension: None,
            })
        };
        let screen = FORMAT.add_srgb_suffix();
        let drawn = texture("drawn picture", Usage::RENDER_ATTACHMENT, &[screen]);
        let made_up = texture(
            "made-up picture",
            Usage::STORAGE_BINDING | Usage::COPY_SRC,
            &[],
        );
        Ok(Self {
            feature,
            device: device.clone(),
            linear: drawn.create_view(&wgpu::TextureViewDescriptor {
                format: Some(screen),
                usage: Some(Usage::RENDER_ATTACHMENT),
                ..Default::default()
            }),
            drawn: drawn.create_view(&Default::default()),
            copier: wgpu::util::TextureBlitter::new(device, screen),
            made_up: made_up.create_view(&Default::default()),
        })
    }

    /// The last picture that was made up, in the colors of the screen.
    pub fn picture(&self) -> &wgpu::TextureView {
        &self.made_up
    }

    /// Makes up a picture between the last drawn one and this: number `index` of `count`, from 1.
    /// They have to be made in order. Returns false if that failed.
    pub fn draw(&mut self, queue: &wgpu::Queue, between: &Between, index: u32, count: u32) -> bool {
        let Between {
            shown,
            depth,
            motion,
            moved,
        } = between;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        if index == 1 {
            (self.copier).copy(&self.device, &mut encoder, shown, &self.linear);
        }
        let read = [&self.drawn, *depth, *motion].map(|view| (view, TextureUses::RESOURCE));
        let used = read
            .into_iter()
            .chain([(&self.made_up, TextureUses::STORAGE_READ_WRITE)]);
        encoder.transition_resources(
            std::iter::empty(),
            used.map(|(view, state)| wgpu::wgt::TextureTransition {
                texture: view.texture(),
                selector: None,
                state,
            }),
        );
        // `wgpu` can't see what is written to it, and would clear it before it is read.
        // SAFETY: the commands below write every pixel. Where they fail, it isn't shown.
        unsafe { self.made_up.texture().mark_externally_initialized() };

        let mut own = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("make up a picture"),
            });
        let (feature, kept) = (self.feature.clone(), (*depth).clone());
        let motion_kept = (*motion).clone();
        own.on_submitted_work_done(move || drop((feature, kept, motion_kept)));
        let result = {
            let _locked = lock(&self.feature.sdk);
            let parameters = &self.feature.parameters;
            let mut inputs = [
                (c"DLSSG.Backbuffer", raw(&self.drawn, RAW_FORMAT)),
                (c"DLSSG.Depth", raw(depth, vk::Format::D32_SFLOAT)),
                (c"DLSSG.MVecs", raw(motion, vk::Format::R16G16_SFLOAT)),
                (c"DLSSG.OutputInterpolated", raw(&self.made_up, RAW_FORMAT)),
            ];
            for (name, texture) in &mut inputs {
                parameters.point(name, ptr::from_mut(texture).cast());
            }
            for name in [
                c"DLSSG.HUDLess",
                c"DLSSG.UI",
                c"DLSSG.UIAlpha",
                c"DLSSG.BidirectionalDistortionField",
                c"DLSSG.OutputReal",
                c"DLSSG.OutputDisableInterpolation",
            ] {
                parameters.point(name, ptr::null_mut());
            }
            let camera = &moved.camera;
            let lens = camera.projection(moved.aspect);
            let now = (lens * camera.view()).as_dmat4();
            let back = (moved.before.as_dmat4() * now.inverse()).as_mat4();
            let forth = (now * moved.before.as_dmat4().inverse()).as_mat4();
            // NGX multiplies from the other side, and so has them lying on their side. That is the
            // same order in memory.
            let mut matrices = [
                (c"DLSSG.CameraViewToClip", lens),
                (c"DLSSG.ClipToCameraView", lens.inverse()),
                (c"DLSSG.ClipToLensClip", Mat4::IDENTITY),
                (c"DLSSG.ClipToPrevClip", back),
                (c"DLSSG.PrevClipToClip", forth),
            ];
            for (name, matrix) in &mut matrices {
                parameters.point(name, ptr::from_mut(matrix).cast());
            }
            let way = -UVec2::new(motion.texture().width(), motion.texture().height()).as_vec2();
            let [right, up] = camera.film_sides();
            let (place, forward) = (camera.position, camera.film());
            for (name, value) in [
                (c"DLSSG.JitterOffsetX", 0.0),
                (c"DLSSG.JitterOffsetY", 0.0),
                (c"DLSSG.MvecScaleX", way.x),
                (c"DLSSG.MvecScaleY", way.y),
                (c"DLSSG.CameraPinholeOffsetX", 0.0),
                (c"DLSSG.CameraPinholeOffsetY", 0.0),
                (c"DLSSG.CameraPosX", place.x),
                (c"DLSSG.CameraPosY", place.y),
                (c"DLSSG.CameraPosZ", place.z),
                (c"DLSSG.CameraUpX", up.x),
                (c"DLSSG.CameraUpY", up.y),
                (c"DLSSG.CameraUpZ", up.z),
                (c"DLSSG.CameraRightX", right.x),
                (c"DLSSG.CameraRightY", right.y),
                (c"DLSSG.CameraRightZ", right.z),
                (c"DLSSG.CameraFwdX", forward.x),
                (c"DLSSG.CameraFwdY", forward.y),
                (c"DLSSG.CameraFwdZ", forward.z),
                (c"DLSSG.CameraNear", NEAR),
                // There is no farthest place.
                (c"DLSSG.CameraFar", 1e6),
                (c"DLSSG.CameraFOV", camera.slopes(1.0).y.atan() * 2.0),
                (c"DLSSG.CameraAspectRatio", moved.aspect),
                (c"DLSSG.MinRelativeLinearDepthObjectSeparation", 40.0),
            ] {
                parameters.set_float(name, value);
            }
            for (name, value) in [
                (c"DLSSG.MultiFrameCount", count),
                (c"DLSSG.MultiFrameIndex", index),
                (c"DLSSG.ColorBuffersHDR", 0),
                (c"DLSSG.DepthInverted", 1),
                (c"DLSSG.CameraMotionIncluded", 1),
                (c"DLSSG.Reset", u32::from(moved.reset)),
                (c"DLSSG.AutomodeOverrideReset", 0),
                (c"DLSSG.NotRenderingGameFrames", 0),
                (c"DLSSG.OrthoProjection", 0),
                (c"DLSSG.MvecDilated", 0),
                (c"DLSSG.MenuDetectionEnabled", 0),
            ] {
                parameters.set(name, value);
            }
            // SAFETY: what the parameters point to lives until the end of this block, and the
            // textures until the commands are done. They have the formats and sizes that `new` was
            // given, and are in the states that NGX expects. The commands are only used for this.
            unsafe {
                own.as_hal_mut::<Vulkan, _, _>(|encoder| {
                    let commands = encoder.expect("DLSS runs on Vulkan").raw_handle();
                    NVSDK_NGX_VULKAN_EvaluateFeature_C(
                        commands,
                        self.feature.handle,
                        parameters.0,
                        ptr::null(),
                    )
                })
            }
        };
        queue.submit([encoder.finish(), own.finish()]);
        check(result)
            .inspect_err(|error| warn_once(&format!("DLSS Frame Generation failed: {error}")))
            .is_ok()
    }
}

/// What NGX made for one size of picture. It has to stay until the graphics card is done with it.
struct Feature {
    handle: *mut Handle,
    parameters: ManuallyDrop<Parameters>,
    sdk: Arc<Mutex<DlssSdk>>,
}

// SAFETY: NGX is not tied to a thread, but only one may use it at a time. Everything here that talks
// to it locks `sdk` first.
unsafe impl Send for Feature {}
// SAFETY: as above.
unsafe impl Sync for Feature {}

impl Drop for Feature {
    fn drop(&mut self) {
        let _locked = lock(&self.sdk);
        // SAFETY: nothing uses it any more, because every submission that does keeps a reference.
        // The parameters are not used after this, and have to go while it is locked.
        unsafe {
            let _ = NVSDK_NGX_VULKAN_ReleaseFeature(self.handle);
            ManuallyDrop::drop(&mut self.parameters);
        }
    }
}

fn lock(sdk: &Mutex<DlssSdk>) -> MutexGuard<'_, DlssSdk> {
    sdk.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How NGX is told what to do: a list of names with values.
struct Parameters(*mut Map);

impl Parameters {
    /// NGX has to be running, and locked if others could use it.
    fn new() -> Result<Self, Failed> {
        let mut map = ptr::null_mut();
        // SAFETY: NGX only writes a pointer to what it made.
        check(unsafe { NVSDK_NGX_VULKAN_GetCapabilityParameters(&mut map) })?;
        Ok(Self(map))
    }

    fn get(&self, name: &CStr) -> Option<u32> {
        let mut value = 0;
        // SAFETY: the map lives as long as `self`, and NGX copies the name.
        check(unsafe { NVSDK_NGX_Parameter_GetUI(self.0, name.as_ptr(), &mut value) }).ok()?;
        Some(value)
    }

    fn set(&self, name: &CStr, value: u32) {
        // SAFETY: as in `get`.
        unsafe { NVSDK_NGX_Parameter_SetUI(self.0, name.as_ptr(), value) };
    }

    fn set_float(&self, name: &CStr, value: f32) {
        // SAFETY: as in `get`.
        unsafe { NVSDK_NGX_Parameter_SetF(self.0, name.as_ptr(), value) };
    }

    /// Only a reference: what it points to has to live until NGX has read it.
    fn point(&self, name: &CStr, value: *mut c_void) {
        // SAFETY: as in `get`. NGX reads the value later.
        unsafe { NVSDK_NGX_Parameter_SetVoidPointer(self.0, name.as_ptr(), value) };
    }
}

impl Drop for Parameters {
    fn drop(&mut self) {
        // SAFETY: NGX made it, and nothing else has it.
        let _ = unsafe { NVSDK_NGX_VULKAN_DestroyParameters(self.0) };
    }
}

/// How NGX is told about a texture.
fn raw(view: &wgpu::TextureView, format: vk::Format) -> Resource {
    let texture = view.texture();
    // SAFETY: the handles are only passed on, and the caller keeps the texture alive.
    // Each of them holds a lock of the device that can't be taken twice, so one goes first.
    let image = unsafe {
        let image = texture.as_hal::<Vulkan>().expect("DLSS runs on Vulkan");
        image.raw_handle()
    };
    // SAFETY: as above.
    let raw_view = unsafe {
        let view = view.as_hal::<Vulkan>().expect("DLSS runs on Vulkan");
        view.raw_handle()
    };
    Resource {
        view: raw_view,
        image,
        range: vk::ImageSubresourceRange {
            aspect_mask: match texture.format().is_depth_stencil_format() {
                true => vk::ImageAspectFlags::DEPTH,
                false => vk::ImageAspectFlags::COLOR,
            },
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        },
        format,
        width: texture.width(),
        height: texture.height(),
        kind: 0,
        is_writable: texture.usage().contains(Usage::STORAGE_BINDING),
    }
}

/// What NGX answers if something didn't work.
#[derive(Debug)]
struct Failed(u32);

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "NGX error {:#x}", self.0)
    }
}

fn check(result: u32) -> Result<(), Failed> {
    match result {
        1 => Ok(()),
        other => Err(Failed(other)),
    }
}

/// `NVSDK_NGX_Resource_VK` with an image in it.
#[repr(C)]
struct Resource {
    view: vk::ImageView,
    image: vk::Image,
    range: vk::ImageSubresourceRange,
    format: vk::Format,
    width: c_uint,
    height: c_uint,
    kind: c_int,
    is_writable: bool,
}

/// `NVSDK_NGX_Feature_FrameGeneration`.
const FRAME_GENERATION: c_int = 11;

/// `NVSDK_NGX_Handle` and `NVSDK_NGX_Parameter`, which only NGX looks into.
#[repr(C)]
struct Handle([u8; 0]);
#[repr(C)]
struct Map([u8; 0]);

// From nvsdk_ngx_vk.h and nvsdk_ngx_params.h. `dlss_wgpu` links the library that has them.
unsafe extern "C" {
    fn NVSDK_NGX_VULKAN_GetCapabilityParameters(map: *mut *mut Map) -> u32;
    fn NVSDK_NGX_VULKAN_DestroyParameters(map: *mut Map) -> u32;
    fn NVSDK_NGX_VULKAN_CreateFeature(
        commands: vk::CommandBuffer,
        feature: c_int,
        parameters: *mut Map,
        handle: *mut *mut Handle,
    ) -> u32;
    fn NVSDK_NGX_VULKAN_ReleaseFeature(handle: *mut Handle) -> u32;
    fn NVSDK_NGX_VULKAN_EvaluateFeature_C(
        commands: vk::CommandBuffer,
        handle: *const Handle,
        parameters: *const Map,
        progress: *const c_void,
    ) -> u32;
    fn NVSDK_NGX_Parameter_SetUI(map: *mut Map, name: *const c_char, value: c_uint);
    fn NVSDK_NGX_Parameter_SetF(map: *mut Map, name: *const c_char, value: f32);
    fn NVSDK_NGX_Parameter_SetVoidPointer(map: *mut Map, name: *const c_char, value: *mut c_void);
    fn NVSDK_NGX_Parameter_GetUI(map: *mut Map, name: *const c_char, value: *mut c_uint) -> u32;
}
