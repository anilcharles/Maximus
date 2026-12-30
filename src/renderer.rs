//! Draws a scene with `wgpu`.
//!
//! A frame starts by listing what can be seen, and drawing the sun's shadow. Then it draws what
//! each pixel shows (the G-buffer), and lights it. The result is made larger with the help of
//! earlier frames, and turned into colors for the screen.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, UVec2, Vec2, Vec3, Vec4, vec2};
use wgpu::{TextureFormat as Format, TextureUsages as Usage};

use crate::{
    camera::{Camera, NEAR},
    gfx::{self, view},
    gpu::Gpu,
    mesh::Vertex,
    probes::{self, Probes},
    profiler::Profiler,
    rays::World,
    scene::{Scene, Sky},
    scene_data::SceneData,
    settings::Settings,
    shadows::{self, Shadows},
    upscaler::{self, Upscaler},
    visibility::{self, Visibility},
};

const DEPTH_FORMAT: Format = Format::Depth32Float;
pub const HDR_FORMAT: Format = Format::Rgba16Float;
/// Color, normal and motion. Must match `FragmentOutput` in gbuffer.wgsl.
const GBUFFER_FORMATS: [Format; 3] = [
    Format::Rgba8UnormSrgb,
    Format::Rgba16Float,
    Format::Rg16Float,
];
/// The blocks that the view is cut into to sort lamps. Must match `CLUSTERS` in common.wgsl.
const CLUSTERS: u32 = 40 * 23 * 24;
/// Half the angle that the sun covers in the sky, in radians.
const SUN_RADIUS: f32 = 0.004_65;

/// Must match `Frame` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct FrameUniform {
    view_projection: Mat4,
    inverse_view_projection: Mat4,
    previous_view_projection: Mat4,
    view: Mat4,
    slopes: Vec4,
    jitter: Vec4,
    camera_position: Vec4,
    sun_direction: Vec4,
    sun_color: Vec4,
    zenith: Vec4,
    horizon: Vec4,
    sky_irradiance: [Vec4; 3],
    size: Vec4,
    probe_levels: [Vec4; probes::LEVELS],
    probe_turn: [u32; 4],
    light_count: u32,
    settings: u32,
    number: u32,
    pub sample: u32,
}

/// What to draw.
#[derive(Clone, Copy, PartialEq)]
pub struct Frame {
    pub camera: Camera,
    pub time: f32,
    pub settings: Settings,
    /// Lines on the floor, to see where things are while editing.
    pub grid: bool,
}

/// What the previous frame looked like, to know how far everything moved.
#[derive(Clone, Copy)]
struct Previous {
    view_projection: Mat4,
    time: f32,
}

/// The textures as large as the picture, and what depends on them.
struct Targets {
    /// The size that everything is drawn at. The finished picture can be larger.
    size: UVec2,
    /// The settings that these were made for.
    settings: Settings,
    /// What makes the picture larger, and the result.
    upscaler: Option<(Upscaler, wgpu::TextureView)>,
    gbuffer: [wgpu::TextureView; 3],
    depth: wgpu::TextureView,
    hdr: wgpu::TextureView,
    gtao: wgpu::BindGroup,
    blur: wgpu::BindGroup,
    lighting: wgpu::BindGroup,
    tonemap: wgpu::BindGroup,
    grid: wgpu::BindGroup,
}

