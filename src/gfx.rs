//! Short ways to create the `wgpu` things that every technique needs.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use wgpu::{BufferUsages, TextureUsages as Usage};

use crate::{materials::Graphs, profiler::Profiler, settings::Settings, virtual_textures};

/// What shaders can ask for with `//#use` and its name.
const PARTS: [(&str, &str); 14] = [
    ("weather", include_str!("shaders/weather.wgsl")),
    ("roofs", include_str!("shaders/roofs.wgsl")),
    ("fluid", include_str!("shaders/fluid.wgsl")),
    ("tracks", include_str!("shaders/tracks.wgsl")),
    ("rays", include_str!("shaders/rays.wgsl")),
    ("copies", include_str!("shaders/copies.wgsl")),
    ("clouds", include_str!("shaders/clouds.wgsl")),
    ("probes", include_str!("shaders/probes.wgsl")),
    ("sun_reaches", include_str!("shaders/sun_reaches.wgsl")),
    ("fog_before", include_str!("shaders/fog_before.wgsl")),
    ("picture_below", include_str!("shaders/picture_below.wgsl")),
    (
        "particle_paths",
        include_str!("shaders/particle_paths.wgsl"),
    ),
    ("particle_look", include_str!("shaders/particle_look.wgsl")),
    ("particle_rays", include_str!("shaders/particle_rays.wgsl")),
];

/// Compiles a shader. The switches of `Settings` and common.wgsl come before `source`.
pub fn shader(device: &wgpu::Device, label: &str, source: &str) -> wgpu::ShaderModule {
    shader_with(device, label, "", source)
}

/// The same, with `extra` code before `source`.
pub fn shader_with(
    device: &wgpu::Device,
    label: &str,
    extra: &str,
    source: &str,
) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(full_source(extra, source).into()),
    })
}

/// A shader that draws materials. With `tiles`, it reads images as virtual_textures.rs keeps them.
pub fn material_shader(
    device: &wgpu::Device,
    label: &str,
    graphs: &Graphs,
    source: &str,
    tiles: bool,
) -> wgpu::ShaderModule {
    if !tiles {
        return shader_with(device, label, &graphs.shader_code(), source);
    }
    let source = virtual_textures::with_tiles(&(graphs.shader_code() + source));
    shader(device, label, &source)
}

/// A shader that starts with `//#use probes`, say, gets that file too. `extra` is the code of the
/// materials' graphs, which whatever follows rays needs.
pub fn full_source(extra: &str, source: &str) -> String {
    let uses = |name: &str| source.contains(&format!("//#use {name}\n"));
    let mut full = String::new();
    // Extensions have to be named before anything else.
    if source.contains("@builtin(clip_distances)") {
        full += "enable clip_distances;\n";
    }
    if uses("rays") || source.contains("ray_query") {
        full += "enable wgpu_ray_query;\n";
    }
    full += &Settings::shader_constants();
    full += include_str!("shaders/common.wgsl");
    if ![extra, source]
        .iter()
        .any(|code| code.contains("const HAS_TRAITS"))
    {
        // Nobody knows what the materials need.
        full += "const HAS_TRAITS = true;\nconst HAS_HAIR = true;\n";
    }
    if uses("rays") {
        // Only bounced light looks at them. Windows' software graphics card gives up on shaders that are too
        // large, and path tracing is close to that.
        full += &format!("const HAS_PATCHES = {};\n", uses("patches"));
    }
    full += extra;
    let has_weather = uses("rays") && extra.contains("const HAS_WEATHER = true");
    for (name, file) in PARTS {
        if uses(name) || name == "weather" && has_weather {
            full += file;
        }
    }
    full += source;
    if has_weather {
        full = full.replace("//#weather ", "");
    }
    if uses("tracks") {
        full = full.replace("//#tracks ", "");
    }
    full
}

