//! See-through objects, drawn on the lit picture one after another. See glass.wgsl.

use glam::{Mat4, Vec3, Vec4};
use wgpu::{TextureFormat as Format, TextureUsages as Usage, TextureView};

use crate::{
    gfx::{self, view},
    materials::Graphs,
    mesh::Vertex,
    probes,
    profiler::Profiler,
    renderer::{DEPTH_FORMAT, HDR_FORMAT, MOTION_FORMAT, with_extra},
    scene::Scene,
    scene_data::SceneData,
    virtual_textures::WANTED_FORMAT,
};

/// Each group sees what the groups before it drew. Copying the picture for that takes time, so
/// everything that is further away than the last ones is in one group.
const MOST_GROUPS: usize = 8;

/// The box around a mesh. Must match `MeshBox` in glass.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct MeshBox {
    center: Vec4,
    /// From the center to the sides. All 0 if the mesh has no inside.
    sides: Vec4,
}

#[derive(Clone)]
pub struct Pipelines {
    /// For the sides of objects that face away, and for those that face the camera.
    lit: [wgpu::RenderPipeline; 2],
    /// Only says where they are, in the G-buffer.
    surfaces: wgpu::RenderPipeline,
}

pub struct Glass {
    pipelines: Pipelines,
    /// For both places, and for the back and the front.
    bindings: [[wgpu::BindGroup; 2]; 2],
    surface_bindings: wgpu::BindGroup,
    /// Copies of the picture and its depths without what is drawn next.
    below: TextureView,
    depth_below: TextureView,
    /// If the G-buffer also has a texture for the tiles that it asks for.
    pub has_tiles: bool,
}

pub struct Inputs<'a> {
    pub scene: &'a Scene,
    pub data: &'a SceneData,
    pub frame_buffer: &'a wgpu::Buffer,
    pub views: wgpu::BindingResource<'a>,
    pub shadow_map: &'a TextureView,
    pub shadow_sampler: &'a wgpu::Sampler,
    pub linear_sampler: &'a wgpu::Sampler,
    pub environment: &'a TextureView,
    pub environment_sampler: &'a wgpu::Sampler,
    pub cloud_noise: &'a crate::air::CloudNoise,
    pub reflection_table: &'a TextureView,
    pub clusters: &'a wgpu::Buffer,
    pub probes: &'a probes::Textures,
    /// How air.wgsl added up the fog, or any other texture without `volumetrics`.
    pub fog: &'a TextureView,
    /// The finished picture, or the one without fog for what is under water.
    pub lit: &'a TextureView,
    pub depth: &'a TextureView,
    pub motion: &'a TextureView,
}

/// One side of an object.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pane {
    object: usize,
    is_front: bool,
}

