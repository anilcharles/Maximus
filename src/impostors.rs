//! Flat pictures of small, distant objects.
//!
//! Each mesh with its images gets pictures from all around, which also hold how far away each
//! pixel is and which way it faces, so that light and shadow still fall on them.
//! From "Octahedral Impostors" (Brucks, 2018).

use std::{cmp::Reverse, collections::HashMap, sync::Arc};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3, Vec4, vec2, vec3};
use wgpu::{BufferUsages, TextureFormat as Format, TextureUsages as Usage, TextureView};

use crate::{
    gfx::{self, view},
    mesh::Mesh,
    model::Image,
    profiler::Profiler,
    renderer::{self, FrameUniform},
    scene::{Images, Object, Scene},
    scene_data::{self, MeshRange, ObjectData, SceneData},
    virtual_textures::WANTED_FORMAT,
    visibility::{self, Visibility},
};

/// How many pictures there are in each direction. Odd, so that some look from exactly above, below
/// and the sides. Must match common.wgsl.
const SIDES: u32 = 11;
/// How wide each picture is, in pixels. Must match common.wgsl.
const TILE: u32 = 48;
/// How many times wider they are first drawn. Must match `SAMPLES` in impostor_bake.wgsl.
const SAMPLES: u32 = 4;
/// Each picture comes in this many sizes. Must match impostors.wgsl.
const LEVELS: u32 = 4;
/// Must match impostors.wgsl.
const MARGIN: f32 = 1.06;
/// The most impostors that a scene can have. Each takes about 4.5 MB.
const MOST: usize = 48;
/// A mesh with fewer triangles than this is no work to draw.
const WORTH_IT: usize = 100;
const PICTURE_FORMAT: Format = Format::Rgba8Unorm;

/// Must match `Impostor` in impostors.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ImpostorData {
    center: Vec3,
    radius: f32,
    layer: u32,
    thin: u32,
    padding: [u32; 2],
}

/// A mesh and the images on it, by their places in the scene. Everything else about a material can
/// change without new pictures.
type Look = (usize, [Option<usize>; 3], u32);

/// The look of an object, if pictures can show it.
fn look(scene: &Scene, object: &Object) -> Option<Look> {
    // A picture can't show how a character moves.
    let mut characters = scene.characters.iter();
    if characters.any(|one| one.meshes.contains(&object.mesh)) {
        return None;
    }
    let material = &scene.materials[object.material];
    let images = material.images;
    let all = [images.color, images.normal, images.surface];
    // Images that repeat every meter look different on every size of object.
    let is_same_everywhere = !scene.meshes[object.mesh].tiled || all == [None; 3];
    let changes =
        || (scene.changing_materials.iter()).any(|(changing, _)| *changing == object.material);
    let fits = material.graph == 0
        && material.emission == 0.0
        && is_same_everywhere
        && (scene.changing_materials.is_empty() || !changes());
    fits.then_some((object.mesh, all, images.cutoff.to_bits()))
}

/// What pictures show. They have to be taken again if any of it changes.
struct Subject {
    mesh: Arc<Mesh>,
    images: [Option<Arc<Image>>; 3],
    cutoff: u32,
}

impl PartialEq for Subject {
    fn eq(&self, other: &Self) -> bool {
        let same = |(a, b): (&Option<Arc<Image>>, &Option<Arc<Image>>)| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        Arc::ptr_eq(&self.mesh, &other.mesh)
            && self.cutoff == other.cutoff
            && self.images.iter().zip(&other.images).all(same)
    }
}

struct Impostor {
    subject: Subject,
    look: Look,
    layer: u32,
    /// The rows of pictures that are done.
    rows: u32,
}

impl Impostor {
    fn is_ready(&self) -> bool {
        self.rows == SIDES
    }
}

/// The pictures of all impostors, with a layer for each: colors, shapes and depths.
struct Pictures {
    layers: u32,
    textures: [wgpu::Texture; 3],
    all: [TextureView; 3],
    /// One size of one layer.
    parts: Vec<[TextureView; 3]>,
}