/// It can only be bound to what `entry` really uses, because that is where its layout comes from.
pub fn compute_pipeline(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    entry_point: &str,
) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: None,
        module,
        entry_point: Some(entry_point),
        compilation_options: Default::default(),
        cache: None,
    })
}

/// Draws with `vs_main` and `fs_main` of a shader, which finds its corners without any buffers.
pub fn render_pipeline(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    primitive: wgpu::PrimitiveState,
    depth_stencil: Option<wgpu::DepthStencilState>,
    targets: &[Option<wgpu::ColorTargetState>],
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive,
        depth_stencil,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Shows only what is closer than all before it. Depth is reversed, so closer is greater.
pub fn closest_wins(format: wgpu::TextureFormat) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format,
        depth_write_enabled: Some(true),
        depth_compare: Some(wgpu::CompareFunction::Greater),
        stencil: Default::default(),
        bias: Default::default(),
    }
}

const KEEP: wgpu::Operations<wgpu::Color> = wgpu::Operations {
    load: wgpu::LoadOp::Load,
    store: wgpu::StoreOp::Store,
};

/// To draw on what is in a texture already.
pub fn draw_on(view: &wgpu::TextureView) -> Option<wgpu::RenderPassColorAttachment<'_>> {
    Some(wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: KEEP,
    })
}

/// The same for depths.
pub fn draw_on_depth(
    view: &wgpu::TextureView,
) -> Option<wgpu::RenderPassDepthStencilAttachment<'_>> {
    Some(wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations {
            load: wgpu::LoadOp::Load,
            store: wgpu::StoreOp::Store,
        }),
        stencil_ops: None,
    })
}

/// Draws over the whole picture.
pub fn picture_pipeline(
    device: &wgpu::Device,
    name: &str,
    source: &str,
    entry: &str,
    layout: &wgpu::BindGroupLayout,
    target: wgpu::ColorTargetState,
) -> wgpu::RenderPipeline {
    let module = &shader(device, name, source);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(name),
        layout: Some(&pipeline_layout(device, layout)),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(target)],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// How `resources` of these kinds are bound as group 0, for pipelines that share what they read.
pub fn fragment_layout(
    device: &wgpu::Device,
    kinds: &[(u32, wgpu::BindingType)],
) -> wgpu::BindGroupLayout {
    let entries: Vec<_> = (kinds.iter())
        .map(|(binding, ty)| wgpu::BindGroupLayoutEntry {
            binding: *binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: *ty,
            count: None,
        })
        .collect();
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &entries,
    })
}

pub fn buffer_kind(ty: wgpu::BufferBindingType) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty,
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

pub fn texture_kind(sample_type: wgpu::TextureSampleType) -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type,
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    }
}

pub fn pipeline_layout(
    device: &wgpu::Device,
    group: &wgpu::BindGroupLayout,
) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(group)],
        immediate_size: 0,
    })
}

/// Binds `resources` as group 0.
pub fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    resources: &[(u32, wgpu::BindingResource)],
) -> wgpu::BindGroup {
    let entries: Vec<_> = resources
        .iter()
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding: *binding,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &entries,
    })
}

pub fn view(texture: &wgpu::TextureView) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::TextureView(texture)
}

/// A texture that shaders can read, and that is also used as `usage`.
pub fn texture(
    device: &wgpu::Device,
    label: &str,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
    usage: Usage,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: usage | Usage::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default())
}

/// A texture for a copy of another one. What is drawn on can't be read, so shaders read the copy.
pub fn copy_of(
    device: &wgpu::Device,
    label: &str,
    original: &wgpu::TextureView,
) -> wgpu::TextureView {
    let original = original.texture();
    let size = (original.width(), original.height());
    texture(device, label, size, original.format(), Usage::COPY_DST)
}

/// Copies a whole texture to one of the same size.
pub fn copy(encoder: &mut wgpu::CommandEncoder, from: &wgpu::TextureView, to: &wgpu::TextureView) {
    let (from, to) = (from.texture(), to.texture());
    encoder.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), from.size());
}

