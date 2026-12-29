//! Draws a scene with `wgpu`.
//!
//! A frame has three steps: draw what each pixel shows (the G-buffer), light it, and turn the
//! light into colors for the screen.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, UVec2, Vec3, Vec4};
use wgpu::{TextureFormat as Format, TextureUsages as Usage};

use crate::{
    camera::Camera,
    gfx::{self, view},
    gpu::Gpu,
    mesh::Vertex,
    profiler::Profiler,
    scene::{Scene, Sky},
    scene_data::SceneData,
    settings::Settings,
};

const DEPTH_FORMAT: Format = Format::Depth32Float;
pub const HDR_FORMAT: Format = Format::Rgba16Float;
/// Color, normal and motion. Must match `FragmentOutput` in gbuffer.wgsl.
const GBUFFER_FORMATS: [Format; 3] = [
    Format::Rgba8UnormSrgb,
    Format::Rgba16Float,
    Format::Rg16Float,
];
/// Half the angle that the sun covers in the sky, in radians.
const SUN_RADIUS: f32 = 0.004_65;

/// Must match `Frame` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct FrameUniform {
    view_projection: Mat4,
    inverse_view_projection: Mat4,
    previous_view_projection: Mat4,
    camera_position: Vec4,
    sun_direction: Vec4,
    sun_color: Vec4,
    zenith: Vec4,
    horizon: Vec4,
    sky_irradiance: [Vec4; 3],
    size: Vec4,
    light_count: u32,
    settings: u32,
    number: u32,
    pub sample: u32,
}

/// What to draw.
#[derive(Clone, Copy)]
pub struct Frame {
    pub camera: Camera,
    pub time: f32,
    pub settings: Settings,
}

/// What the previous frame looked like, to know how far everything moved.
#[derive(Clone, Copy)]
struct Previous {
    view_projection: Mat4,
    time: f32,
}

/// The textures as large as the picture, and what depends on them.
struct Targets {
    size: UVec2,
    gbuffer: [wgpu::TextureView; 3],
    depth: wgpu::TextureView,
    hdr: wgpu::TextureView,
    lighting: wgpu::BindGroup,
    tonemap: wgpu::BindGroup,
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub scene: Scene,
    pub data: SceneData,
    /// The last sky and its light, which takes a while to add up.
    sky_irradiance: Option<([Vec3; 2], [Vec3; 3])>,
    frame_buffer: wgpu::Buffer,
    /// For meshes seen from the front only, and for those seen from both sides.
    gbuffer_pipelines: [wgpu::RenderPipeline; 2],
    gbuffer_bindings: [wgpu::BindGroup; 2],
    lighting_pipeline: wgpu::ComputePipeline,
    tonemap_pipeline: wgpu::RenderPipeline,
    reflection_table: wgpu::TextureView,
    linear_sampler: wgpu::Sampler,
    targets: Targets,
    previous: Option<Previous>,
    number: u32,
}

impl Renderer {
    /// `format` is what the finished picture is drawn to.
    pub fn new(gpu: &Gpu, scene: Scene, format: Format, size: UVec2) -> Self {
        let device = &gpu.device;
        let data = SceneData::new(device, &scene);
        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame"),
            size: size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let gbuffer = gfx::shader(device, "gbuffer", include_str!("shaders/gbuffer.wgsl"));
        let gbuffer_pipelines = [Some(wgpu::Face::Back), None]
            .map(|cull_mode| create_gbuffer_pipeline(device, &gbuffer, cull_mode));
        let gbuffer_bindings = gbuffer_pipelines
            .each_ref()
            .map(|pipeline| bind_gbuffer(device, pipeline, &frame_buffer, &data));
        let lighting = gfx::shader(device, "lighting", include_str!("shaders/lighting.wgsl"));
        let lighting_pipeline = gfx::compute_pipeline(device, "lighting", &lighting, "main");
        let tonemap_pipeline = create_tonemap_pipeline(device, format);
        let reflection_table = create_reflection_table(gpu, &frame_buffer);
        let targets = Targets::new(
            device,
            size,
            &data,
            &frame_buffer,
            &lighting_pipeline,
            &tonemap_pipeline,
            &reflection_table,
            &linear_sampler,
        );
        Self {
            device: device.clone(),
            queue: gpu.queue.clone(),
            scene,
            data,
            sky_irradiance: None,
            frame_buffer,
            gbuffer_pipelines,
            gbuffer_bindings,
            lighting_pipeline,
            tonemap_pipeline,
            reflection_table,
            linear_sampler,
            targets,
            previous: None,
            number: 0,
        }
    }

