//! The sun's shadow: cascaded shadow maps.
//!
//! The scene is drawn as the sun sees it, once for each of four distances from the camera. The
//! closest part covers a small area in detail, and the furthest a large area roughly.

use glam::{Mat4, Vec3, camera::rh};
use wgpu::TextureUsages as Usage;

use crate::{
    camera::Camera, gfx, materials::Graphs, mesh::Vertex, profiler::Profiler,
    scene_data::SceneData, visibility::Visibility,
};

/// Must match `CASCADES` in common.wgsl.
pub const CASCADES: usize = 4;
const NAMES: [&str; CASCADES] = ["shadow 1", "shadow 2", "shadow 3", "shadow 4"];
/// The width and height of each part, in texels.
pub const SIZE: u32 = 2048;
/// Nothing further than this from the camera is in shadow.
const DISTANCE: f32 = 120.0;
/// How far towards the sun something can be and still cast a shadow into view.
const REACH: f32 = 200.0;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Where each part ends. A mix of even steps and steps that keep multiplying, from
/// "Parallel-Split Shadow Maps for Large-scale Virtual Environments" (Zhang et al., 2006).
fn split(index: usize) -> f32 {
    let part = index as f32 / CASCADES as f32;
    let even = 1.0 + (DISTANCE - 1.0) * part;
    let growing = DISTANCE.powf(part);
    even + (growing - even) * 0.8
}

/// The view from the sun for each part.
///
/// Each comes with the size of its texels in the world.
pub fn cascades(camera: &Camera, aspect: f32, sun: Vec3) -> [(Mat4, f32); CASCADES] {
    let up = if sun.y.abs() > 0.99 { Vec3::X } else { Vec3::Y };
    let from_sun = rh::view::look_to_mat4(Vec3::ZERO, -sun, up);
    let mut near = 0.0;
    std::array::from_fn(|index| {
        let far = split(index + 1);
        // The smallest ball around what the camera sees between the two distances. A ball stays
        // the same size when the camera turns, so the edges of shadows don't shimmer.
        let slope = camera.corner_slope(aspect);
        let along = ((far + near) * 0.5 * (1.0 + slope * slope)).min(far);
        let radius = (far - along).hypot(far * slope);
        let radius = (radius * 16.0).ceil() / 16.0;
        near = far;
        let center = from_sun.transform_point3(camera.position + camera.forward() * along);
        // Move in whole texels, for the same reason.
        let texel = radius * 2.0 / SIZE as f32;
        let x = (center.x / texel).round() * texel;
        let y = (center.y / texel).round() * texel;
        let projection = rh::proj::directx::orthographic(
            x - radius,
            x + radius,
            y - radius,
            y + radius,
            -center.z - radius - REACH,
            -center.z + radius,
        );
        (projection * from_sun, texel)
    })
}

pub struct Shadows {
    /// All parts, for the lighting to read.
    pub map: wgpu::TextureView,
    parts: [wgpu::TextureView; CASCADES],
    pipeline: wgpu::RenderPipeline,
    bindings: [wgpu::BindGroup; CASCADES],
    /// For meshes with holes.
    cutout_pipeline: wgpu::RenderPipeline,
    cutout_bindings: [wgpu::BindGroup; CASCADES],
    /// Tells how much of a small area is closer to the sun than a point.
    pub sampler: wgpu::Sampler,
}

