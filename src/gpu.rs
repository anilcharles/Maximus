//! The connection to the graphics card, shared by the window and the measurements.

use std::{error::Error, fmt::Write};

use wgpu::Features;

use crate::{dlss::Dlss, processor, virtualized_geometry::small};

/// Features the engine or a planned technique uses, and what for. Only the indirect draws are
/// needed to run.
const FEATURES: &[(Features, &str, &str)] = &[
    (Features::TIMESTAMP_QUERY, "GPU pass timers", "measuring"),
    (
        Features::TIMESTAMP_QUERY_INSIDE_PASSES,
        "GPU timers inside a pass",
        "measuring single draws",
    ),
    (
        Features::INDIRECT_FIRST_INSTANCE,
        "indirect draws with first instance",
        "GPU-driven rendering",
    ),
    (
        Features::MULTI_DRAW_INDIRECT_COUNT,
        "multi-draw with a GPU count",
        "GPU-driven rendering",
    ),
    (
        Features::TEXTURE_BINDING_ARRAY,
        "texture arrays (bindless)",
        "GPU-driven rendering",
    ),
    (
        Features::TEXTURE_COMPRESSION_BC,
        "block compression (BC7)",
        "textures in a quarter of the memory",
    ),
    (
        Features::CLIP_DISTANCES,
        "clip distances",
        "virtual shadow maps",
    ),
    (Features::SUBGROUP, "subgroups", "faster compute passes"),
    (Features::SHADER_F16, "16-bit floats", "faster denoising"),
    (
        Features::TEXTURE_ATOMIC,
        "32-bit texture atomics",
        "not used yet",
    ),
    (
        Features::TEXTURE_INT64_ATOMIC,
        "64-bit texture atomics",
        "not used yet",
    ),
    (
        Features::SHADER_INT64_ATOMIC_MIN_MAX,
        "64-bit buffer atomics",
        "tiny triangles of virtualized geometry",
    ),
    (
        Features::EXPERIMENTAL_MESH_SHADER,
        "mesh shaders",
        "not used yet",
    ),
    (
        Features::EXPERIMENTAL_RAY_QUERY,
        "ray queries (may run in software)",
        "bounced light, shadows for every lamp, path tracing",
    ),
];

#[derive(Clone)]
pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// Only in programs built with it, and on graphics cards that can do it.
    pub dlss: Option<Dlss>,
}

