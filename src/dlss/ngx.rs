//! DLSS itself, through the crate `dlss_wgpu`. It only works with Vulkan.

use std::{
    collections::HashSet,
    sync::{Arc, LazyLock, Mutex, PoisonError},
};

use dlss_wgpu::{
    DlssPerfQualityMode as Quality, DlssSdk, FeatureSupport,
    super_resolution::{
        DlssSuperResolution, DlssSuperResolutionExposure, DlssSuperResolutionRenderParameters,
    },
};
use glam::UVec2;
use uuid::Uuid;

use super::mode;
use crate::upscaler::Input;

/// Tells NVIDIA's library which program this is. Random, and always the same.
const PROJECT: Uuid = Uuid::from_u128(0x8a41884df7e4cefaa1d7770a15a2293);
/// The number of NVIDIA among the makers of graphics cards.
const NVIDIA: u32 = 0x10de;

/// NVIDIA's library, opened for one graphics card.
#[derive(Clone)]
pub struct Dlss {
    sdk: Arc<Mutex<DlssSdk>>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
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
        log::info!("DLSS is there");
        let dlss = Self {
            sdk,
            adapter: adapter.clone(),
            device: device.clone(),
        };
        Some((device, queue, dlss))
    }

    /// Makes pictures of the size `output` out of smaller ones, about as large as `scale` percent.
    pub fn scaler(&self, queue: &wgpu::Queue, output: UVec2, scale: u32) -> Option<Scaler> {
        use dlss_wgpu::DlssFeatureFlags as Flags;
        let quality = [
            Quality::Dlaa,
            Quality::Quality,
            Quality::Balanced,
            Quality::Performance,
            Quality::UltraPerformance,
        ][mode(scale)];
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
