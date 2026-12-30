//! A scene's data on the graphics card.

use std::{ops::Range, sync::Arc};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use wgpu::BufferUsages as Usage;

use crate::{
    gfx,
    mesh::Mesh,
    model::Image,
    scene::{Images, Material, Scene},
    simulation::{Instance, Lamp, Snapshot},
};

/// Must match `Object` in common.wgsl. The transforms are stored as rows.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ObjectData {
    model: [Vec4; 3],
    previous_model: [Vec4; 3],
    material: u32,
    mesh: u32,
    padding: [u32; 2],
}

/// Must match `Material` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MaterialData {
    color: [f32; 3],
    roughness: f32,
    metallic: f32,
    emission: f32,
    images: [u32; 2],
}

/// Must match `Light` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct LightData {
    position: [f32; 3],
    range: f32,
    color: [f32; 3],
    padding: f32,
}

/// Where a mesh is in the shared buffers.
pub struct MeshRange {
    /// The full mesh first, then its simpler versions, with how far each is from the full one.
    pub lods: Vec<(Range<u32>, f32)>,
    pub vertices: Range<u32>,
    pub cutout: bool,
    pub two_sided: bool,
    /// A ball around the mesh.
    pub center: Vec3,
    pub radius: f32,
}

/// Neighbouring objects with the same mesh, which are drawn together.
pub struct Batch {
    pub mesh: usize,
    pub objects: Range<u32>,
    pub two_sided: bool,
    pub cutout: bool,
}

/// What `SceneData::edit` had to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edit {
    /// All buffers stay the same ones.
    Kept,
    /// Something was added or removed, or has another mesh. `objects`, `materials` and `lights`
    /// can be new buffers, so whatever was bound to them has to be bound again.
    Replaced,
}

pub struct SceneData {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    /// Where each vertex is on the images of its material.
    pub uvs: wgpu::Buffer,
    /// Every image, read as colors and as plain numbers.
    pub colors: wgpu::TextureView,
    pub values: wgpu::TextureView,
    pub image_sampler: wgpu::Sampler,
    pub objects: wgpu::Buffer,
    pub materials: wgpu::Buffer,
    pub lights: wgpu::Buffer,
    pub meshes: Vec<MeshRange>,
    pub batches: Vec<Batch>,
    pub object_count: u32,
    pub light_count: u32,
    material_count: usize,
    /// What `vertices` and `indices`, and the images, were made from.
    sources: Vec<Arc<Mesh>>,
    image_sources: Vec<Arc<Image>>,
    seen: Option<Seen>,
    /// A copy of `objects`, so that everything that changed can be sent at once.
    object_copy: Vec<ObjectData>,
    /// The objects whose previous place is not where they are.
    moved: Vec<usize>,
}

/// The first three rows of a transform. The fourth is always 0, 0, 0, 1.
pub fn rows(transform: Mat4) -> [Vec4; 3] {
    [transform.row(0), transform.row(1), transform.row(2)]
}

impl ObjectData {
    fn new(instance: &Instance, previous: Mat4) -> Self {
        Self {
            model: rows(instance.model),
            previous_model: rows(previous),
            material: instance.material as u32,
            mesh: instance.mesh as u32,
            padding: [0; 2],
        }
    }
}

fn lamp_data(lamps: &[Lamp]) -> Vec<LightData> {
    lamps
        .iter()
        .map(|lamp| LightData {
            position: lamp.position.to_array(),
            range: lamp.range,
            color: lamp.color.to_array(),
            padding: 0.0,
        })
        .collect()
}

fn image_numbers(images: &Images) -> [u32; 2] {
    let number = |image: Option<usize>| image.map_or(0, |image| image as u32 + 1);
    let cutoff = (images.cutoff.clamp(0.0, 1.0) * 255.0) as u32;
    [
        number(images.color) | number(images.normal) << 16,
        number(images.surface) | cutoff << 16,
    ]
}

fn material_data(materials: &[Material]) -> Vec<MaterialData> {
    materials
        .iter()
        .map(|material| MaterialData {
            color: material.color.to_array(),
            roughness: material.roughness,
            metallic: material.metallic,
            emission: material.emission,
            images: image_numbers(&material.images),
        })
        .collect()
}

fn batches(meshes: &[MeshRange], objects: &[Instance]) -> Vec<Batch> {
    let mut batches = Vec::new();
    for group in objects.chunk_by(|a, b| a.mesh == b.mesh) {
        let first = batches.last().map_or(0, |batch: &Batch| batch.objects.end);
        let mesh = &meshes[group[0].mesh];
        batches.push(Batch {
            mesh: group[0].mesh,
            objects: first..first + group.len() as u32,
            two_sided: mesh.two_sided,
            cutout: mesh.cutout,
        });
    }
    batches
}

