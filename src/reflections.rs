//! Smooth surfaces mirror what else is in the picture, and with rays also what is not.
//!
//! A ray is followed across the depth of the picture, and what it hits is looked up in the
//! previous picture, which is already lit. What the camera doesn't see can't be found this way.
//! There the sky and the probes are mirrored, as without this, or rays are followed to what is there.

use glam::UVec2;
use wgpu::{TextureFormat as Format, TextureUsages as Usage, TextureView};

use crate::{
    environment::Panorama,
    gfx::{self, view},
    probes,
    profiler::Profiler,
    rays::World,
    renderer::HDR_FORMAT,
    scene_data::SceneData,
};

/// How often the depth is made half as large. A ray can cross 64 pixels at once.
const DEPTH_LEVELS: u32 = 7;
/// The same for the previous picture, which rough surfaces mirror blurred.
const COLOR_LEVELS: u32 = 6;

pub struct Pipelines {
    start_depth: wgpu::ComputePipeline,
    shrink_depth: wgpu::ComputePipeline,
    follow_rays: wgpu::ComputePipeline,
    start_color: wgpu::ComputePipeline,
    shrink_color: wgpu::ComputePipeline,
    /// Also blends between versions of a texture.
    sampler: wgpu::Sampler,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device) -> Self {
        let source = include_str!("shaders/reflections.wgsl");
        let module = gfx::shader(device, "reflections", source);
        let pipeline = |entry| gfx::compute_pipeline(device, entry, &module, entry);
        Self {
            start_depth: pipeline("start_depth"),
            shrink_depth: pipeline("shrink_depth"),
            follow_rays: pipeline("follow_rays"),
            start_color: pipeline("start_color"),
            shrink_color: pipeline("shrink_color"),
            sampler: gfx::smooth_sampler(device, "previous picture"),
        }
    }
}

/// What the reflections are made from.
pub struct Inputs<'a> {
    pub frame_buffer: &'a wgpu::Buffer,
    pub depth: &'a TextureView,
    pub normal: &'a TextureView,
    pub motion: &'a TextureView,
    /// The finished light of a frame, for the next one.
    pub lit: &'a TextureView,
}

/// Follows rays to what is not in the picture.
pub struct Rays {
    /// The code of the materials' graphs in `follow`.
    graphs: String,
    follow: wgpu::ComputePipeline,
    blur: wgpu::ComputePipeline,
}

impl Rays {
    pub fn new(device: &wgpu::Device, graphs: String) -> Self {
        let module = gfx::shader(
            device,
            "blur reflections",
            include_str!("shaders/reflection_blur.wgsl"),
        );
        Self {
            follow: rays_pipeline(device, &graphs),
            graphs,
            blur: gfx::compute_pipeline(device, "blur reflections", &module, "main"),
        }
    }

    /// Call when the scene can have other graphs.
    pub fn graphs_replaced(&mut self, device: &wgpu::Device, graphs: String) {
        if self.graphs != graphs {
            self.follow = rays_pipeline(device, &graphs);
            self.graphs = graphs;
        }
    }
}

fn rays_pipeline(device: &wgpu::Device, graphs: &str) -> wgpu::ComputePipeline {
    let source = include_str!("shaders/reflection_rays.wgsl");
    let module = gfx::shader_with(device, "reflection rays", graphs, source);
    gfx::compute_pipeline(device, "reflection rays", &module, "main")
}

/// What `Rays` reads.
pub struct Traced<'a> {
    pub data: &'a SceneData,
    pub world: &'a World,
    pub frame_buffer: &'a wgpu::Buffer,
    pub depth: &'a TextureView,
    pub normal: &'a TextureView,
    pub probes: &'a probes::Textures,
    pub sampler: &'a wgpu::Sampler,
    pub panorama: &'a Panorama,
}

/// A step with the size of what it writes.
type Step = (wgpu::BindGroup, (u32, u32));

pub struct Reflections {
    /// What each pixel mirrors of the picture, and in alpha how much of that is known.
    in_picture: TextureView,
    /// What rays found, and both together. Only if rays are followed.
    traced: Option<[TextureView; 2]>,
    depths: Vec<Step>,
    rays: Step,
    colors: Vec<Step>,
}

