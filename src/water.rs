//! Water with waves, drawn on the lit picture. See water.wgsl.

use wgpu::{TextureUsages as Usage, TextureView};

use crate::{
    gfx::{self, view},
    profiler::Profiler,
    renderer::{DEPTH_FORMAT, HDR_FORMAT, MOTION_FORMAT},
    scene_data::SceneData,
};

/// Each water has this many squares along its sides, which move up and down. Must match `SIDE` in
/// water.wgsl.
const SIDE: u32 = 160;

/// What finds what water mirrors, and what draws it.
#[derive(Clone)]
pub struct Pipelines {
    mirror: wgpu::RenderPipeline,
    water: wgpu::RenderPipeline,
}

/// What water mirrors of the picture, at half its size.
struct Mirror {
    view: TextureView,
    depth: TextureView,
    bindings: wgpu::BindGroup,
}

pub struct Water {
    pipelines: Pipelines,
    /// `None` to look for it in every pixel.
    mirror: Option<Mirror>,
    /// Copies of the picture and its depths without water.
    below: TextureView,
    depth_below: TextureView,
    bindings: wgpu::BindGroup,
}

pub struct Inputs<'a> {
    pub data: &'a SceneData,
    pub frame_buffer: &'a wgpu::Buffer,
    pub views: wgpu::BindingResource<'a>,
    pub shadow_map: &'a TextureView,
    pub shadow_sampler: &'a wgpu::Sampler,
    pub linear_sampler: &'a wgpu::Sampler,
    pub environment: &'a TextureView,
    pub environment_sampler: &'a wgpu::Sampler,
    pub cloud_noise: &'a crate::air::CloudNoise,
    pub lit: &'a TextureView,
    pub depth: &'a TextureView,
    pub motion: &'a TextureView,
}

pub fn create_pipelines(device: &wgpu::Device) -> Pipelines {
    let module = gfx::shader(device, "water", include_str!("shaders/water.wgsl"));
    let create = |entry_point, targets: &[Option<wgpu::ColorTargetState>]| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(entry_point),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            // It is seen from below too.
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                targets,
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    Pipelines {
        mirror: create("fs_mirror", &[Some(HDR_FORMAT.into())]),
        water: create(
            "fs_main",
            &[Some(HDR_FORMAT.into()), Some(MOTION_FORMAT.into())],
        ),
    }
}

fn copy_of(device: &wgpu::Device, label: &str, texture: &TextureView) -> TextureView {
    let texture = texture.texture();
    let size = (texture.width(), texture.height());
    gfx::texture(device, label, size, texture.format(), Usage::COPY_DST)
}

impl Water {
    /// With `halves`, it looks for what it mirrors at half the size of the picture.
    pub fn new(device: &wgpu::Device, pipelines: Pipelines, inputs: &Inputs, halves: bool) -> Self {
        let below = copy_of(device, "below water", inputs.lit);
        let depth_below = copy_of(device, "depth below water", inputs.depth);
        let sampler = wgpu::BindingResource::Sampler;
        let mirror = halves.then(|| {
            let whole = inputs.lit.texture();
            // Must match `half_size` in water.wgsl.
            let size = [whole.width(), whole.height()].map(|side| side.div_ceil(2));
            let texture = |label, format| {
                gfx::texture(device, label, size.into(), format, Usage::RENDER_ATTACHMENT)
            };
            let bindings = gfx::bind(
                device,
                &pipelines.mirror.get_bind_group_layout(0),
                &[
                    (0, inputs.frame_buffer.as_entire_binding()),
                    (1, inputs.data.waters.as_entire_binding()),
                    (3, view(&below)),
                    (4, view(&depth_below)),
                    (5, sampler(inputs.linear_sampler)),
                ],
            );
            Mirror {
                view: texture("mirrored by water", HDR_FORMAT),
                depth: texture("depth of mirrors", DEPTH_FORMAT),
                bindings,
            }
        });
        let nothing = gfx::texture(device, "no mirror", (1, 1), HDR_FORMAT, Usage::empty());
        let mirrored = mirror.as_ref().map_or(&nothing, |mirror| &mirror.view);
        let bindings = gfx::bind(
            device,
            &pipelines.water.get_bind_group_layout(0),
            &[
                (0, inputs.frame_buffer.as_entire_binding()),
                (1, inputs.data.waters.as_entire_binding()),
                (2, inputs.data.materials.as_entire_binding()),
                (3, view(&below)),
                (4, view(&depth_below)),
                (5, sampler(inputs.linear_sampler)),
                (6, inputs.views.clone()),
                (7, view(inputs.shadow_map)),
                (8, sampler(inputs.shadow_sampler)),
                (9, view(mirrored)),
                (20, view(inputs.environment)),
                (21, sampler(inputs.environment_sampler)),
                (24, view(&inputs.cloud_noise.texture)),
                (25, sampler(&inputs.cloud_noise.sampler)),
            ],
        );
        Self {
            pipelines,
            mirror,
            below,
            depth_below,
            bindings,
        }
    }

    /// See `new`.
    pub fn halves(&self) -> bool {
        self.mirror.is_some()
    }

    fn find_mirrored(
        &self,
        mirror: &Mirror,
        encoder: &mut wgpu::CommandEncoder,
        water_count: u32,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("water mirror"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &mirror.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    // Less than 0: there is no water.
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        a: -1.0,
                        ..wgpu::Color::TRANSPARENT
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &mirror.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: profiler
                .as_mut()
                .map(|profiler| profiler.render("water mirror")),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipelines.mirror);
        pass.set_bind_group(0, &mirror.bindings, &[]);
        pass.draw(0..SIDE * SIDE * 6, 0..water_count);
    }

    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &Inputs,
        profiler: &mut Option<&mut Profiler>,
    ) {
        for (from, to) in [(inputs.lit, &self.below), (inputs.depth, &self.depth_below)] {
            let (from, to) = (from.texture(), to.texture());
            encoder.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), from.size());
        }
        if let Some(mirror) = &self.mirror {
            self.find_mirrored(mirror, encoder, inputs.data.water_count, profiler);
        }
        let ops = wgpu::Operations {
            load: wgpu::LoadOp::Load,
            store: wgpu::StoreOp::Store,
        };
        let attachments = [inputs.lit, inputs.motion].map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops,
            })
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("water"),
            color_attachments: &attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: inputs.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.render("water")),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipelines.water);
        pass.set_bind_group(0, &self.bindings, &[]);
        pass.draw(0..SIDE * SIDE * 6, 0..inputs.data.water_count);
    }
}