impl Shadows {
    /// `size` is `SIZE`, or 1 if there will never be shadows.
    pub fn new(
        device: &wgpu::Device,
        frame_buffer: &wgpu::Buffer,
        data: &SceneData,
        visibility: &Visibility,
        graphs: &Graphs,
        size: u32,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadows"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: CASCADES as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let pipeline = create_pipeline(device, false, graphs);
        let cutout_pipeline = create_pipeline(device, true, graphs);
        Self {
            map: texture.create_view(&Default::default()),
            parts: std::array::from_fn(|index| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: index as u32,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            }),
            bindings: bind(device, &pipeline, data, visibility, None),
            pipeline,
            cutout_bindings: bind(
                device,
                &cutout_pipeline,
                data,
                visibility,
                Some(frame_buffer),
            ),
            cutout_pipeline,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("shadows"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                compare: Some(wgpu::CompareFunction::LessEqual),
                ..Default::default()
            }),
        }
    }

    /// Call when the scene has other graphs, before `objects_replaced`.
    pub fn graphs_replaced(&mut self, device: &wgpu::Device, graphs: &Graphs) {
        self.cutout_pipeline = create_pipeline(device, true, graphs);
    }

    /// Call when `data` and `visibility` have new buffers.
    pub fn objects_replaced(
        &mut self,
        device: &wgpu::Device,
        frame_buffer: &wgpu::Buffer,
        data: &SceneData,
        visibility: &Visibility,
    ) {
        self.bindings = bind(device, &self.pipeline, data, visibility, None);
        let frame = Some(frame_buffer);
        self.cutout_bindings = bind(device, &self.cutout_pipeline, data, visibility, frame);
    }

    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        data: &SceneData,
        visibility: &Visibility,
        profiler: &mut Option<&mut Profiler>,
    ) {
        for (index, name) in NAMES.into_iter().enumerate() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(name),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.parts[index],
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: profiler.as_mut().map(|profiler| profiler.render(name)),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bindings[index], &[]);
            visibility.draw(&mut pass, data, index + 1, |batch| !batch.cutout);
            pass.set_pipeline(&self.cutout_pipeline);
            pass.set_bind_group(0, &self.cutout_bindings[index], &[]);
            visibility.draw(&mut pass, data, index + 1, |batch| batch.cutout);
        }
    }
}

/// With `cutout`, for meshes with holes. They need to know the frame, too.
fn bind(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    data: &SceneData,
    visibility: &Visibility,
    cutout: Option<&wgpu::Buffer>,
) -> [wgpu::BindGroup; CASCADES] {
    std::array::from_fn(|index| {
        let mut resources = vec![
            (1, data.objects.as_entire_binding()),
            (2, visibility.visible()),
            (3, visibility.view(index + 1)),
        ];
        if let Some(frame_buffer) = cutout {
            resources.extend([
                (0, frame_buffer.as_entire_binding()),
                (4, data.materials.as_entire_binding()),
                (5, data.uvs.as_entire_binding()),
                (6, gfx::view(&data.colors)),
                (7, wgpu::BindingResource::Sampler(&data.image_sampler)),
                (8, gfx::view(&data.values)),
                (9, data.parameters.as_entire_binding()),
            ]);
        }
        gfx::bind(device, &pipeline.get_bind_group_layout(0), &resources)
    })
}

fn create_pipeline(device: &wgpu::Device, cutout: bool, graphs: &Graphs) -> wgpu::RenderPipeline {
    let source = include_str!("shaders/shadow.wgsl");
    let module = gfx::shader_with(device, "shadow", &graphs.shader_code(), source);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("shadow"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some(if cutout { "vs_cutout" } else { "vs_main" }),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
            })],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            // Without this, sloped surfaces would cast shadows on themselves.
            bias: wgpu::DepthBiasState {
                constant: 0,
                slope_scale: 1.5,
                clamp: 0.0,
            },
        }),
        multisample: Default::default(),
        fragment: cutout.then(|| wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_cutout"),
            compilation_options: Default::default(),
            targets: &[],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_holds_what_the_camera_sees_there() {
        let camera = Camera::new(Vec3::new(5.0, 2.0, -3.0), Vec3::new(9.0, 1.0, 4.0));
        let views = cascades(&camera, 16.0 / 9.0, Vec3::new(0.5, 0.8, 0.3).normalize());
        let mut near = 0.0;
        for (index, (view, _)) in views.into_iter().enumerate() {
            let far = split(index + 1);
            for distance in [near, (near + far) / 2.0, far] {
                let point = camera.position + camera.forward() * distance;
                let place = view.project_point3(point);
                assert!(place.x.abs() <= 1.0 && place.y.abs() <= 1.0);
                assert!((0.0..=1.0).contains(&place.z));
            }
            near = far;
        }
        assert_eq!(split(CASCADES), DISTANCE);
    }
}
