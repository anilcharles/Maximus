//! Fog that the sun and lamps shine through, and clouds. See air.wgsl.

use glam::UVec2;
use wgpu::{TextureFormat as Format, TextureUsages as Usage, TextureView};

use crate::{
    gfx::{self, view},
    profiler::Profiler,
    renderer::HDR_FORMAT,
};

/// How many cells the fog around the camera is cut into: across, down, and away.
const CELLS: [u32; 3] = [160, 90, 80];
/// The noise that clouds are made of repeats after this many texels.
const NOISE: u32 = 96;

/// The noise for clouds.
pub struct CloudNoise {
    pub texture: TextureView,
    pub sampler: wgpu::Sampler,
}

fn volume(device: &wgpu::Device, label: &str, [x, y, z]: [u32; 3], format: Format) -> TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: x,
            height: y,
            depth_or_array_layers: z,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format,
        usage: Usage::STORAGE_BINDING | Usage::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    texture.create_view(&Default::default())
}

impl CloudNoise {
    /// Stands in for it while there are no clouds.
    pub fn none(device: &wgpu::Device) -> Self {
        Self::empty(device, 1)
    }

    fn empty(device: &wgpu::Device, size: u32) -> Self {
        let repeat = wgpu::AddressMode::Repeat;
        Self {
            texture: volume(device, "cloud noise", [size; 3], Format::Rgba8Unorm),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("cloud noise"),
                address_mode_u: repeat,
                address_mode_v: repeat,
                address_mode_w: repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
        }
    }

    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let noise = Self::empty(device, NOISE);
        let source = include_str!("shaders/cloud_noise.wgsl");
        let module = gfx::shader(device, "cloud noise", source);
        let pipeline = gfx::compute_pipeline(device, "cloud noise", &module, "main");
        let layout = pipeline.get_bind_group_layout(0);
        let bindings = gfx::bind(device, &layout, &[(1, view(&noise.texture))]);
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        let groups = NOISE.div_ceil(4);
        pass.dispatch_workgroups(groups, groups, groups);
        drop(pass);
        queue.submit([encoder.finish()]);
        noise
    }
}

pub struct Pipelines {
    farthest: wgpu::ComputePipeline,
    light: wgpu::ComputePipeline,
    add_up: wgpu::ComputePipeline,
    clouds: wgpu::ComputePipeline,
    apply: wgpu::ComputePipeline,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = gfx::shader(device, "air", include_str!("shaders/air.wgsl"));
        let pipeline = |name, entry| gfx::compute_pipeline(device, name, &module, entry);
        Self {
            farthest: pipeline("find fog", "find_farthest"),
            light: pipeline("light fog", "light_cells"),
            add_up: pipeline("add up fog", "add_up"),
            clouds: pipeline("clouds", "draw_clouds"),
            apply: pipeline("fog", "apply"),
        }
    }
}

/// What it reads.
pub struct Inputs<'a> {
    pub frame_buffer: &'a wgpu::Buffer,
    pub views: wgpu::BindingResource<'a>,
    pub shadow_map: &'a TextureView,
    pub shadow_sampler: &'a wgpu::Sampler,
    pub lights: &'a wgpu::Buffer,
    pub clusters: &'a wgpu::Buffer,
    pub lamp_shadow_map: &'a TextureView,
    pub linear_sampler: &'a wgpu::Sampler,
    pub environment: &'a TextureView,
    pub environment_sampler: &'a wgpu::Sampler,
    pub noise: &'a CloudNoise,
    pub depth: &'a TextureView,
    /// Where the finished picture goes.
    pub hdr: &'a TextureView,
}

pub struct Air {
    size: UVec2,
    /// The lit picture without fog and clouds.
    pub lit: TextureView,
    cells: [TextureView; 2],
    clouds: TextureView,
    /// How far away the last thing is in each column of cells.
    farthest: TextureView,
    /// Takes the place of the depth, so that cells behind things are lit too.
    #[cfg(test)]
    nothing: Option<TextureView>,
}