    pub fn resize(&mut self, size: UVec2) {
        self.targets = Targets::new(
            &self.device,
            size,
            &self.data,
            &self.frame_buffer,
            &self.lighting_pipeline,
            &self.tonemap_pipeline,
            &self.reflection_table,
            &self.linear_sampler,
        );
        self.previous = None;
    }

    pub fn size(&self) -> UVec2 {
        self.targets.size
    }

    /// Where the lit picture is, before it is made ready for the screen.
    pub fn hdr(&self) -> &wgpu::TextureView {
        &self.targets.hdr
    }

    pub fn frame_buffer(&self) -> &wgpu::Buffer {
        &self.frame_buffer
    }

    /// Moves the scene to where it is in `frame`, and describes the frame to the shaders.
    pub fn prepare(&mut self, frame: &Frame) -> FrameUniform {
        let size = self.targets.size.as_vec2();
        let view_projection = frame.camera.view_projection(size.x / size.y);
        let previous = self.previous.unwrap_or(Previous {
            view_projection,
            time: frame.time,
        });
        self.data
            .update(&self.queue, &self.scene, frame.time, previous.time);
        let sky = (self.scene.sky)(frame.time);
        let uniform = FrameUniform {
            view_projection,
            inverse_view_projection: view_projection.inverse(),
            previous_view_projection: previous.view_projection,
            camera_position: frame.camera.position.extend(1.0),
            sun_direction: sky.sun_direction.extend(SUN_RADIUS),
            sun_color: sky.sun_color.extend(0.0),
            zenith: sky.zenith.extend(sky.exposure),
            horizon: sky.horizon.extend(sky.fog),
            sky_irradiance: self.sky_irradiance(&sky).map(|light| light.extend(0.0)),
            size: Vec4::new(size.x, size.y, 1.0 / size.x, 1.0 / size.y),
            light_count: self.scene.lights.len() as u32,
            settings: frame.settings.bits(),
            number: self.number,
            sample: 0,
        };
        self.write_frame(&uniform);
        self.previous = Some(Previous {
            view_projection,
            time: frame.time,
        });
        self.number = self.number.wrapping_add(1);
        uniform
    }