/// `formats` are those of the G-buffer.
pub fn create_pipelines(device: &wgpu::Device, graphs: &Graphs, formats: &[Format]) -> Pipelines {
    // With virtual texturing, it still reads whole images, which are small then.
    let source = with_extra(graphs, include_str!("shaders/glass.wgsl"));
    let module = gfx::shader_with(device, "glass", &graphs.shader_code(), &source);
    let create = |cull_mode, entry_point, targets: &[Option<wgpu::ColorTargetState>]| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("glass"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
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
                module: &module,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                targets,
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let lit = [Some(HDR_FORMAT.into()), Some(MOTION_FORMAT.into())];
    let surfaces: Vec<_> = formats
        .iter()
        .map(|&format| {
            let mut target = wgpu::ColorTargetState::from(format);
            if format == WANTED_FORMAT {
                // It asks for no tiles.
                target.write_mask = wgpu::ColorWrites::empty();
            }
            Some(target)
        })
        .collect();
    Pipelines {
        lit: [wgpu::Face::Front, wgpu::Face::Back]
            .map(|left_out| create(Some(left_out), "fs_main", &lit)),
        surfaces: create(None, "fs_surface", &surfaces),
    }
}

/// Which mesh each see-through object has. `Glass` has to be made anew if that changes.
pub fn meshes(scene: &Scene) -> impl Iterator<Item = usize> {
    let objects = &scene.objects[scene.solid_count()..];
    objects.iter().map(|object| object.mesh)
}

/// The boxes of the meshes that are see-through somewhere.
fn boxes(scene: &Scene) -> Vec<MeshBox> {
    let nothing = MeshBox {
        center: Vec4::ZERO,
        sides: Vec4::ZERO,
    };
    let mut boxes = vec![nothing; scene.meshes.len()];
    let mut last = None;
    // In order of mesh.
    for index in meshes(scene) {
        let mesh = &scene.meshes[index];
        if last.replace(index) == Some(index) || mesh.two_sided {
            continue;
        }
        let points = || mesh.vertices.iter().map(|v| Vec3::from(v.position));
        let low = points().fold(Vec3::INFINITY, Vec3::min);
        let high = points().fold(Vec3::NEG_INFINITY, Vec3::max);
        if low.is_finite() && high.is_finite() {
            boxes[index] = MeshBox {
                center: ((low + high) / 2.0).extend(0.0),
                sides: ((high - low) / 2.0).extend(0.0),
            };
        }
    }
    boxes
}

/// From where it is seen.
pub struct View {
    pub position: Vec3,
    /// From the world to the camera.
    pub view: Mat4,
    /// How far the edges of the picture are at most from where the film faces, at a distance of 1.
    pub slopes: [f32; 2],
    pub time: f32,
}

/// Water is drawn in between, because it hides everything that is behind it from what comes later.
#[derive(Clone, Copy, PartialEq)]
pub enum Place {
    BehindWater,
    BeforeWater,
}

/// On which side of all water something is, by its center.
fn place_of(scene: &Scene, camera: &View, center: Vec3) -> Place {
    let is_behind = scene.waters.iter().any(|water| {
        // Water is a square with sides of length 1, and level.
        let around = water.transform_at(camera.time).inverse();
        let [own, seen] = [center, camera.position].map(|place| around.transform_point3(place));
        // Where the line between both goes through it.
        let crossing = own.lerp(seen, own.y / (own.y - seen.y));
        own.y * seen.y < 0.0 && crossing.x.abs() < 0.5 && crossing.z.abs() < 0.5
    });
    if is_behind {
        Place::BehindWater
    } else {
        Place::BeforeWater
    }
}

/// What the camera can see in one of both places, the furthest first.
fn panes(scene: &Scene, data: &SceneData, camera: &View, place: Place) -> Vec<Pane> {
    let View {
        view, slopes, time, ..
    } = *camera;
    let mut found = Vec::new();
    for (index, object) in scene.objects.iter().enumerate().skip(scene.solid_count()) {
        let mesh = &data.meshes[object.mesh];
        let transform = object.transform_at(time);
        let center = transform.transform_point3(mesh.center);
        if place_of(scene, camera, center) != place {
            continue;
        }
        let center = view.transform_point3(center);
        let axes = [transform.x_axis, transform.y_axis, transform.z_axis];
        let scale = axes.map(|axis| axis.truncate().length());
        // Some more for what the wind bends.
        let radius = mesh.radius * scale.into_iter().fold(0.0, f32::max) * (1.0 + object.sway);
        let distance = -center.z;
        let outside = |across: f32, slope: f32| {
            across.abs() > distance * slope + radius * (1.0 + slope * slope).sqrt()
        };
        if distance < -radius || outside(center.x, slopes[0]) || outside(center.y, slopes[1]) {
            continue;
        }
        let two_sided =
            scene.meshes[object.mesh].two_sided || scene.materials[object.material].two_sided;
        found.push((center.length(), index, two_sided));
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let sides = |(_, object, two_sided): (f32, usize, bool)| {
        let behind = two_sided.then_some(false);
        (behind.into_iter().chain([true])).map(move |is_front| Pane { object, is_front })
    };
    found.into_iter().flat_map(sides).collect()
}

/// Where each group of panes starts and ends.
fn groups(count: usize) -> Vec<std::ops::Range<usize>> {
    let first = (count + 1).saturating_sub(MOST_GROUPS).min(count);
    let mut groups = Vec::new();
    if first > 0 {
        groups.push(0..first);
    }
    groups.extend((first..count).map(|index| index..index + 1));
    groups
}

fn copy_of(device: &wgpu::Device, label: &str, texture: &TextureView) -> TextureView {
    let texture = texture.texture();
    let size = (texture.width(), texture.height());
    gfx::texture(device, label, size, texture.format(), Usage::COPY_DST)
}

fn set_buffers(pass: &mut wgpu::RenderPass, data: &SceneData) {
    pass.set_vertex_buffer(0, data.vertices.slice(..));
    pass.set_index_buffer(data.indices.slice(..), wgpu::IndexFormat::Uint32);
}

fn draw_object(pass: &mut wgpu::RenderPass, scene: &Scene, data: &SceneData, index: usize) {
    let mesh = &data.meshes[scene.objects[index].mesh];
    let (indices, _) = mesh.lods[0].clone();
    let instance = index as u32;
    pass.draw_indexed(indices, mesh.vertices.start as i32, instance..instance + 1);
}

impl Glass {
    /// Puts all of them in the G-buffer, for path tracing.
    pub fn draw_surfaces(&self, pass: &mut wgpu::RenderPass, scene: &Scene, data: &SceneData) {
        pass.set_pipeline(&self.pipelines.surfaces);
        pass.set_bind_group(0, &self.surface_bindings, &[]);
        set_buffers(pass, data);
        for index in scene.solid_count()..scene.objects.len() {
            draw_object(pass, scene, data, index);
        }
    }

    pub fn new(device: &wgpu::Device, pipelines: Pipelines, inputs: &Inputs) -> Self {
        let below = copy_of(device, "below glass", inputs.lit);
        let depth_below = copy_of(device, "depth below glass", inputs.depth);
        let boxes = boxes(inputs.scene);
        let boxes = gfx::buffer(
            device,
            "boxes of glass",
            &boxes,
            wgpu::BufferUsages::STORAGE,
        );
        let (data, probes) = (inputs.data, inputs.probes);
        let sampler = wgpu::BindingResource::Sampler;
        let resources = [
            (0, inputs.frame_buffer.as_entire_binding()),
            (1, data.objects.as_entire_binding()),
            (2, data.materials.as_entire_binding()),
            (3, data.parameters.as_entire_binding()),
            (4, data.uvs.as_entire_binding()),
            (5, view(&data.colors)),
            (6, view(&data.values)),
            (7, sampler(&data.image_sampler)),
            (8, view(&below)),
            (9, view(&depth_below)),
            (10, sampler(inputs.linear_sampler)),
            (11, inputs.views.clone()),
            (12, view(inputs.shadow_map)),
            (13, view(&probes.light)),
            (14, view(&probes.distance)),
            (15, probes.states.as_entire_binding()),
            (16, sampler(inputs.linear_sampler)),
            (17, sampler(inputs.shadow_sampler)),
            (18, data.lights.as_entire_binding()),
            (19, view(inputs.reflection_table)),
            (20, view(inputs.environment)),
            (21, sampler(inputs.environment_sampler)),
            (22, inputs.clusters.as_entire_binding()),
            (23, boxes.as_entire_binding()),
            (24, view(&inputs.cloud_noise.texture)),
            (25, sampler(&inputs.cloud_noise.sampler)),
            (26, data.vertices.as_entire_binding()),
        ];
        // What is behind water gets its fog later, with the water.
        let no_fog = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("no fog"),
            size: Default::default(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let no_fog = no_fog.create_view(&Default::default());
        let bindings = [&no_fog, inputs.fog].map(|fog| {
            let resources = [&resources[..], &[(27, view(fog))]].concat();
            (pipelines.lit)
                .each_ref()
                .map(|pipeline| gfx::bind(device, &pipeline.get_bind_group_layout(0), &resources))
        });
        let surface_bindings = gfx::bind(
            device,
            &pipelines.surfaces.get_bind_group_layout(0),
            &[
                (0, inputs.frame_buffer.as_entire_binding()),
                (1, data.objects.as_entire_binding()),
                (4, data.uvs.as_entire_binding()),
                (26, data.vertices.as_entire_binding()),
            ],
        );
        Self {
            pipelines,
            bindings,
            surface_bindings,
            below,
            depth_below,
            has_tiles: data.has_tiles(),
        }
    }

    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &Inputs,
        camera: &View,
        place: Place,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let panes = panes(inputs.scene, inputs.data, camera, place);
        let groups = groups(panes.len());
        let count = groups.len();
        let name = match place {
            Place::BehindWater => "glass behind water",
            Place::BeforeWater => "glass",
        };
        for (number, group) in groups.into_iter().enumerate() {
            for (from, to) in [(inputs.lit, &self.below), (inputs.depth, &self.depth_below)] {
                let (from, to) = (from.texture(), to.texture());
                let (source, target) = (from.as_image_copy(), to.as_image_copy());
                encoder.copy_texture_to_texture(source, target, from.size());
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
            let (is_first, is_last) = (number == 0, number + 1 == count);
            let timed = profiler.as_mut();
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("glass"),
                color_attachments: &attachments,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: inputs.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: timed
                    .and_then(|profiler| profiler.render_part(name, is_first, is_last)),
                ..Default::default()
            });
            let data = inputs.data;
            set_buffers(&mut pass, data);
            for pane in &panes[group] {
                let side = usize::from(pane.is_front);
                pass.set_pipeline(&self.pipelines.lit[side]);
                pass.set_bind_group(0, &self.bindings[place as usize][side], &[]);
                draw_object(&mut pass, inputs.scene, data, pane.object);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_nearest_have_a_group_of_their_own() {
        assert!(groups(0).is_empty());
        assert_eq!(groups(2), [0..1, 1..2]);
        assert_eq!(groups(MOST_GROUPS).len(), MOST_GROUPS);
        let many = groups(20);
        assert_eq!(many.len(), MOST_GROUPS);
        assert_eq!(many[0], 0..13);
        assert_eq!(many[7], 19..20);
    }
}