impl Air {
    pub fn new(device: &wgpu::Device, size: UVec2) -> Self {
        let half = size.map(|side| side.div_ceil(2));
        let usage = Usage::STORAGE_BINDING | Usage::RENDER_ATTACHMENT | Usage::COPY_SRC;
        let cells = ["lit fog", "fog"];
        Self {
            size,
            lit: gfx::texture(device, "lit", size.into(), HDR_FORMAT, usage),
            cells: cells.map(|label| volume(device, label, CELLS, HDR_FORMAT)),
            clouds: gfx::texture(device, "clouds", half.into(), HDR_FORMAT, usage),
            farthest: gfx::texture(
                device,
                "how far fog is seen",
                (CELLS[0], CELLS[1]),
                Format::R32Float,
                Usage::STORAGE_BINDING,
            ),
            #[cfg(test)]
            nothing: None,
        }
    }

    /// Whether cells behind things are lit too.
    #[cfg(test)]
    pub fn lights_all(&mut self, device: &wgpu::Device, all: bool) {
        let format = crate::renderer::DEPTH_FORMAT;
        let depth = || gfx::texture(device, "nothing", (1, 1), format, Usage::RENDER_ATTACHMENT);
        self.nothing = all.then(depth);
    }

    /// The fog between the camera and each place.
    pub fn fog(&self) -> &TextureView {
        &self.cells[1]
    }

    pub fn draw(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &Pipelines,
        inputs: &Inputs,
        has_clouds: bool,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let sampler = wgpu::BindingResource::Sampler;
        let frame = || (0, inputs.frame_buffer.as_entire_binding());
        let noise = || (24, view(&inputs.noise.texture));
        let noise_sampler = || (25, sampler(&inputs.noise.sampler));
        let around = || (20, view(inputs.environment));
        let around_sampler = || (21, sampler(inputs.environment_sampler));
        let bind = |pipeline: &wgpu::ComputePipeline, resources: &[_]| {
            gfx::bind(device, &pipeline.get_bind_group_layout(0), resources)
        };
        let depth = inputs.depth;
        #[cfg(test)]
        let depth = self.nothing.as_ref().unwrap_or(depth);
        let farthest = bind(
            &pipelines.farthest,
            &[frame(), (10, view(depth)), (14, view(&self.farthest))],
        );
        let [x, y, z] = CELLS;
        gfx::compute(
            encoder,
            profiler,
            "find fog",
            &pipelines.farthest,
            &farthest,
            (x, y),
        );
        let light = bind(
            &pipelines.light,
            &[
                frame(),
                (1, inputs.views.clone()),
                (2, view(inputs.shadow_map)),
                (3, sampler(inputs.shadow_sampler)),
                (4, inputs.lights.as_entire_binding()),
                (5, inputs.clusters.as_entire_binding()),
                (6, view(inputs.lamp_shadow_map)),
                (7, view(&self.cells[0])),
                (15, view(&self.farthest)),
                around(),
                around_sampler(),
                noise(),
                noise_sampler(),
            ],
        );
        {
            let mut pass = gfx::compute_pass(encoder, profiler, "light fog");
            pass.set_pipeline(&pipelines.light);
            pass.set_bind_group(0, &light, &[]);
            pass.dispatch_workgroups(x.div_ceil(4), y.div_ceil(4), z.div_ceil(4));
        }
        let cells = [(8, view(&self.cells[0])), (7, view(&self.cells[1]))];
        let add_up = bind(&pipelines.add_up, &cells);
        let name = "add up fog";
        gfx::compute(encoder, profiler, name, &pipelines.add_up, &add_up, (x, y));
        if has_clouds {
            let clouds = bind(
                &pipelines.clouds,
                &[
                    frame(),
                    (10, view(inputs.depth)),
                    (12, view(&self.clouds)),
                    noise(),
                    noise_sampler(),
                ],
            );
            let half = self.size.map(|side| side.div_ceil(2)).into();
            gfx::compute(
                encoder,
                profiler,
                "clouds",
                &pipelines.clouds,
                &clouds,
                half,
            );
        }
        let apply = bind(
            &pipelines.apply,
            &[
                frame(),
                (8, view(&self.cells[1])),
                (9, sampler(inputs.linear_sampler)),
                (10, view(inputs.depth)),
                (11, view(&self.lit)),
                (12, view(inputs.hdr)),
                (13, view(&self.clouds)),
                around(),
                around_sampler(),
            ],
        );
        let size = self.size.into();
        gfx::compute(encoder, profiler, "fog", &pipelines.apply, &apply, size);
    }
}