/// A texture with smaller versions of itself.
pub struct Levels {
    pub all: wgpu::TextureView,
    /// Each version by itself, and its size.
    pub each: Vec<(wgpu::TextureView, (u32, u32))>,
}

/// `count` versions of a texture, each half as large as the one before, for shaders to write.
pub fn levels(
    device: &wgpu::Device,
    label: &str,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
    count: u32,
) -> Levels {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: Usage::STORAGE_BINDING | Usage::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let one = |level: u32| {
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: level,
            mip_level_count: Some(1),
            ..Default::default()
        });
        (view, ((width >> level).max(1), (height >> level).max(1)))
    };
    Levels {
        all: texture.create_view(&Default::default()),
        each: (0..count).map(one).collect(),
    }
}

/// Blends between pixels, and between the smaller versions of a texture.
pub fn smooth_sampler(device: &wgpu::Device, label: &str) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some(label),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    })
}

/// Tells how much of a small area of a shadow map is further from the light than a point.
pub fn shadow_sampler(device: &wgpu::Device, label: &str) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some(label),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    })
}

/// A buffer full of zeros. Without any bytes it couldn't be bound, so it has at least 4.
pub fn empty_buffer(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(4),
        usage,
        mapped_at_creation: false,
    })
}

/// The states of a `Readback`, in order.
const FREE: usize = 0;
const COPIED: usize = 1;
const MAPPING: usize = 2;
const MAPPED: usize = 3;

/// Brings numbers back from the graphics card a few frames later, so that nothing waits for them.
pub struct Readback {
    buffer: wgpu::Buffer,
    state: Arc<AtomicUsize>,
}

impl Readback {
    pub fn new(device: &wgpu::Device, label: &str, size: u64) -> Self {
        let usage = BufferUsages::MAP_READ | BufferUsages::COPY_DST;
        Self {
            buffer: empty_buffer(device, label, size, usage),
            state: Arc::new(AtomicUsize::new(FREE)),
        }
    }

    /// False while numbers are on their way.
    pub fn is_free(&self) -> bool {
        self.state.load(Ordering::Acquire) == FREE
    }

    /// Copies the start of `source`, which has to be as large. Only if it `is_free`.
    pub fn copy(&self, encoder: &mut wgpu::CommandEncoder, source: &wgpu::Buffer) {
        encoder.copy_buffer_to_buffer(source, 0, &self.buffer, 0, self.buffer.size());
        self.state.store(COPIED, Ordering::Release);
    }

    /// Call after submitting what `copy` recorded. Does nothing at any other time.
    pub fn submitted(&self) {
        if self.state.load(Ordering::Acquire) != COPIED {
            return;
        }
        self.state.store(MAPPING, Ordering::Release);
        let state = self.state.clone();
        (self.buffer).map_async(wgpu::MapMode::Read, .., move |result| {
            let next = if result.is_ok() { MAPPED } else { FREE };
            state.store(next, Ordering::Release);
        });
    }

    /// The numbers, once, when they have arrived. It is free again then.
    pub fn take(&self) -> Option<Vec<u32>> {
        if self.state.load(Ordering::Acquire) != MAPPED {
            return None;
        }
        let bytes = self.buffer.get_mapped_range(..).ok();
        let numbers = bytes.map(|bytes| bytemuck::pod_collect_to_vec(&bytes));
        self.buffer.unmap();
        self.state.store(FREE, Ordering::Release);
        numbers
    }
}

/// Waits for what is in a buffer now.
#[cfg(test)]
pub fn read_numbers(gpu: &crate::gpu::Gpu, buffer: &wgpu::Buffer) -> Vec<u32> {
    let usage = BufferUsages::MAP_READ | BufferUsages::COPY_DST;
    let readback = empty_buffer(&gpu.device, "test readback", buffer.size(), usage);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(buffer, 0, &readback, 0, buffer.size());
    gpu.queue.submit([encoder.finish()]);
    bytemuck::pod_collect_to_vec(&gpu.read_buffer(&readback).unwrap())
}

