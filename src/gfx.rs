//! Short ways to create the `wgpu` things that every technique needs.

use wgpu::TextureUsages as Usage;

use crate::{materials::Graphs, profiler::Profiler, settings::Settings, virtual_textures};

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

/// A shader that starts with `//#use rays` or `//#use probes` gets that file too. `extra` is the
/// code of the materials' graphs, which whatever follows rays needs.
pub fn full_source(extra: &str, source: &str) -> String {
    let uses = |name: &str| source.contains(&format!("//#use {name}\n"));
    let mut full = String::new();
    // Extensions have to be named before anything else.
    if source.contains("@builtin(clip_distances)") {
        full += "enable clip_distances;\n";
    }
    if uses("rays") {
        full += "enable wgpu_ray_query;\n";
    }
    full += &Settings::shader_constants();
    full += include_str!("shaders/common.wgsl");
    if ![extra, source]
        .iter()
        .any(|code| code.contains("const HAS_TRAITS"))
    {
        // Nobody knows what the materials need.
        full += "const HAS_TRAITS = true;\n";
    }
    full += extra;
    if uses("rays") {
        full += include_str!("shaders/rays.wgsl");
    }
    if uses("clouds") {
        full += include_str!("shaders/clouds.wgsl");
    }
    if uses("probes") {
        full += include_str!("shaders/probes.wgsl");
    }
    full + source
}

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

/// Runs a compute pass once for every 8 x 8 block of `size`.
pub fn compute(
    encoder: &mut wgpu::CommandEncoder,
    profiler: &mut Option<&mut Profiler>,
    name: &'static str,
    pipeline: &wgpu::ComputePipeline,
    bindings: &wgpu::BindGroup,
    size: (u32, u32),
) {
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some(name),
        timestamp_writes: profiler.as_mut().map(|profiler| profiler.compute(name)),
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bindings, &[]);
    pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
}

#[cfg(test)]
mod tests {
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
                "finished_ground.wgsl",
                "graph.wgsl",
                "rays.wgsl",
                "probes.wgsl",
                "probe_asking.wgsl",
                "probe_bounces.wgsl",
                "probe_choice.wgsl",
                "probe_demand.wgsl",
                "probe_trace.wgsl",
                "probe_turns.wgsl",
                "probe_update.wgsl",
                "virtual_shadow.wgsl",
            ]
            .map(|part| path.ends_with(part))
            .contains(&true)
            {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let graphs = Graphs::default().path_code();
            let extra = if path.ends_with("path_trace.wgsl") {
                &(graphs + crate::path_methods::code(crate::path_settings::Method::BruteForce))
            } else if ["run_graph(", "graph_is_solid(", "//#use rays\n"]
                .iter()
                .any(|used| source.contains(used))
            {
                &graphs
            } else {
                ""
            };
            let source = full_source(extra, &source);
            if let Err(error) = wgpu::naga::front::wgsl::parse_str(&source) {
                let name = path.display().to_string();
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
