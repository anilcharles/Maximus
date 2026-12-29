//! The connection to the graphics card, shared by the window and the benchmark.

use std::fmt::Write;

use wgpu::Features;

/// Optional features the engine or a planned technique can use, and what for.
const OPTIONAL_FEATURES: &[(Features, &str, &str)] = &[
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
        "GPU-driven rendering, virtual texturing",
    ),
    (Features::SUBGROUP, "subgroups", "faster compute passes"),
    (Features::SHADER_F16, "16-bit floats", "faster denoising"),
    (
        Features::TEXTURE_ATOMIC,
        "32-bit texture atomics",
        "software rasterizing",
    ),
    (
        Features::TEXTURE_INT64_ATOMIC,
        "64-bit texture atomics",
        "Nanite-style software rasterizing",
    ),
    (
        Features::SHADER_INT64_ATOMIC_MIN_MAX,
        "64-bit buffer atomics",
        "Nanite-style software rasterizing",
    ),
    (
        Features::EXPERIMENTAL_MESH_SHADER,
        "mesh shaders",
        "virtualized geometry",
    ),
    (
        Features::EXPERIMENTAL_RAY_QUERY,
        "ray queries (may run in software)",
        "optional ray tracing",
    ),
];

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    /// Opens the graphics card. `surface` is the window to draw to, if any.
    pub async fn new(instance: wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Self {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface,
                ..Default::default()
            })
            .await
            .expect("no compatible graphics card found");
        let info = adapter.get_info();
        log::info!("using {} ({:?})", info.name, info.backend);

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_features: adapter.features() & Features::TIMESTAMP_QUERY,
                ..Default::default()
            })
            .await
            .expect("could not open the graphics device");
        Self {
            instance,
            adapter,
            device,
            queue,
        }
    }

    pub fn instance() -> wgpu::Instance {
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env())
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
        for (feature, name, purpose) in OPTIONAL_FEATURES {
            let supported = if features.contains(*feature) {
                "yes"
            } else {
                "no"
            };
            line(format!("| {name} | {supported} | {purpose} |"));
        }
        out
    }
}