/// A buffer holding `data`. An empty one still gets room for one element, because an
/// empty buffer can't be bound.
pub fn buffer<T: bytemuck::Pod>(
    device: &wgpu::Device,
    label: &str,
    data: &[T],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    use wgpu::util::DeviceExt;
    let empty = [T::zeroed()];
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytemuck::cast_slice(if data.is_empty() { &empty } else { data }),
        usage,
    })
}

/// Starts a compute pass that the profiler times.
pub fn compute_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    profiler: &mut Option<&mut Profiler>,
    name: &'static str,
) -> wgpu::ComputePass<'a> {
    encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some(name),
        timestamp_writes: profiler.as_mut().map(|profiler| profiler.compute(name)),
    })
}

/// Runs a compute pass once for every 8 x 8 block of `size`.
pub fn compute(
    encoder: &mut wgpu::CommandEncoder,
    profiler: &mut Option<&mut Profiler>,
    name: &'static str,
    pipeline: &wgpu::ComputePipeline,
    bindings: &wgpu::BindGroup,
    size: (u32, u32),
) {
    let mut pass = compute_pass(encoder, profiler, name);
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bindings, &[]);
    pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
}

#[cfg(test)]
mod tests {
    use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};

    use super::*;

    /// Also shows what is wrong and where, which `wgpu` leaves out.
    #[test]
    fn every_shader_can_be_read() {
        let mut count = 0;
        for entry in std::fs::read_dir("src/shaders").unwrap() {
            let path = entry.unwrap().path();
            // path_methods.rs has a test for those in there.
            if path.is_dir() {
                continue;
            }
            // These are only read as a part of the others.
            if [
                "common.wgsl",
                "copies.wgsl",
                "fog_before.wgsl",
                "graph.wgsl",
                "particle_look.wgsl",
                "particle_paths.wgsl",
                "particle_rays.wgsl",
                "path_particles.wgsl",
                "no_particles.wgsl",
                "picture_below.wgsl",
                "rays.wgsl",
                "probes.wgsl",
                "probe_asking.wgsl",
                "probe_bounces.wgsl",
                "probe_choice.wgsl",
                "probe_demand.wgsl",
                "probe_trace.wgsl",
                "probe_turns.wgsl",
                "probe_update.wgsl",
                "sun_reaches.wgsl",
                "virtual_shadow.wgsl",
            ]
            .map(|part| path.ends_with(part))
            .contains(&true)
            {
                continue;
            }
            let source = if path.ends_with("apart.wgsl") {
                // It takes parts of gbuffer.wgsl.
                crate::apart::source(&Graphs::default())
            } else {
                std::fs::read_to_string(&path).unwrap()
            };
            let graphs = Graphs::default().path_code();
            let extra = if path.ends_with("path_trace.wgsl") {
                &(graphs
                    + crate::path_methods::code(crate::path_settings::Method::BruteForce)
                    + crate::particles::Traced::code(true))
            } else if ["run_graph(", "graph_is_solid(", "//#use rays\n"]
                .iter()
                .any(|used| source.contains(used))
            {
                &graphs
            } else {
                ""
            };
            let source = full_source(extra, &source);
            let name = path.display().to_string();
            let module = match wgpu::naga::front::wgsl::parse_str(&source) {
                Ok(module) => module,
                Err(error) => panic!("{}", error.emit_to_string_with_path(&source, &name)),
            };
            let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
            if let Err(error) = validator.validate(&module) {
                panic!("{}", error.emit_to_string_with_path(&source, &name));
            }
            if source.contains("//#virtual ") && !source.contains("//#use rays\n") {
                let source = virtual_textures::with_tiles(&source);
                if let Err(error) = wgpu::naga::front::wgsl::parse_str(&source) {
                    panic!("{}", error.emit_to_string_with_path(&source, "with tiles"));
                }
            }
            count += 1;
        }
        assert!(count > 0);
    }
}