impl Gpu {
    /// Opens the graphics card. `surface` is the window to draw to, if any.
    ///
    /// `trace_rays` also turns on ray queries, if there are any. Only bounced light, shadows
    /// for every lamp, ray reflections and path tracing need them, and wgpu calls them experimental, so measurements
    /// of everything else leave them off.
    pub async fn new(
        instance: wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
        trace_rays: bool,
    ) -> Self {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface,
                ..Default::default()
            })
            .await
            .expect("no compatible graphics card found");
        Self::open(instance, adapter, trace_rays).await
    }

    /// The same for the adapter that was chosen.
    async fn open(instance: wgpu::Instance, adapter: wgpu::Adapter, trace_rays: bool) -> Self {
        let info = adapter.get_info();
        log::info!("using {} ({:?})", info.name, info.backend);

        // The graphics card decides what is drawn, and this is how it says which objects.
        let needed = Features::INDIRECT_FIRST_INSTANCE;
        assert!(
            adapter.features().contains(needed),
            "{} can't run Maximus: it has no indirect draws with a first instance",
            info.name
        );
        // Screenshots can be much larger than a window.
        let limits = wgpu::Limits {
            max_texture_dimension_2d: adapter.limits().max_texture_dimension_2d.min(16384),
            // Every image of a scene is a layer.
            max_texture_array_layers: adapter.limits().max_texture_array_layers.min(2048),
            // The G-buffer has more parts if materials glow, or have varnish, cloth and the like.
            max_color_attachment_bytes_per_sample: (adapter.limits())
                .max_color_attachment_bytes_per_sample
                .clamp(32, 64),
            // The clusters of a large scene take more than usual.
            max_buffer_size: adapter.limits().max_buffer_size,
            max_storage_buffer_binding_size: adapter.limits().max_storage_buffer_binding_size,
            max_storage_buffers_per_shader_stage: match small::fits(&adapter) {
                // One more for soft ground, where there is room.
                true => {
                    (adapter.limits().max_storage_buffers_per_shader_stage).min(small::BUFFERS + 1)
                }
                false => wgpu::Limits::default().max_storage_buffers_per_shader_stage,
            },
            ..wgpu::Limits::default()
        };
        // All or nothing: a part of it is of no use.
        let tiny = match small::fits(&adapter) {
            true => small::NEEDED,
            false => Features::empty(),
        };
        let plain = wgpu::DeviceDescriptor {
            required_features: adapter.features()
                & (Features::TIMESTAMP_QUERY
                    | Features::TEXTURE_COMPRESSION_BC
                    | Features::CLIP_DISTANCES
                    | tiny
                    | needed),
            required_limits: limits.clone(),
            ..Default::default()
        };
        let mut opened = None;
        if trace_rays
            && adapter
                .features()
                .contains(Features::EXPERIMENTAL_RAY_QUERY)
        {
            let tracing = wgpu::DeviceDescriptor {
                required_features: plain.required_features | Features::EXPERIMENTAL_RAY_QUERY,
                required_limits: wgpu::Limits {
                    // Following rays for bounced light, to lamps and with the methods of path tracing
                    // that remember light reads this many.
                    max_storage_buffers_per_shader_stage: 12,
                    ..limits
                        .clone()
                        .using_acceleration_structure_values(adapter.limits())
                },
                // SAFETY: wgpu warns that ray queries may still have bugs that safe code can hit.
                // Without "gi", "manylights", "rayreflections" and path tracing, nothing uses them.
                experimental_features: unsafe { wgpu::ExperimentalFeatures::enabled() },
                ..Default::default()
            };
            let result = Self::request_device(&adapter, &tracing).await;
            opened = result
                .inspect_err(|error| log::warn!("continuing without ray queries: {error}"))
                .ok();
        }
        let (device, queue, dlss) = match opened {
            Some(opened) => opened,
            None => Self::request_device(&adapter, &plain)
                .await
                .expect("could not open the graphics device"),
        };
        Self {
            instance,
            adapter,
            device,
            queue,
            dlss,
        }
    }

    async fn request_device(
        adapter: &wgpu::Adapter,
        wanted: &wgpu::DeviceDescriptor<'_>,
    ) -> Result<(wgpu::Device, wgpu::Queue, Option<Dlss>), Box<dyn Error>> {
        if let Some((device, queue, dlss)) = Dlss::open(adapter, wanted) {
            return Ok((device, queue, Some(dlss)));
        }
        let (device, queue) = processor::request_device(adapter, wanted).await?;
        Ok((device, queue, None))
    }

    /// Opens the processor as if it were a graphics card, so that it runs the same shaders. This takes
    /// a moment, so it is not for the thread that draws the window.
    pub fn of_processor() -> Result<Self, Box<dyn Error>> {
        let (instance, adapter) = processor::adapter()?;
        if !adapter
            .features()
            .contains(Features::EXPERIMENTAL_RAY_QUERY)
        {
            let name = adapter.get_info().name;
            return Err(format!("{name} can't trace rays").into());
        }
        Ok(pollster::block_on(Self::open(instance, adapter, true)))
    }

    pub fn instance() -> wgpu::Instance {
        #[allow(unused_mut, reason = "Linux changes nothing")]
        let mut wanted = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        // Vulkan is only there for the processor. Some Macs have it for the graphics card too, which
        // would be slower.
        #[cfg(target_os = "macos")]
        wanted.backends.remove(wgpu::Backends::VULKAN);
        // For graphics cards without Vulkan. The compiler that comes with Windows knows no ray queries.
        #[cfg(windows)]
        if let Some(compiler) = processor::shader_compiler()
            && std::env::var_os("WGPU_DX12_COMPILER").is_none()
        {
            // It can't be used with old graphics cards, and not if Windows blocks the file.
            let cards = |options: &wgpu::BackendOptions| {
                let found = wgpu::Instance::new(wgpu::InstanceDescriptor {
                    backends: wgpu::Backends::DX12,
                    backend_options: options.clone(),
                    ..wgpu::InstanceDescriptor::new_without_display_handle_from_env()
                });
                let found = pollster::block_on(found.enumerate_adapters(wgpu::Backends::DX12));
                let is_real =
                    |card: &&wgpu::Adapter| card.get_info().device_type != wgpu::DeviceType::Cpu;
                (found.iter().filter(is_real).count(), found.len())
            };
            let mut newer = wanted.backend_options.clone();
            newer.dx12.shader_compiler = compiler;
            if cards(&newer) >= cards(&wanted.backend_options) {
                wanted.backend_options = newer;
            }
        }
        Dlss::instance(&wanted).unwrap_or_else(|| wgpu::Instance::new(wanted))
    }

    /// Waits for the graphics card, and copies a buffer that can be mapped.
    pub fn read_buffer(&self, buffer: &wgpu::Buffer) -> Result<Vec<u8>, Box<dyn Error>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = sender.send(result);
        });
        self.device.poll(wgpu::PollType::wait_indefinitely())?;
        receiver.recv()??;
        let data = buffer.get_mapped_range(..)?.to_vec();
        buffer.unmap();
        Ok(data)
    }

    /// True if the processor is standing in for a graphics card.
    pub fn is_software(&self) -> bool {
        self.adapter.get_info().device_type == wgpu::DeviceType::Cpu
    }

    /// Bytes of graphics memory this program has allocated, if it can be known.
    #[cfg(target_os = "macos")]
    pub fn allocated_memory(&self) -> Option<u64> {
        use objc2_metal::MTLDevice;
        // SAFETY: the device is only read from, and not kept.
        let device = unsafe { self.device.as_hal::<wgpu::hal::api::Metal>() }?;
        Some(device.raw_device().currentAllocatedSize() as u64)
    }

    /// Bytes of graphics memory this program has allocated, if it can be known.
    #[cfg(not(target_os = "macos"))]
    pub fn allocated_memory(&self) -> Option<u64> {
        let report = self.device.generate_allocator_report()?;
        Some(report.total_reserved_bytes)
    }

    /// The most bytes that shaders can read from one buffer.
    pub fn largest_buffer(&self) -> u64 {
        let limits = self.device.limits();
        limits
            .max_buffer_size
            .min(limits.max_storage_buffer_binding_size)
    }

    /// Describes the graphics card and what it supports, as Markdown.
    pub fn report(&self) -> String {
        let info = self.adapter.get_info();
        let features = self.adapter.features();
        let limits = self.adapter.limits();
        let mut out = String::new();
        let mut line = |text: String| writeln!(out, "{text}").expect("writing to a string");
        line(format!("- Graphics card: {}", info.name));
        line(format!("- Kind: {:?}", info.device_type));
        line(format!("- Graphics API: {:?}", info.backend));
        line(format!("- Driver: {} {}", info.driver, info.driver_info));
        line(format!(
            "- Largest 2D / 3D texture: {} / {}",
            limits.max_texture_dimension_2d, limits.max_texture_dimension_3d
        ));
        line(format!(
            "- Largest storage buffer: {} MiB",
            limits.max_storage_buffer_binding_size / (1024 * 1024)
        ));
        line(String::new());
        line("| Feature | Supported | Used for |".into());
        line("|---|---|---|".into());
        for (feature, name, purpose) in FEATURES {
            let supported = if features.contains(*feature) {
                "yes"
            } else {
                "no"
            };
            line(format!("| {name} | {supported} | {purpose} |"));
        }
        line(String::new());
        let how = if small::fits(&self.adapter) {
            "a compute shader where they are tiny, and by the card's own triangle drawing elsewhere"
        } else {
            "the card's own triangle drawing. Drawing tiny ones faster needs 64-bit buffer atomics and 9 buffers per shader"
        };
        line(format!("Virtualized geometry draws triangles with {how}."));
        out
    }
}