impl Pictures {
    fn new(device: &wgpu::Device, layers: u32) -> Self {
        let textures = ["impostor colors", "impostor shapes", "impostor depths"].map(|label| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: SIDES * TILE,
                    height: SIDES * TILE,
                    depth_or_array_layers: layers,
                },
                mip_level_count: LEVELS,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: PICTURE_FORMAT,
                usage: Usage::TEXTURE_BINDING
                    | Usage::STORAGE_BINDING
                    | Usage::COPY_SRC
                    | Usage::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        });
        let part = |index: u32| {
            textures.each_ref().map(|texture| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_mip_level: index % LEVELS,
                    mip_level_count: Some(1),
                    base_array_layer: index / LEVELS,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
        };
        Self {
            layers,
            all: textures.each_ref().map(|texture| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2Array),
                    ..Default::default()
                })
            }),
            parts: (0..layers * LEVELS).map(part).collect(),
            textures,
        }
    }

    /// The same pictures with room for more.
    fn grown(&self, device: &wgpu::Device, queue: &wgpu::Queue, layers: u32) -> Self {
        let new = Self::new(device, layers);
        let mut encoder = device.create_command_encoder(&Default::default());
        for (from, to) in self.textures.iter().zip(&new.textures) {
            for level in 0..LEVELS {
                let at = |texture| wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: level,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                };
                let side = (SIDES * TILE) >> level;
                let size = wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: self.layers,
                };
                encoder.copy_texture_to_texture(at(from), at(to), size);
            }
        }
        queue.submit([encoder.finish()]);
        new
    }

    fn part(&self, layer: u32, level: u32) -> &[TextureView; 3] {
        &self.parts[(layer * LEVELS + level) as usize]
    }
}

/// What is drawn while pictures are taken: a row of them, larger than they will be.
struct Studio {
    /// They read whole images. Pictures are too small to need more, and no tiles have to be waited for.
    pipelines: [wgpu::RenderPipeline; 3],
    targets: Vec<TextureView>,
    depth: TextureView,
    /// The camera of each picture.
    cameras: Vec<wgpu::Buffer>,
    /// Which object to draw: always the first.
    first: wgpu::Buffer,
    rows: Vec<wgpu::Buffer>,
}

struct Bindings {
    choose: wgpu::BindGroup,
    choose_seen: wgpu::BindGroup,
    draw: wgpu::BindGroup,
}

pub struct Impostors {
    choose: wgpu::ComputePipeline,
    /// Leaves out what is hidden.
    choose_seen: wgpu::ComputePipeline,
    draw: wgpu::RenderPipeline,
    take: wgpu::ComputePipeline,
    shrink: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    count: wgpu::Buffer,
    impostors: Vec<Impostor>,
    pictures: Pictures,
    /// Only while pictures are taken.
    studio: Option<Studio>,
    bindings: Option<Bindings>,
    object_count: u32,
}

/// What drawing the meshes takes.
pub struct Inputs<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub scene: &'a Scene,
    pub data: &'a SceneData,
    /// Those of the G-buffer, unless they read images in tiles.
    pub pipelines: Option<&'a [wgpu::RenderPipeline; 3]>,
    /// Without the one that asks for tiles.
    pub formats: Vec<Format>,
    pub depth_format: Format,
    pub frame_buffer: &'a wgpu::Buffer,
    pub visibility: &'a Visibility,
}

/// The direction that a picture is taken from. Must match `impostor_direction` in common.wgsl.
fn direction(number: u32) -> Vec3 {
    let place = vec2((number % SIDES) as f32, (number / SIDES) as f32);
    let p = place / (SIDES - 1) as f32 * 2.0 - Vec2::ONE;
    let y = 1.0 - p.x.abs() - p.y.abs();
    let fold = (-y).max(0.0);
    let side = |p: f32| if p >= 0.0 { p - fold } else { p + fold };
    vec3(side(p.x), y, side(p.y)).normalize()
}

/// Right and up in that picture. Must match `impostor_axes` in common.wgsl.
fn axes(direction: Vec3) -> [Vec3; 2] {
    let up = if direction.y.abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    let right = up.cross(direction).normalize();
    [right, direction.cross(right)]
}

/// A camera without perspective, that sees a ball with a radius of 1.
fn camera(number: u32) -> FrameUniform {
    let direction = direction(number);
    let [right, up] = axes(direction);
    // 1 is close and 0 is far away, as everywhere.
    let rows = Mat4::from_cols(
        (right / MARGIN).extend(0.0),
        (up / MARGIN).extend(0.0),
        (direction * 0.5 / MARGIN).extend(0.5),
        Vec4::W,
    );
    let view_projection = rows.transpose();
    let size = (TILE * SAMPLES) as f32;
    FrameUniform::plain(view_projection, direction * 100.0, size)
}

