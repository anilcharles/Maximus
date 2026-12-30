//! Short ways to create the `wgpu` things that every technique needs.

use wgpu::TextureUsages as Usage;

use crate::{profiler::Profiler, settings::Settings};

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

pub fn full_source(extra: &str, source: &str) -> String {
    // Extensions have to be named before anything else.
    let (extensions, source) = match source.split_once("//#body\n") {
        Some((extensions, body)) => (extensions, body),
        None => ("", source),
    };
    let common = include_str!("shaders/common.wgsl");
    format!(
        "{extensions}{}{common}{extra}{source}",
        Settings::shader_constants()
    )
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
    use crate::materials::Graphs;

    /// Also shows what is wrong and where, which `wgpu` leaves out.
    #[test]
    fn every_shader_can_be_read() {
        let mut count = 0;
        for entry in std::fs::read_dir("src/shaders").unwrap() {
            let path = entry.unwrap().path();
            if path.ends_with("common.wgsl") || path.ends_with("graph.wgsl") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let graphs = Graphs::default().shader_code();
            let extra = if source.contains("run_graph(") || source.contains("graph_is_solid(") {
                &graphs
            } else {
                ""
            };
            let source = full_source(extra, &source);
            if let Err(error) = wgpu::naga::front::wgsl::parse_str(&source) {
                let name = path.display().to_string();
                panic!("{}", error.emit_to_string_with_path(&source, &name));
            }
            count += 1;
        }
        assert!(count > 0);
    }
}