/// What stays the same when the size of the picture changes.
struct Shared {
    data: SceneData,
    frame_buffer: wgpu::Buffer,
    visibility: Visibility,
    shadows: Shadows,
    clusters: wgpu::Buffer,
    cluster_pipeline: wgpu::ComputePipeline,
    cluster_bindings: wgpu::BindGroup,
    gtao_pipeline: wgpu::ComputePipeline,
    blur_pipeline: wgpu::ComputePipeline,
    lighting_pipeline: wgpu::ComputePipeline,
    tonemap_pipeline: wgpu::RenderPipeline,
    grid_pipeline: wgpu::RenderPipeline,
    reflection_table: wgpu::TextureView,
    linear_sampler: wgpu::Sampler,
    /// Made when they are first needed.
    probes: Option<Probes>,
    no_probes: probes::Textures,
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub scene: Scene,
    /// The last sky and its light, which takes a while to add up.
    sky_irradiance: Option<([Vec3; 2], [Vec3; 3])>,
    shared: Shared,
    /// For meshes seen from the front only, and for those seen from both sides.
    gbuffer_pipelines: [wgpu::RenderPipeline; 2],
    gbuffer_bindings: [wgpu::BindGroup; 2],
    targets: Targets,
    output_size: UVec2,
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
        let visibility = Visibility::new(device, &frame_buffer, &data);
        let shadows = Shadows::new(device, &data, &visibility);
        let gbuffer = gfx::shader(device, "gbuffer", include_str!("shaders/gbuffer.wgsl"));
        let gbuffer_pipelines = [Some(wgpu::Face::Back), None]
            .map(|cull_mode| create_gbuffer_pipeline(device, &gbuffer, cull_mode));
        let gbuffer_bindings = gbuffer_pipelines.each_ref().map(|pipeline| {
            gfx::bind(
                device,
                &pipeline.get_bind_group_layout(0),
                &[
                    (0, frame_buffer.as_entire_binding()),
                    (1, data.objects.as_entire_binding()),
                    (2, data.materials.as_entire_binding()),
                    (3, visibility.visible.as_entire_binding()),
                ],
            )
        });
        let compute = |label, source| {
            let module = gfx::shader(device, label, source);
            gfx::compute_pipeline(device, label, &module, "main")
        };
        let clusters = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("clusters"),
            // One bit for each lamp, in groups of 32.
            size: u64::from(CLUSTERS * data.light_count.div_ceil(32).max(1)) * 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let cluster_pipeline = compute("clusters", include_str!("shaders/clusters.wgsl"));
        let cluster_bindings = gfx::bind(
            device,
            &cluster_pipeline.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (1, data.lights.as_entire_binding()),
                (2, clusters.as_entire_binding()),
            ],
        );
        let shared = Shared {
            clusters,
            cluster_pipeline,
            cluster_bindings,
            gtao_pipeline: compute("gtao", include_str!("shaders/gtao.wgsl")),
            blur_pipeline: compute("blur", include_str!("shaders/blur.wgsl")),
            lighting_pipeline: compute("lighting", include_str!("shaders/lighting.wgsl")),
            tonemap_pipeline: create_picture_pipeline(
                device,
                "tonemap",
                include_str!("shaders/tonemap.wgsl"),
                format.into(),
            ),
            grid_pipeline: create_picture_pipeline(
                device,
                "grid",
                include_str!("shaders/grid.wgsl"),
                wgpu::ColorTargetState {
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..format.into()
                },
            ),
            reflection_table: create_reflection_table(gpu, &frame_buffer),
            linear_sampler,
            probes: None,
            no_probes: probes::Textures::empty(device),
            data,
            frame_buffer,
            visibility,
            shadows,
        };
        Self {
            device: device.clone(),
            queue: gpu.queue.clone(),
            scene,
            sky_irradiance: None,
            gbuffer_pipelines,
            gbuffer_bindings,
            targets: Targets::new(device, size, Settings::NONE, &shared),
            output_size: size,
            shared,
            previous: None,
            number: 0,
        }
    }

    /// Changes to an edited version of the scene. Gives the scene back if it needs a new renderer:
    /// see `SceneData::edit`.
    pub fn edit(&mut self, scene: Scene, time: f32) -> Option<Scene> {
        if !self.shared.data.edit(&self.queue, &scene, time) {
            return Some(scene);
        }
        self.scene = scene;
        if let Some(probes) = &mut self.shared.probes {
            probes.scene_changed();
        }
        None
    }

    pub fn resize(&mut self, size: UVec2) {
        let settings = self.targets.settings;
        self.output_size = size;
        self.targets = Targets::new(&self.device, size, settings, &self.shared);
        self.previous = None;
    }

    /// Makes new textures if the picture should be drawn at a different size, and probes if they
    /// are needed for the first time.
    pub fn fit(&mut self, settings: Settings) {
        let known = self.targets.settings;
        let light_probes =
            settings.has("gi") && self.shared.probes.is_none() && self.can_bounce_light();
        if light_probes {
            let shared = &self.shared;
            let probes = Probes::new(
                &self.device,
                &self.queue,
                &self.scene,
                &shared.data,
                &shared.frame_buffer,
                &shared.linear_sampler,
            );
            self.shared.probes = Some(probes);
        }
        if light_probes
            || known.scale != settings.scale
            || known.has("upscaling") != settings.has("upscaling")
        {
            self.targets = Targets::new(&self.device, self.output_size, settings, &self.shared);
            self.previous = None;
        }
    }

    /// False if this computer can't trace rays.
    pub fn can_bounce_light(&self) -> bool {
        World::is_possible(&self.device)
    }

    pub fn can_upscale(&self) -> bool {
        Upscaler::is_possible(&self.device)
    }

    pub fn size(&self) -> UVec2 {
        self.targets.size
    }

    /// Where the lit picture is, before it is made ready for the screen.
    pub fn hdr(&self) -> &wgpu::TextureView {
        &self.targets.hdr
    }

    pub fn data(&self) -> &SceneData {
        &self.shared.data
    }

    pub fn frame_buffer(&self) -> &wgpu::Buffer {
        &self.shared.frame_buffer
    }

    /// Moves the scene to where it is in `frame`, and describes the frame to the shaders.
    pub fn prepare(&mut self, frame: &Frame) -> FrameUniform {
        let size = self.targets.size.as_vec2();
        let clean = frame.camera.view_projection(size.x / size.y);
        let jitter = self.jitter() * vec2(2.0, -2.0) / size;
        let view_projection = Mat4::from_translation(jitter.extend(0.0)) * clean;
        let previous = self.previous.unwrap_or(Previous {
            view_projection: clean,
            time: frame.time,
        });
        self.shared
            .data
            .update(&self.queue, &self.scene, frame.time, previous.time);
        let sky = (self.scene.sky)(frame.time);
        let uniform = FrameUniform {
            view_projection,
            inverse_view_projection: view_projection.inverse(),
            previous_view_projection: previous.view_projection,
            view: frame.camera.view(),
            slopes: frame
                .camera
                .slopes(size.x / size.y)
                .extend(NEAR)
                .extend(0.0),
            jitter: jitter.extend(0.0).extend(0.0),
            camera_position: frame.camera.position.extend(1.0),
            sun_direction: sky.sun_direction.extend(SUN_RADIUS),
            sun_color: sky.sun_color.extend(0.0),
            zenith: sky.zenith.extend(sky.exposure),
            horizon: sky.horizon.extend(sky.fog),
            sky_irradiance: self.sky_irradiance(&sky).map(|light| light.extend(0.0)),
            size: Vec4::new(size.x, size.y, 1.0 / size.x, 1.0 / size.y),
            probe_levels: match self.shared.probes {
                Some(_) => probes::levels(frame.camera.position),
                None => Default::default(),
            },
            probe_turn: [0; 4],
            light_count: self.scene.lights.len() as u32,
            settings: frame.settings.bits(),
            number: self.number,
            sample: 0,
        };
        self.write_frame(&uniform);
        // Errors smaller than half a pixel of the finished picture, or than a texel of a
        // shadow, can't be seen.
        let half_pixel = frame.camera.slopes(size.x / size.y).y / self.output_size.y as f32;
        let mut views = [(view_projection, [half_pixel, 0.0]); visibility::VIEWS];
        let cascades = shadows::cascades(&frame.camera, size.x / size.y, sky.sun_direction);
        for (view, (from_sun, texel)) in views[1..].iter_mut().zip(cascades) {
            *view = (from_sun, [0.0, texel]);
        }
        self.shared.visibility.update(&self.queue, views);
        self.previous = Some(Previous {
            view_projection: clean,
            time: frame.time,
        });
        self.number = self.number.wrapping_add(1);
        uniform
    }

    /// How far to the side the next frame is drawn, in pixels to the right and down.
    fn jitter(&self) -> Vec2 {
        match self.targets.upscaler {
            Some(_) => upscaler::jitter(self.number, self.targets.size, self.output_size),
            None => Vec2::ZERO,
        }
    }

    pub fn write_frame(&self, uniform: &FrameUniform) {
        self.queue
            .write_buffer(&self.shared.frame_buffer, 0, bytemuck::bytes_of(uniform));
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

    /// Draws one frame to `output`.
    pub fn draw(
        &mut self,
        output: &wgpu::TextureView,
        frame: &Frame,
        mut profiler: Option<&mut Profiler>,
    ) {
        self.fit(frame.settings);
        let (jitter, reset) = (self.jitter(), self.previous.is_none());
        let still = (self.previous)
            .is_some_and(|previous| self.scene.is_same_at(previous.time, frame.time));
        let uniform = self.prepare(frame);
        let bounce = frame.settings.has("gi");
        if bounce {
            self.start_probes(uniform, frame, still);
        } else if let Some(probes) = &mut self.shared.probes {
            probes.pause();
        }
        let encoder = &mut self.device.create_command_encoder(&Default::default());
        let mut commands = Vec::new();
        if let Some(profiler) = &mut profiler {
            profiler.start_frame();
        }
        let shared = &self.shared;
        shared.visibility.cull(encoder, &mut profiler);
        if frame.settings.has("shadows") {
            shared
                .shadows
                .draw(encoder, &shared.data, &shared.visibility, &mut profiler);
        }
        if bounce && let Some(probes) = &shared.probes {
            probes.update(encoder, &mut profiler);
        }
        self.draw_gbuffer(encoder, &mut profiler);
        if frame.settings.has("clusters") {
            // The shader has groups of 64 blocks in a row, instead of 8 x 8 pixels.
            gfx::compute(
                encoder,
                &mut profiler,
                "clusters",
                &shared.cluster_pipeline,
                &shared.cluster_bindings,
                (CLUSTERS / 8, 1),
            );
        }
        if frame.settings.has("gtao") {
            let targets = &self.targets;
            for (name, pipeline, bindings) in [
                ("gtao", &shared.gtao_pipeline, &targets.gtao),
                ("gtao blur", &shared.blur_pipeline, &targets.blur),
            ] {
                let size = targets.size.into();
                gfx::compute(encoder, &mut profiler, name, pipeline, bindings, size);
            }
        }
        gfx::compute(
            encoder,
            &mut profiler,
            "lighting",
            &shared.lighting_pipeline,
            &self.targets.lighting,
            self.targets.size.into(),
        );
        if let Some((upscaler, output)) = &self.targets.upscaler {
            // Its commands don't go through `wgpu`, so they need an encoder of their own.
            let next = self.device.create_command_encoder(&Default::default());
            commands.push(std::mem::replace(encoder, next).finish());
            let input = upscaler::Input {
                color: &self.targets.hdr,
                depth: &self.targets.depth,
                motion: &self.targets.gbuffer[2],
                output,
                size: self.targets.size,
                jitter,
                reset,
            };
            commands.push(upscaler.encode(&self.device, &input));
        }
        self.tonemap(encoder, output, &mut profiler);
        if frame.grid {
            self.draw_grid(encoder, output);
        }
        if let Some(profiler) = profiler {
            profiler.end_frame(encoder);
        }
        let next = self.device.create_command_encoder(&Default::default());
        commands.push(std::mem::replace(encoder, next).finish());
        self.queue.submit(commands);
    }

    /// Chooses the probes to light in this frame. The first time, lights all of them.
    fn start_probes(&mut self, mut uniform: FrameUniform, frame: &Frame, still: bool) {
        let Some(probes) = &mut self.shared.probes else {
            return;
        };
        let mut encoder = self.device.create_command_encoder(&Default::default());
        probes.follow(frame.settings, frame.time);
        probes.place(&mut encoder, &self.scene, frame.time);
        self.queue.submit([encoder.finish()]);
        let write = |uniform: &FrameUniform| {
            let bytes = bytemuck::bytes_of(uniform);
            self.queue.write_buffer(&self.shared.frame_buffer, 0, bytes);
        };
        let number = uniform.number;
        for turn in 0..probes.first_turns() {
            uniform.probe_turn = probes.next_turn(true);
            // Different rays every time, also from those of the next frames.
            uniform.number = !turn;
            write(&uniform);
            let mut encoder = self.device.create_command_encoder(&Default::default());
            probes.update(&mut encoder, &mut None);
            self.queue.submit([encoder.finish()]);
        }
        uniform.number = number;
        uniform.probe_turn = probes.next_turn(still);
        write(&uniform);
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
        for two_sided in [false, true] {
            pass.set_pipeline(&self.gbuffer_pipelines[usize::from(two_sided)]);
            pass.set_bind_group(0, &self.gbuffer_bindings[usize::from(two_sided)], &[]);
            let shared = &self.shared;
            shared
                .visibility
                .draw(&mut pass, &shared.data, visibility::CAMERA, |batch| {
                    batch.two_sided == two_sided
                });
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
        pass.set_pipeline(&self.shared.tonemap_pipeline);
        pass.set_bind_group(0, &self.targets.tonemap, &[]);
        pass.draw(0..3, 0..1);
    }

    fn draw_grid(&self, encoder: &mut wgpu::CommandEncoder, output: &wgpu::TextureView) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("grid"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.shared.grid_pipeline);
        pass.set_bind_group(0, &self.targets.grid, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl Targets {
    fn new(device: &wgpu::Device, output: UVec2, settings: Settings, shared: &Shared) -> Self {
        let size = (output * settings.scale / 100).max(UVec2::ONE);
        let upscaler = settings
            .has("upscaling")
            .then(|| Upscaler::new(device, size, output))
            .flatten()
            .map(|upscaler| {
                let usage = Usage::STORAGE_BINDING | Usage::RENDER_ATTACHMENT;
                let texture = gfx::texture(device, "upscaled", output.into(), HDR_FORMAT, usage);
                (upscaler, texture)
            });
        // Without an upscaler, a small picture would only be blurry.
        let size = match upscaler {
            None if settings.has("upscaling") => output,
            _ => size,
        };
        let texture =
            |label, format, usage| gfx::texture(device, label, size.into(), format, usage);
        let gbuffer =
            GBUFFER_FORMATS.map(|format| texture("gbuffer", format, Usage::RENDER_ATTACHMENT));
        let depth = texture("depth", DEPTH_FORMAT, Usage::RENDER_ATTACHMENT);
        let hdr = texture("hdr", HDR_FORMAT, Usage::STORAGE_BINDING);
        let [raw_occlusion, occlusion] = ["raw occlusion", "occlusion"]
            .map(|label| texture(label, Format::R32Float, Usage::STORAGE_BINDING));
        let sampler = wgpu::BindingResource::Sampler(&shared.linear_sampler);
        let shadow_sampler = wgpu::BindingResource::Sampler(&shared.shadows.sampler);
        let frame_buffer = &shared.frame_buffer;
        let probes = match &shared.probes {
            Some(probes) => &probes.textures,
            None => &shared.no_probes,
        };
        let gtao = gfx::bind(
            device,
            &shared.gtao_pipeline.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (1, view(&gbuffer[1])),
                (2, view(&depth)),
                (3, view(&raw_occlusion)),
            ],
        );
        let blur = gfx::bind(
            device,
            &shared.blur_pipeline.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (1, view(&raw_occlusion)),
                (2, view(&depth)),
                (3, view(&occlusion)),
            ],
        );
        let lighting = gfx::bind(
            device,
            &shared.lighting_pipeline.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (1, view(&gbuffer[0])),
                (2, view(&gbuffer[1])),
                (3, view(&depth)),
                (4, shared.data.lights.as_entire_binding()),
                (5, view(&shared.reflection_table)),
                (6, sampler.clone()),
                (7, view(&hdr)),
                (8, shared.visibility.views()),
                (9, view(&shared.shadows.map)),
                (10, shadow_sampler),
                (11, shared.clusters.as_entire_binding()),
                (12, view(&occlusion)),
                (13, view(&probes.light)),
                (14, view(&probes.distance)),
                (15, probes.states.as_entire_binding()),
                (16, sampler.clone()),
            ],
        );
        let tonemap = gfx::bind(
            device,
            &shared.tonemap_pipeline.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (
                    1,
                    view(upscaler.as_ref().map_or(&hdr, |(_, output)| output)),
                ),
                (2, sampler),
            ],
        );
        let grid = gfx::bind(
            device,
            &shared.grid_pipeline.get_bind_group_layout(0),
            &[(0, frame_buffer.as_entire_binding()), (1, view(&depth))],
        );
        Self {
            size,
            settings,
            upscaler,
            gbuffer,
            depth,
            hdr,
            gtao,
            blur,
            lighting,
            tonemap,
            grid,
        }
    }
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

/// Draws over the whole picture.
fn create_picture_pipeline(
    device: &wgpu::Device,
    name: &str,
    source: &str,
    target: wgpu::ColorTargetState,
) -> wgpu::RenderPipeline {
    let module = &gfx::shader(device, name, source);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(name),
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
            targets: &[Some(target)],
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
