//! Draws the scene with wgpu.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::{
    camera::Camera,
    mesh::{self, Vertex},
};

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
const SKY: [f32; 3] = [0.36, 0.42, 0.50];

/// Must match `Scene` in shader.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SceneUniform {
    view_projection: Mat4,
    camera_position: [f32; 4],
    sun_direction: [f32; 4],
    sky_color: [f32; 4],
}

struct Mesh {
    vertices: wgpu::Buffer,
    vertex_count: u32,
    transform: wgpu::Buffer,
}

impl Mesh {
    fn new(device: &wgpu::Device, label: &str, vertices: &[Vertex]) -> Self {
        Self {
            vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytemuck::cast_slice(vertices),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            vertex_count: vertices.len() as u32,
            transform: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytemuck::bytes_of(&Mat4::IDENTITY),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            }),
        }
    }
}

/// What to draw: the camera and where things are.
pub struct Frame {
    pub camera: Camera,
    pub cube: Mat4,
}

impl Frame {
    /// The demo scene at a moment in time. The same time always gives the same scene.
    pub fn demo(camera: Camera, time: f32) -> Self {
        Self {
            camera,
            cube: Mat4::from_translation(Vec3::new(0.0, 1.2, 0.0))
                * Mat4::from_rotation_y(time * 0.6)
                * Mat4::from_rotation_x(time * 0.25),
        }
    }
}

pub struct Renderer {
    format: wgpu::TextureFormat,
    aspect: f32,
    pipeline: wgpu::RenderPipeline,
    scene_buffer: wgpu::Buffer,
    scene_bind_group: wgpu::BindGroup,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    ground: Mesh,
    cube: Mesh,
}

impl Renderer {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Self {
        let scene_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene"),
            size: size_of::<SceneUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let pipeline = create_pipeline(device, format);
        let scene_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: scene_buffer.as_entire_binding(),
            }],
        });

        Self {
            format,
            aspect: width as f32 / height as f32,
            color_view: create_target(device, width, height, format),
            depth_view: create_target(device, width, height, DEPTH_FORMAT),
            ground: Mesh::new(device, "ground", &mesh::ground()),
            cube: Mesh::new(device, "cube", &mesh::cube()),
            pipeline,
            scene_buffer,
            scene_bind_group,
        }
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.aspect = width as f32 / height as f32;
        self.color_view = create_target(device, width, height, self.format);
        self.depth_view = create_target(device, width, height, DEPTH_FORMAT);
    }

    /// Records the commands that draw one frame to `target`.
    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: &Frame,
        timestamps: Option<wgpu::RenderPassTimestampWrites>,
    ) {
        let scene = SceneUniform {
            view_projection: frame.camera.view_projection(self.aspect),
            camera_position: frame.camera.position.extend(1.0).to_array(),
            sun_direction: Vec3::new(0.5, 0.8, 0.6).normalize().extend(0.0).to_array(),
            sky_color: Vec3::from(SKY).extend(1.0).to_array(),
        };
        queue.write_buffer(&self.scene_buffer, 0, bytemuck::bytes_of(&scene));
        queue.write_buffer(&self.cube.transform, 0, bytemuck::bytes_of(&frame.cube));

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.color_view,
                depth_slice: None,
                resolve_target: Some(target),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: SKY[0].into(),
                        g: SKY[1].into(),
                        b: SKY[2].into(),
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.scene_bind_group, &[]);
        for mesh in [&self.ground, &self.cube] {
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_vertex_buffer(1, mesh.transform.slice(..));
            pass.draw(0..mesh.vertex_count, 0..1);
        }
    }
}

/// Creates a multisampled texture to draw to.
fn create_target(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("render target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: SAMPLES,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default())
}

fn create_pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("scene"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3, 1 => Float32x3, 2 => Float32x3
                    ],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Mat4>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
                    ],
                }),
            ],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: SAMPLES,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}