/// Which snapshot the buffers show.
#[derive(Clone, Copy)]
struct Seen {
    id: u64,
    step: u64,
    layout_step: u64,
}

/// What `SceneData::update` had to do.
#[derive(Clone, Copy, Default)]
pub struct Updated {
    /// There are other objects, or they are in another order.
    pub layout: bool,
    /// `objects`, `materials` or `lights` are new buffers, so whatever was bound to them has to be
    /// bound again.
    pub buffers: bool,
}

impl SceneData {
    /// With the meshes and images of a scene, but nothing that is placed yet: see `update`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene) -> Self {
        let mut vertices = Vec::new();
        let mut uvs: Vec<[f32; 2]> = Vec::new();
        let mut indices = Vec::new();
        let mut meshes = Vec::new();
        for mesh in &scene.meshes {
            let first_vertex = vertices.len() as u32;
            vertices.extend_from_slice(&mesh.vertices);
            uvs.extend_from_slice(&mesh.uvs);
            uvs.resize(vertices.len(), [0.0; 2]);
            let mut add = |new: &[u32], error| {
                let first = indices.len() as u32;
                indices.extend_from_slice(new);
                (first..indices.len() as u32, error)
            };
            let mut lods = vec![add(&mesh.indices, 0.0)];
            lods.extend(mesh.lods.iter().map(|lod| add(&lod.indices, lod.error)));
            let (center, radius) = mesh.bounds();
            meshes.push(MeshRange {
                center,
                radius,
                lods,
                vertices: first_vertex..vertices.len() as u32,
                cutout: mesh.cutout,
                two_sided: mesh.two_sided,
            });
        }

        let mut geometry = Usage::STORAGE;
        if device
            .features()
            .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
        {
            geometry |= Usage::BLAS_INPUT;
        }
        let [colors, values] = upload_images(device, queue, &scene.images);
        let empty = |label, size| changing_buffer(device, label, size);
        Self {
            vertices: gfx::buffer(device, "vertices", &vertices, geometry | Usage::VERTEX),
            indices: gfx::buffer(device, "indices", &indices, geometry | Usage::INDEX),
            uvs: gfx::buffer(device, "uvs", &uvs, Usage::STORAGE),
            colors,
            values,
            image_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("images"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: 8,
                ..Default::default()
            }),
            objects: empty("objects", size_of::<ObjectData>()),
            materials: empty("materials", size_of::<MaterialData>()),
            lights: empty("lights", size_of::<LightData>()),
            meshes,
            batches: Vec::new(),
            object_count: 0,
            light_count: 0,
            material_count: 0,
            sources: scene.meshes.clone(),
            image_sources: scene.images.clone(),
            seen: None,
            object_copy: Vec::new(),
            moved: Vec::new(),
        }
    }

    /// True if the scene is made of the meshes that are already here.
    pub fn has_meshes_of(&self, scene: &Scene) -> bool {
        self.sources.len() == scene.meshes.len()
            && (self.sources.iter().zip(&scene.meshes)).all(|(a, b)| Arc::ptr_eq(a, b))
            && self.image_sources.len() == scene.images.len()
            && (self.image_sources.iter().zip(&scene.images)).all(|(a, b)| Arc::ptr_eq(a, b))
    }

    /// What changing to an edited version of the scene will do.
    pub fn edit(&self, scene: &Scene) -> Edit {
        let same_objects = self.object_copy.len() == scene.objects.len()
            && (self.object_copy.iter().zip(&scene.objects))
                .all(|(known, object)| known.mesh as usize == object.mesh);
        if same_objects
            && self.light_count as usize == scene.lights.len()
            && self.material_count == scene.materials.len()
        {
            Edit::Kept
        } else {
            Edit::Replaced
        }
    }

    /// Sends what changed since the last snapshot to the graphics card. With `still`, nothing
    /// counts as having moved.
    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        snapshot: &Snapshot,
        still: bool,
    ) -> Updated {
        let seen = self.seen.filter(|seen| seen.id == snapshot.id);
        self.seen = Some(Seen {
            id: snapshot.id,
            step: snapshot.step,
            layout_step: snapshot.layout_step,
        });
        let is_new = |step: u64| seen.is_none_or(|seen| step > seen.step);
        let mut updated = Updated {
            layout: seen.is_none_or(|seen| seen.layout_step != snapshot.layout_step),
            buffers: false,
        };
        if updated.layout {
            let still = still || seen.is_none();
            self.object_copy.clear();
            self.moved.clear();
            for (index, new) in snapshot.objects.iter().enumerate() {
                let previous = if still { new.model } else { new.previous };
                if previous != new.model {
                    self.moved.push(index);
                }
                self.object_copy.push(ObjectData::new(new, previous));
            }
            self.batches = batches(&self.meshes, &snapshot.objects);
            self.object_count = snapshot.objects.len() as u32;
            let all = &self.object_copy;
            updated.buffers |= send(device, queue, &mut self.objects, "objects", all);
        } else {
            self.move_objects(queue, snapshot, is_new, still);
        }
        if is_new(snapshot.materials_step) {
            let materials = material_data(&snapshot.materials);
            self.material_count = materials.len();
            updated.buffers |= send(device, queue, &mut self.materials, "materials", &materials);
        }
        if is_new(snapshot.lamps_step) {
            let lamps = lamp_data(&snapshot.lamps);
            self.light_count = lamps.len() as u32;
            updated.buffers |= send(device, queue, &mut self.lights, "lights", &lamps);
        }
        updated
    }

    fn move_objects(
        &mut self,
        queue: &wgpu::Queue,
        snapshot: &Snapshot,
        is_new: impl Fn(u64) -> bool,
        still: bool,
    ) {
        let (mut first, mut last) = (usize::MAX, 0);
        // What moved in the last frame has arrived, unless it moves on below.
        for index in std::mem::take(&mut self.moved) {
            let known = &mut self.object_copy[index];
            known.previous_model = known.model;
            (first, last) = (first.min(index), last.max(index));
        }
        for (index, _) in (snapshot.changed.iter().enumerate()).filter(|(_, step)| is_new(**step)) {
            let new = &snapshot.objects[index];
            let known = &mut self.object_copy[index];
            let before = known.model;
            *known = ObjectData::new(new, new.model);
            if !still && before != known.model {
                known.previous_model = before;
                self.moved.push(index);
            }
            (first, last) = (first.min(index), last.max(index));
        }
        // One large write is much faster than many small ones, even with unchanged objects
        // in between.
        if first <= last {
            let offset = (first * size_of::<ObjectData>()) as u64;
            let changed = bytemuck::cast_slice(&self.object_copy[first..=last]);
            queue.write_buffer(&self.objects, offset, changed);
        }
    }
}