impl Studio {
    fn new(inputs: &Inputs) -> Self {
        let device = inputs.device;
        let size = (SIDES * TILE * SAMPLES, TILE * SAMPLES);
        let texture = |format| {
            let usage = Usage::RENDER_ATTACHMENT;
            gfx::texture(device, "impostor studio", size, format, usage)
        };
        let uniform = |label, data: &[u8]| gfx::buffer(device, label, data, BufferUsages::UNIFORM);
        Self {
            pipelines: (inputs.pipelines).map_or_else(
                || renderer::create_gbuffer_pipelines(device, &inputs.scene.graphs, false),
                Clone::clone,
            ),
            targets: inputs
                .formats
                .iter()
                .map(|format| texture(*format))
                .collect(),
            depth: texture(inputs.depth_format),
            cameras: (0..SIDES * SIDES)
                .map(|number| uniform("impostor camera", bytemuck::bytes_of(&camera(number))))
                .collect(),
            first: gfx::buffer(device, "first object", &[0u32], BufferUsages::STORAGE),
            rows: (0..SIDES)
                .map(|row| uniform("impostor row", bytemuck::bytes_of(&[row, 0, 0, 0])))
                .collect(),
        }
    }
}

/// The looks that are worth it, with those that save the most first.
fn looks(scene: &Scene) -> Vec<Look> {
    let mut counts: HashMap<Look, usize> = HashMap::new();
    for look in scene
        .objects
        .iter()
        .filter_map(|object| look(scene, object))
    {
        *counts.entry(look).or_default() += 1;
    }
    let mut worth_it: Vec<_> = (counts.into_iter())
        .filter_map(|(look, count)| {
            let triangles = triangles_when_small(&scene.meshes[look.0]);
            (triangles >= WORTH_IT).then_some((Reverse(triangles * count), look))
        })
        .collect();
    worth_it.sort();
    worth_it.truncate(MOST);
    worth_it.into_iter().map(|(_, look)| look).collect()
}

fn subject(scene: &Scene, (mesh, images, cutoff): Look) -> Subject {
    Subject {
        mesh: scene.meshes[mesh].clone(),
        images: images.map(|image| scene.images.get(image?).cloned()),
        cutoff,
    }
}

/// How many triangles are left of a mesh where its impostor would start.
fn triangles_when_small(mesh: &Mesh) -> usize {
    let allowed = mesh.bounds().1 / TILE as f32;
    let simple = mesh.lods.iter().rev().find(|lod| lod.error <= allowed);
    simple.map_or(&mesh.indices, |lod| &lod.indices).len() / 3
}

/// A version of a mesh that is this far from the full one looks the same in the pictures.
fn shown_error(mesh: &MeshRange) -> f32 {
    mesh.radius / (2 * TILE) as f32
}

