//! Short ways to create the `wgpu` things that every technique needs.

use std::sync::atomic::{AtomicU32, Ordering};

use wgpu::TextureUsages as Usage;

use crate::{profiler::Profiler, settings::Settings};

/// Counts every pipeline that is made. Making one can take long enough to be seen, so none should
/// be made while playing.
static PIPELINES: AtomicU32 = AtomicU32::new(0);

pub fn pipelines_made() -> u32 {
    PIPELINES.load(Ordering::Relaxed)
}

/// Every pipeline for drawing is made here, so that it is counted.
pub fn render_pipeline(
    device: &wgpu::Device,
    description: &wgpu::RenderPipelineDescriptor,
) -> wgpu::RenderPipeline {
    PIPELINES.fetch_add(1, Ordering::Relaxed);
    device.create_render_pipeline(description)
}

/// Compiles a shader. The switches of `Settings` and common.wgsl come before `source`.
pub fn shader(device: &wgpu::Device, label: &str, source: &str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(full_source(source).into()),
    })
}

/// Parts that a shader gets by naming them, such as `//#use trace`.
const SHARED: [(&str, &str); 2] = [
    ("trace", include_str!("shaders/trace.wgsl")),
    ("probes", include_str!("shaders/probes.wgsl")),
];

fn full_source(source: &str) -> String {
    // Extensions have to be named before anything else.
    let (extensions, source) = match source.split_once("//#body\n") {
        Some((extensions, body)) => (extensions, body),
        None => ("", source),
    };
    let common = include_str!("shaders/common.wgsl");
    let shared: String = (SHARED.iter())
        .filter(|(name, _)| source.contains(&format!("//#use {name}\n")))
        .map(|(_, shared)| *shared)
        .collect();
    format!(
        "{extensions}{}{common}{shared}{source}",
        Settings::shader_constants()
    )
}

pub fn compute_pipeline(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    entry_point: &str,
) -> wgpu::ComputePipeline {
    PIPELINES.fetch_add(1, Ordering::Relaxed);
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

/// An empty buffer that shaders read, and that can be written to.
pub fn changing_buffer(device: &wgpu::Device, label: &str, size: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Writes `data` to a buffer. If it doesn't fit, the buffer is replaced by one with room to spare,
/// and the result is true.
pub fn send<T: bytemuck::Pod>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    buffer: &mut wgpu::Buffer,
    label: &str,
    data: &[T],
) -> bool {
    let needed = data.len().max(1).next_power_of_two() * size_of::<T>();
    let grows = needed as u64 > buffer.size();
    if grows {
        *buffer = changing_buffer(device, label, needed);
    }
    queue.write_buffer(buffer, 0, bytemuck::cast_slice(data));
    grows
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
            if path.ends_with("common.wgsl") {
                continue;
            }
            let source = full_source(&std::fs::read_to_string(&path).unwrap());
            if let Err(error) = wgpu::naga::front::wgsl::parse_str(&source) {
                let name = path.display().to_string();
                panic!("{}", error.emit_to_string_with_path(&source, &name));
            }
            count += 1;
        }
        assert!(count > 0);
    }
}