    pub fn write_frame(&self, uniform: &FrameUniform) {
        self.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(uniform));
    }

    fn sky_irradiance(&mut self, sky: &Sky) -> [Vec3; 3] {
        let colors = [sky.zenith, sky.horizon];
        match self.sky_irradiance {
            Some((known, irradiance)) if known == colors => irradiance,
            _ => {
                let irradiance = sky.irradiance();
                self.sky_irradiance = Some((colors, irradiance));
                irradiance
            }
        }
    }

    /// Records the commands that draw one frame to `output`.
    pub fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        frame: &Frame,
        mut profiler: Option<&mut Profiler>,
    ) {
        self.prepare(frame);
        if let Some(profiler) = &mut profiler {
            profiler.start_frame();
        }
        self.draw_gbuffer(encoder, &mut profiler);
        gfx::compute(
            encoder,
            &mut profiler,
            "lighting",
            &self.lighting_pipeline,
            &self.targets.lighting,
            self.targets.size.into(),
        );
        self.tonemap(encoder, output, &mut profiler);
        if let Some(profiler) = profiler {
            profiler.end_frame(encoder);
        }
    }

    fn draw_gbuffer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let color_attachments = self.targets.gbuffer.each_ref().map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("gbuffer"),
            color_attachments: &color_attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.targets.depth,
                depth_ops: Some(wgpu::Operations {
                    // Depth is reversed: 1 is close and 0 is infinitely far away.
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.render("gbuffer")),
            ..Default::default()
        });
        pass.set_vertex_buffer(0, self.data.vertices.slice(..));
        pass.set_index_buffer(self.data.indices.slice(..), wgpu::IndexFormat::Uint32);
        for two_sided in [false, true] {
            pass.set_pipeline(&self.gbuffer_pipelines[usize::from(two_sided)]);
            pass.set_bind_group(0, &self.gbuffer_bindings[usize::from(two_sided)], &[]);
            for batch in &self.data.batches {
                if batch.two_sided == two_sided {
                    let mesh = &self.data.meshes[batch.mesh];
                    pass.draw_indexed(
                        mesh.indices.clone(),
                        mesh.vertices.start as i32,
                        batch.objects.clone(),
                    );
                }
            }
        }
    }

    /// Makes the lit picture ready for the screen.
    pub fn tonemap(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tonemap"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.render("tonemap")),
            ..Default::default()
        });
        pass.set_pipeline(&self.tonemap_pipeline);
        pass.set_bind_group(0, &self.targets.tonemap, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl Targets {
    #[expect(clippy::too_many_arguments, reason = "only called by the renderer")]
    fn new(
        device: &wgpu::Device,
        size: UVec2,
        data: &SceneData,
        frame_buffer: &wgpu::Buffer,
        lighting_pipeline: &wgpu::ComputePipeline,
        tonemap_pipeline: &wgpu::RenderPipeline,
        reflection_table: &wgpu::TextureView,
        linear_sampler: &wgpu::Sampler,
    ) -> Self {
        let texture =
            |label, format, usage| gfx::texture(device, label, size.into(), format, usage);
        let gbuffer =
            GBUFFER_FORMATS.map(|format| texture("gbuffer", format, Usage::RENDER_ATTACHMENT));
        let depth = texture("depth", DEPTH_FORMAT, Usage::RENDER_ATTACHMENT);
        let hdr = texture("hdr", HDR_FORMAT, Usage::STORAGE_BINDING);
        let sampler = wgpu::BindingResource::Sampler(linear_sampler);
        let lighting = gfx::bind(
            device,
            &lighting_pipeline.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (1, view(&gbuffer[0])),
                (2, view(&gbuffer[1])),
                (3, view(&depth)),
                (4, data.lights.as_entire_binding()),
                (5, view(reflection_table)),
                (6, sampler.clone()),
                (7, view(&hdr)),
            ],
        );
        let tonemap = gfx::bind(
            device,
            &tonemap_pipeline.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (1, view(&hdr)),
                (2, sampler),
            ],
        );
        Self {
            size,
            gbuffer,
            depth,
            hdr,
            lighting,
            tonemap,
        }
    }
}

fn bind_gbuffer(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    frame_buffer: &wgpu::Buffer,
    data: &SceneData,
) -> wgpu::BindGroup {
    gfx::bind(
        device,
        &pipeline.get_bind_group_layout(0),
        &[
            (0, frame_buffer.as_entire_binding()),
            (1, data.objects.as_entire_binding()),
            (2, data.materials.as_entire_binding()),
        ],
    )
}

fn create_gbuffer_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    cull_mode: Option<wgpu::Face>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("gbuffer"),
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
            })],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &GBUFFER_FORMATS.map(|format| Some(format.into())),
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_tonemap_pipeline(device: &wgpu::Device, format: Format) -> wgpu::RenderPipeline {
    let module = &gfx::shader(device, "tonemap", include_str!("shaders/tonemap.wgsl"));
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("tonemap"),
        layout: None,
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
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Calculates once how glossy surfaces reflect their surroundings.
fn create_reflection_table(gpu: &Gpu, frame_buffer: &wgpu::Buffer) -> wgpu::TextureView {
    let size = (64, 64);
    let usage = Usage::STORAGE_BINDING;
    let table = gfx::texture(&gpu.device, "reflection table", size, HDR_FORMAT, usage);
    let source = include_str!("shaders/reflection_table.wgsl");
    let module = gfx::shader(&gpu.device, "reflection table", source);
    let pipeline = gfx::compute_pipeline(&gpu.device, "reflection table", &module, "main");
    let bindings = gfx::bind(
        &gpu.device,
        &pipeline.get_bind_group_layout(0),
        &[(0, frame_buffer.as_entire_binding()), (1, view(&table))],
    );
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    gfx::compute(
        &mut encoder,
        &mut None,
        "reflection table",
        &pipeline,
        &bindings,
        size,
    );
    gpu.queue.submit([encoder.finish()]);
    table
}