impl Impostors {
    pub fn new(inputs: &Inputs) -> Self {
        let device = inputs.device;
        let source = source(inputs);
        let module = gfx::shader(device, "impostors", &source);
        let bake = include_str!("shaders/impostor_bake.wgsl");
        let bake = gfx::shader(device, "impostor pictures", bake);
        let mut impostors = Self {
            choose: gfx::compute_pipeline(device, "choose impostors", &module, "choose"),
            choose_seen: gfx::compute_pipeline(device, "choose impostors", &module, "choose_seen"),
            draw: draw_pipeline(inputs, &module),
            take: gfx::compute_pipeline(device, "take pictures", &bake, "take"),
            shrink: gfx::compute_pipeline(device, "shrink pictures", &bake, "shrink"),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("impostors"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            }),
            count: gfx::buffer(
                device,
                "impostor count",
                &[[4u32, 0, 0, 0]],
                BufferUsages::STORAGE
                    | BufferUsages::INDIRECT
                    | BufferUsages::COPY_DST
                    | BufferUsages::COPY_SRC,
            ),
            impostors: Vec::new(),
            pictures: Pictures::new(device, 1),
            studio: None,
            bindings: None,
            object_count: 0,
        };
        impostors.scene_changed(inputs);
        impostors
    }

    /// Call when materials have other shaders.
    pub fn shaders_changed(&mut self) {
        self.studio = None;
    }

    /// Call when the G-buffer has another format.
    pub fn replace_pipelines(&mut self, inputs: &Inputs) {
        let source = source(inputs);
        let module = gfx::shader(inputs.device, "impostors", &source);
        self.draw = draw_pipeline(inputs, &module);
        self.studio = None;
    }

    /// Call after every edit. Pictures of what didn't change are kept.
    pub fn scene_changed(&mut self, inputs: &Inputs) {
        let looks = looks(inputs.scene);
        let mut old = std::mem::take(&mut self.impostors);
        if looks.len() > self.pictures.layers as usize {
            let layers = looks.len() as u32;
            self.pictures = self.pictures.grown(inputs.device, inputs.queue, layers);
        }
        let mut new = Vec::new();
        let mut taken = vec![false; self.pictures.layers as usize];
        for look in looks {
            let subject = subject(inputs.scene, look);
            let known = old.iter().position(|known| known.subject == subject);
            let known = known.map(|place| old.swap_remove(place));
            let (layer, rows) = known.map_or((u32::MAX, 0), |known| (known.layer, known.rows));
            if let Some(taken) = taken.get_mut(layer as usize) {
                *taken = true;
            }
            new.push(Impostor {
                subject,
                look,
                layer,
                rows,
            });
        }
        let mut free = (0..self.pictures.layers).filter(|layer| !taken[*layer as usize]);
        for impostor in new.iter_mut().filter(|new| new.layer == u32::MAX) {
            impostor.layer = free.next().expect("a layer for each");
        }
        self.impostors = new;
        self.bind(inputs);
        self.name_stand_ins(inputs);
    }

    fn bind(&mut self, inputs: &Inputs) {
        let Inputs { device, data, .. } = *inputs;
        let known: Vec<_> = (self.impostors.iter())
            .map(|impostor| {
                let mesh = &data.meshes[impostor.look.0];
                let two_sided = impostor.subject.mesh.two_sided;
                ImpostorData {
                    center: mesh.center,
                    radius: mesh.radius,
                    layer: impostor.layer,
                    thin: u32::from(two_sided || impostor.subject.cutoff != 0),
                    padding: [0; 2],
                }
            })
            .collect();
        let known = gfx::buffer(device, "impostors", &known, BufferUsages::STORAGE);
        let chosen = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("chosen impostors"),
            size: u64::from(data.object_count.max(1)) * 4,
            usage: BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        self.object_count = data.object_count;
        let [colors, shapes, depths] = &self.pictures.all;
        let shared = [
            (0, inputs.frame_buffer.as_entire_binding()),
            (1, data.objects.as_entire_binding()),
            (3, known.as_entire_binding()),
            (4, data.stand_ins.as_entire_binding()),
        ];
        let choose = [
            (5, inputs.visibility.view(visibility::CAMERA)),
            (6, self.count.as_entire_binding()),
            (7, chosen.as_entire_binding()),
        ];
        let draw = [
            (2, data.materials.as_entire_binding()),
            (8, chosen.as_entire_binding()),
            (9, view(colors)),
            (10, view(shapes)),
            (11, view(depths)),
            (12, wgpu::BindingResource::Sampler(&self.sampler)),
        ];
        self.bindings = Some(Bindings {
            choose: gfx::bind(
                device,
                &self.choose.get_bind_group_layout(0),
                &[&shared[..], &choose].concat(),
            ),
            choose_seen: gfx::bind(
                device,
                &self.choose_seen.get_bind_group_layout(0),
                &[&shared[..], &choose].concat(),
            ),
            draw: gfx::bind(
                device,
                &self.draw.get_bind_group_layout(0),
                &[&shared[..], &draw].concat(),
            ),
        });
    }

    /// Tells the graphics card which objects have finished pictures.
    fn name_stand_ins(&self, inputs: &Inputs) {
        let ready: HashMap<_, _> = (self.impostors.iter().zip(1u32..))
            .filter(|(impostor, _)| impostor.is_ready())
            .map(|(impostor, number)| (impostor.look, number))
            .collect();
        let objects = &inputs.scene.objects;
        // Most objects look like the one before, and there can be a million of them.
        let mut known = (None, 0);
        let stand_ins: Vec<u32> = (objects.iter())
            .map(|object| {
                let kind = Some((object.mesh, object.material));
                if known.0 != kind {
                    let number = look(inputs.scene, object).and_then(|look| ready.get(&look));
                    known = (kind, number.copied().unwrap_or(0));
                }
                known.1
            })
            .collect();
        let bytes = bytemuck::cast_slice(&stand_ins);
        inputs.queue.write_buffer(&inputs.data.stand_ins, 0, bytes);
    }

    /// Takes the next few pictures, or all that are missing.
    pub fn take_pictures(&mut self, inputs: &Inputs, all: bool) {
        let is_next = |impostor: &Impostor| {
            let mesh = &inputs.data.meshes[impostor.look.0];
            // While only simpler versions are there, they may not do.
            let does = mesh.finest == 0 || mesh.lods[mesh.finest].1 <= shown_error(mesh);
            !impostor.is_ready() && does
        };
        while let Some(place) = self.impostors.iter().position(is_next) {
            self.take_row(inputs, place);
            self.impostors[place].rows += 1;
            if self.impostors[place].is_ready() {
                self.name_stand_ins(inputs);
                if all {
                    // Without this, many large meshes could ask for too much at once.
                    let _ = (inputs.device).poll(wgpu::PollType::wait_indefinitely());
                }
            }
            if !all {
                return;
            }
        }
        self.studio = None;
    }

    fn take_row(&mut self, inputs: &Inputs, place: usize) {
        let Inputs { device, data, .. } = *inputs;
        let studio = (self.studio).get_or_insert_with(|| Studio::new(inputs));
        let impostor = &self.impostors[place];
        let mesh = &data.meshes[impostor.look.0];
        let into_ball = Mat4::from_scale(Vec3::splat(1.0 / mesh.radius.max(1e-6)))
            * Mat4::from_translation(-mesh.center);
        let object = [ObjectData::new(into_ball, 0)];
        let object = gfx::buffer(device, "impostor object", &object, BufferUsages::STORAGE);
        let (_, [color, normal, surface], cutoff) = impostor.look;
        let images = Images {
            color,
            normal,
            surface,
            cutoff: f32::from_bits(cutoff),
        };
        let material = scene_data::plain_images(device, images);
        let kind = match (cutoff != 0, impostor.subject.mesh.two_sided) {
            (true, _) => 2,
            (false, two_sided) => usize::from(two_sided),
        };
        let pipeline = &studio.pipelines[kind];
        let allowed = shown_error(mesh);
        let lod = (mesh.lods.iter().rev()).find(|(_, error)| *error <= allowed);
        let (indices, _) = lod.unwrap_or(&mesh.lods[0]);

        let mut encoder = device.create_command_encoder(&Default::default());
        let attachments: Vec<_> = (studio.targets.iter())
            .map(|view| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("impostor pictures"),
            color_attachments: &attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &studio.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_vertex_buffer(0, data.vertices.slice(..));
        pass.set_index_buffer(data.indices.slice(..), wgpu::IndexFormat::Uint32);
        let size = (TILE * SAMPLES) as f32;
        for column in 0..SIDES {
            let camera = &studio.cameras[(impostor.rows * SIDES + column) as usize];
            let bindings = gfx::bind(
                device,
                &pipeline.get_bind_group_layout(0),
                &[
                    (0, camera.as_entire_binding()),
                    (1, object.as_entire_binding()),
                    (2, material.as_entire_binding()),
                    (3, studio.first.as_entire_binding()),
                    (4, data.uvs.as_entire_binding()),
                    (5, view(&data.colors)),
                    (6, view(&data.values)),
                    (7, wgpu::BindingResource::Sampler(&data.image_sampler)),
                    (9, data.vertices.as_entire_binding()),
                    (8, data.parameters.as_entire_binding()),
                ],
            );
            pass.set_bind_group(0, &bindings, &[]);
            pass.set_viewport(column as f32 * size, 0.0, size, size, 0.0, 1.0);
            pass.draw_indexed(indices.clone(), mesh.vertices.start as i32, 0..1);
        }
        drop(pass);

        let store = |level: u32| {
            let [colors, shapes, depths] = self.pictures.part(impostor.layer, level);
            [(4, view(colors)), (5, view(shapes)), (6, view(depths))]
        };
        let mut read = vec![
            (1, view(&studio.targets[0])),
            (2, view(&studio.targets[1])),
            (3, view(&studio.depth)),
            (7, studio.rows[impostor.rows as usize].as_entire_binding()),
        ];
        read.extend(store(0));
        let bindings = gfx::bind(device, &self.take.get_bind_group_layout(0), &read);
        let name = "impostor pictures";
        let size = (SIDES * TILE, TILE);
        gfx::compute(&mut encoder, &mut None, name, &self.take, &bindings, size);
        if impostor.rows + 1 == SIDES {
            for level in 1..LEVELS {
                let [colors, shapes, depths] = self.pictures.part(impostor.layer, level - 1);
                let mut used = vec![(8, view(colors)), (9, view(shapes)), (10, view(depths))];
                used.extend(store(level));
                let bindings = gfx::bind(device, &self.shrink.get_bind_group_layout(0), &used);
                let side = (SIDES * TILE) >> level;
                let size = (side, side);
                gfx::compute(&mut encoder, &mut None, name, &self.shrink, &bindings, size);
            }
        }
        inputs.queue.submit([encoder.finish()]);
    }

    /// Finds the objects that are drawn as impostors in this frame. With the `pyramid` of
    /// occlusion.rs, only those that aren't behind what is drawn so far.
    pub fn choose(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pyramid: Option<&TextureView>,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let Some(bindings) = &self.bindings else {
            return;
        };
        queue.write_buffer(&self.count, 0, bytemuck::bytes_of(&[4u32, 0, 0, 0]));
        let name = "choose impostors";
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(name),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.compute(name)),
        });
        if let Some(pyramid) = pyramid {
            let layout = self.choose_seen.get_bind_group_layout(1);
            let pyramid = gfx::bind(device, &layout, &[(0, view(pyramid))]);
            pass.set_pipeline(&self.choose_seen);
            pass.set_bind_group(0, &bindings.choose_seen, &[]);
            pass.set_bind_group(1, &pyramid, &[]);
        } else {
            pass.set_pipeline(&self.choose);
            pass.set_bind_group(0, &bindings.choose, &[]);
        }
        pass.dispatch_workgroups(self.object_count.div_ceil(64), 1, 1);
    }

    /// Draws them into the G-buffer.
    pub fn draw(&self, pass: &mut wgpu::RenderPass) {
        if let Some(bindings) = &self.bindings {
            pass.set_pipeline(&self.draw);
            pass.set_bind_group(0, &bindings.draw, &[]);
            pass.draw_indirect(&self.count, 0);
        }
    }

    /// How many impostors the last frame drew.
    #[cfg(test)]
    pub fn count(&self, gpu: &crate::gpu::Gpu) -> u32 {
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.count, 0, &readback, 0, 16);
        gpu.queue.submit([encoder.finish()]);
        let numbers: Vec<u32> = bytemuck::pod_collect_to_vec(&gpu.read_buffer(&readback).unwrap());
        numbers[1]
    }
}

fn source(inputs: &Inputs) -> String {
    let source = include_str!("shaders/impostors.wgsl");
    let mut source = renderer::with_extra(&inputs.scene.graphs, source);
    if inputs.data.has_tiles() {
        source = source.replace("//#tiles ", "");
    }
    source
}

fn draw_pipeline(inputs: &Inputs, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
    let tiles = inputs.data.has_tiles().then_some(&WANTED_FORMAT);
    let targets: Vec<_> = (inputs.formats.iter().chain(tiles))
        .map(|format| Some((*format).into()))
        .collect();
    (inputs.device).create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("impostors"),
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: inputs.depth_format,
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
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_taken_from_all_around() {
        for number in 0..500 {
            let wanted = crate::random::Random::new(number).direction();
            let closest = (0..SIDES * SIDES)
                .map(|number| direction(number).dot(wanted))
                .fold(-1.0, f32::max);
            assert!(closest > 20f32.to_radians().cos(), "{wanted}");
        }
        for number in 0..SIDES * SIDES {
            let [right, up] = axes(direction(number));
            let toward = right.cross(up).dot(direction(number));
            assert!((toward - 1.0).abs() < 1e-5);
        }
    }
}