fn changing_buffer(device: &wgpu::Device, label: &str, size: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: Usage::STORAGE | Usage::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Writes `data` to a buffer. If it doesn't fit, the buffer is replaced by one with room to spare,
/// and the result is true.
fn send<T: Pod>(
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

/// The most memory that images may take on the graphics card, in bytes.
const IMAGE_MEMORY: usize = 1 << 30;

/// The size that all images get: that of the largest one, or less if there are too many.
fn image_size(images: &[Arc<Image>]) -> u32 {
    let mut size = images.iter().map(|image| image.size()).max().unwrap_or(1);
    // Four bytes for each pixel, and a third more for the smaller versions.
    while size > 1 && images.len() * (size as usize).pow(2) * 16 / 3 > IMAGE_MEMORY {
        size /= 2;
    }
    size
}

/// Puts all images in one array, because a shader can only choose freely within one. Returns it
/// twice: for images that are colors, and for those that hold plain numbers.
fn upload_images(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    images: &[Arc<Image>],
) -> [wgpu::TextureView; 2] {
    let most = device.limits().max_texture_array_layers as usize;
    if images.len() > most {
        log::warn!("only {most} of {} images are shown", images.len());
    }
    let images = &images[..images.len().min(most)];
    let size = image_size(images);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("images"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: images.len().max(1) as u32,
        },
        mip_level_count: size.ilog2() + 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
        texture_binding_view_dimension: None,
    });
    for (layer, image) in images.iter().enumerate() {
        for (level, pixels) in image.levels_for(size).iter().enumerate() {
            let side = size >> level;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    mip_level: level as u32,
                    origin: wgpu::Origin3d {
                        z: layer as u32,
                        ..Default::default()
                    },
                    ..texture.as_image_copy()
                },
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(side * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
            );
        }
        // Hands the image over, so that the copies on the way don't pile up.
        queue.submit([]);
    }
    [
        wgpu::TextureFormat::Rgba8UnormSrgb,
        wgpu::TextureFormat::Rgba8Unorm,
    ]
    .map(|format| {
        texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(format),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        })
    })
}