impl Reflections {
    pub fn new(
        device: &wgpu::Device,
        pipelines: &Pipelines,
        size: UVec2,
        inputs: Inputs,
        traces: bool,
    ) -> Self {
        // Each cell has four whole ones below it, which only works out for some sizes.
        let cell = 1 << (DEPTH_LEVELS - 1);
        let whole = (size.map(|side| side.next_multiple_of(cell))).into();
        let depth = gfx::levels(
            device,
            "closest depth",
            whole,
            Format::R32Float,
            DEPTH_LEVELS,
        );
        let most = size.max_element().ilog2() + 1;
        let history = gfx::levels(
            device,
            "previous picture",
            size.into(),
            HDR_FORMAT,
            COLOR_LEVELS.min(most),
        );
        let usage = Usage::STORAGE_BINDING;
        let mirrored = gfx::texture(device, "mirrored", size.into(), HDR_FORMAT, usage);
        let sampler = wgpu::BindingResource::Sampler(&pipelines.sampler);
        let bind = |pipeline: &wgpu::ComputePipeline, resources: &[_]| {
            gfx::bind(device, &pipeline.get_bind_group_layout(0), resources)
        };
        let depths = (depth.each.iter().enumerate())
            .map(|(level, (side, size))| {
                let (pipeline, source) = match level {
                    0 => (&pipelines.start_depth, (1, view(inputs.depth))),
                    _ => {
                        let larger = view(&depth.each[level - 1].0);
                        (&pipelines.shrink_depth, (8, larger))
                    }
                };
                (bind(pipeline, &[source, (9, view(side))]), *size)
            })
            .collect();
        let colors = (history.each.iter().enumerate())
            .map(|(level, (side, size))| {
                let output = (11, view(side));
                let bindings = match level {
                    0 => {
                        let lit = (10, view(inputs.lit));
                        let normal = (2, view(inputs.normal));
                        bind(&pipelines.start_color, &[normal, lit, output])
                    }
                    _ => {
                        let larger = (10, view(&history.each[level - 1].0));
                        let sampler = (6, sampler.clone());
                        bind(&pipelines.shrink_color, &[sampler, larger, output])
                    }
                };
                (bindings, *size)
            })
            .collect();
        let rays = bind(
            &pipelines.follow_rays,
            &[
                (0, inputs.frame_buffer.as_entire_binding()),
                (1, view(inputs.depth)),
                (2, view(inputs.normal)),
                (3, view(inputs.motion)),
                (4, view(&depth.all)),
                (5, view(&history.all)),
                (6, sampler.clone()),
                (7, view(&mirrored)),
            ],
        );
        Self {
            in_picture: mirrored,
            traced: traces.then(|| {
                ["found by rays", "all mirrored"]
                    .map(|label| gfx::texture(device, label, size.into(), HDR_FORMAT, usage))
            }),
            depths,
            rays: (rays, size.into()),
            colors,
        }
    }

    /// Call when the surfaces are drawn, and before they are lit.
    pub fn follow_rays(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &Pipelines,
        profiler: &mut Option<&mut Profiler>,
    ) {
        for (index, (bindings, size)) in self.depths.iter().enumerate() {
            let pipeline = match index {
                0 => &pipelines.start_depth,
                _ => &pipelines.shrink_depth,
            };
            gfx::compute(
                encoder,
                profiler,
                "closest depth",
                pipeline,
                bindings,
                *size,
            );
        }
        let (bindings, size) = &self.rays;
        let pipeline = &pipelines.follow_rays;
        gfx::compute(encoder, profiler, "reflections", pipeline, bindings, *size);
    }

    pub fn has_rays(&self) -> bool {
        self.traced.is_some()
    }

    /// What each pixel mirrors, and in alpha how much of that is known.
    pub fn mirrored(&self) -> &TextureView {
        (self.traced.as_ref()).map_or(&self.in_picture, |[_, all]| all)
    }

    /// Looks for what `follow_rays` didn't find. Call after that.
    pub fn trace(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        rays: &Rays,
        inputs: &Traced,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let Some([found, all]) = &self.traced else {
            return;
        };
        let frame = (0, inputs.frame_buffer.as_entire_binding());
        let mut resources = vec![
            frame.clone(),
            (8, view(inputs.depth)),
            (9, view(inputs.normal)),
            (10, view(&self.in_picture)),
            (11, view(found)),
            (13, view(&inputs.probes.light)),
            (14, view(&inputs.probes.distance)),
            (15, inputs.probes.states.as_entire_binding()),
            (16, wgpu::BindingResource::Sampler(inputs.sampler)),
            (20, view(&inputs.panorama.view)),
            (21, wgpu::BindingResource::Sampler(&inputs.panorama.sampler)),
        ];
        resources.extend(inputs.world.bindings(inputs.data));
        let size = self.rays.1;
        let bindings = gfx::bind(device, &rays.follow.get_bind_group_layout(0), &resources);
        let name = "reflection rays";
        gfx::compute(encoder, profiler, name, &rays.follow, &bindings, size);
        let bindings = gfx::bind(
            device,
            &rays.blur.get_bind_group_layout(0),
            &[
                frame,
                (1, view(inputs.depth)),
                (2, view(inputs.normal)),
                (3, view(&self.in_picture)),
                (4, view(found)),
                (5, view(all)),
            ],
        );
        let name = "blur reflections";
        gfx::compute(encoder, profiler, name, &rays.blur, &bindings, size);
    }

    /// Keeps the lit picture for the next frame.
    pub fn remember(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &Pipelines,
        profiler: &mut Option<&mut Profiler>,
    ) {
        for (index, (bindings, size)) in self.colors.iter().enumerate() {
            let pipeline = match index {
                0 => &pipelines.start_color,
                _ => &pipelines.shrink_color,
            };
            gfx::compute(encoder, profiler, "keep picture", pipeline, bindings, *size);
        }
    }
}
