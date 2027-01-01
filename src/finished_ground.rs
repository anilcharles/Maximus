//! Ground whose material is worked out once, and then only read.
//!
//! A material that mixes many images takes longer than everything else in a landscape, and gives the
//! same result in every frame. Here it is drawn from straight above into maps around the camera, each
//! twice as wide as the one before ("The Clipmap: A Virtual Mipmap", Tanner et al., 1998; "Terrain
//! Rendering in Far Cry 5", Moore, 2018). Each map is made of tiles that stay where they are in the
//! world. When the camera moves on, new ones take the places of those left behind. What is far away or
//! steep, or not finished yet, is drawn as without this.

use glam::{IVec2, Mat4, Vec2, Vec3, Vec4, ivec2};
use wgpu::{BufferUsages, TextureUsages as Usage};

use crate::{
    gfx::{self, view},
    renderer::{self, DEPTH_FORMAT, FrameUniform},
    scene::Scene,
    scene_data::{Batch, SceneData},
};

/// These must match finished_ground.wgsl.
const LEVELS: u32 = 6;
const TILES: i32 = 8;
const TILE: u32 = 128;
/// How large a texel of the most detailed map is, in meters. About a pixel, 8 meters away.
const TEXEL: f32 = 0.015;

/// The most tiles that are drawn in a frame.
const EACH_FRAME: usize = 24;
/// Materials can depend on how far away they are. In every map, they are as seen from this far, times
/// how much wider it is than the first.
const SEEN_FROM: f32 = 10.0;
/// Parts of a terrain are larger than this, in meters. Must match `LARGE` in cull.wgsl.
const LARGE: f32 = 20.0;
/// The camera's height above the ground is looked up again after this far, in meters.
const STEP: f32 = 4.0;
/// No tile is there.
const NOWHERE: IVec2 = IVec2::MAX;

/// A piece of a terrain.
struct Part {
    object: u32,
    mesh: usize,
    transform: Mat4,
    center: Vec3,
    radius: f32,
}

pub struct FinishedGround {
    /// Draws tiles.
    finish: wgpu::RenderPipeline,
    /// Draws the ground with them.
    draw: wgpu::RenderPipeline,
    draw_bindings: [wgpu::BindGroup; 2],
    /// The tiles of a frame are drawn here first, one after the other.
    targets: Vec<wgpu::TextureView>,
    depth: wgpu::TextureView,
    maps: [wgpu::Texture; 2],
    /// From above, one for each tile of a frame, with what it is bound to.
    cameras: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    parts: Vec<Part>,
    /// Which meshes are only used for ground.
    is_ground: Vec<bool>,
    tiles: wgpu::Buffer,
    known: Vec<IVec2>,
    /// The height of the ground at a place.
    below: Option<(Vec2, f32)>,
}

/// What drawing the ground needs.
pub struct Inputs<'a> {
    pub device: &'a wgpu::Device,
    pub scene: &'a Scene,
    pub data: &'a SceneData,
    pub frame_buffer: &'a wgpu::Buffer,
    pub visible: wgpu::BindingResource<'a>,
}

fn parts(scene: &Scene, data: &SceneData) -> (Vec<Part>, Vec<bool>) {
    let mut is_ground = vec![true; data.meshes.len()];
    let mut parts = Vec::new();
    for (index, object) in scene.objects.iter().enumerate() {
        let mesh = &data.meshes[object.mesh];
        let transform = object.transform_at(0.0);
        let scale = transform.x_axis.length();
        let material = &scene.materials[object.material];
        let fits = mesh.radius * scale > LARGE
            && !mesh.cutout
            && !mesh.is_posed
            && object.motion.is_none()
            && object.sway == 0.0
            && !scene.meshes[object.mesh].two_sided
            && !(scene.changing_materials.iter()).any(|(changing, _)| *changing == object.material)
            && scene.graphs.is_same_from_everywhere(material.graph);
        if !fits {
            is_ground[object.mesh] = false;
            continue;
        }
        parts.push(Part {
            object: index as u32,
            mesh: object.mesh,
            transform,
            center: transform.transform_point3(mesh.center),
            radius: mesh.radius * scale,
        });
    }
    parts.retain(|part| is_ground[part.mesh]);
    (parts, is_ground)
}

/// How wide a tile is, in meters.
fn tile_size(level: u32) -> f32 {
    TEXEL * (TILE << level) as f32
}

fn slot(level: u32, cell: IVec2) -> usize {
    let place = cell & IVec2::splat(TILES - 1);
    ((level as i32 * TILES + place.y) * TILES + place.x) as usize
}

/// The tiles that are missing around the camera, the most useful ones first.
fn missing(known: &[IVec2], camera: Vec3, forward: Vec3, height: f32) -> Vec<(u32, IVec2)> {
    let place = Vec2::new(camera.x, camera.z);
    let ahead = Vec2::new(forward.x, forward.z);
    let mut missing = Vec::new();
    for level in 0..LEVELS {
        let size = tile_size(level);
        // From higher up, pixels are larger than these texels everywhere.
        if height > 0.5 * TILES as f32 * size {
            continue;
        }
        let first = (place / size).round().as_ivec2() - TILES / 2;
        for number in 0..TILES * TILES {
            let cell = first + ivec2(number % TILES, number / TILES);
            if known[slot(level, cell)] == cell {
                continue;
            }
            let way = (cell.as_vec2() + 0.5) * size - place;
            let behind = way.length() > size && way.dot(ahead) < 0.0;
            let wait = way.length() / size + if behind { TILES as f32 } else { 0.0 };
            missing.push((wait, level, cell));
        }
    }
    missing.sort_by(|a, b| a.0.total_cmp(&b.0));
    (missing.into_iter())
        .map(|(_, level, cell)| (level, cell))
        .collect()
}

/// Looks straight down on a tile. `low` and `high` are the heights that it sees.
fn from_above(level: u32, cell: IVec2, [low, high]: [f32; 2]) -> FrameUniform {
    let size = tile_size(level);
    let middle = (cell.as_vec2() + 0.5) * size;
    let (across, deep) = (2.0 / size, 1.0 / (high - low));
    // The picture goes down along z. 1 is close and 0 is far away, as everywhere.
    let view_projection = Mat4::from_cols(
        Vec4::new(across, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 0.0, deep, 0.0),
        Vec4::new(0.0, -across, 0.0, 0.0),
        Vec4::new(-middle.x * across, middle.y * across, -low * deep, 1.0),
    );
    let from = Vec3::new(middle.x, high, middle.y);
    let mut frame = FrameUniform::plain(view_projection, from, TILE as f32);
    frame.look_from(SEEN_FROM * (1 << level) as f32);
    frame
}

impl FinishedGround {
    /// `None` if the scene has no ground that looks the same from everywhere.
    pub fn new(inputs: &Inputs) -> Option<Self> {
        let Inputs {
            device,
            scene,
            data,
            ..
        } = *inputs;
        let graphs = &scene.graphs;
        // Those ask for more than the maps keep.
        if graphs.glow || graphs.traits || data.has_tiles() {
            return None;
        }
        let (parts, is_ground) = parts(scene, data);
        if parts.is_empty() {
            return None;
        }
        let [finish, draw] = renderer::ground_pipelines(device, graphs);
        let formats = renderer::GBUFFER_FORMATS;
        let studio = |format| {
            let usage = Usage::RENDER_ATTACHMENT | Usage::COPY_SRC;
            gfx::texture(device, "ground tile", (TILE, TILE), format, usage)
        };
        let maps = [formats[0], formats[1]].map(|format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("finished ground"),
                size: wgpu::Extent3d {
                    width: TILE * TILES as u32,
                    height: TILE * TILES as u32,
                    depth_or_array_layers: LEVELS,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: Usage::TEXTURE_BINDING | Usage::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        });
        let views = maps.each_ref().map(|map| {
            map.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            })
        });
        let known = vec![NOWHERE; (LEVELS as i32 * TILES * TILES) as usize];
        let usage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
        let tiles = gfx::buffer(device, "ground tiles", &known, usage);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("finished ground"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let surfaces = |pipeline: &wgpu::RenderPipeline, frame: &wgpu::Buffer, visible| {
            let resources = renderer::surface_resources(data, frame, visible);
            gfx::bind(device, &pipeline.get_bind_group_layout(0), &resources)
        };
        let maps_bindings = gfx::bind(
            device,
            &draw.get_bind_group_layout(1),
            &[
                (0, view(&views[0])),
                (1, view(&views[1])),
                (2, tiles.as_entire_binding()),
                (3, wgpu::BindingResource::Sampler(&sampler)),
            ],
        );
        // Every object in order, so that a draw can name the one it wants.
        let all: Vec<u32> = (0..data.object_count.max(1)).collect();
        let all = gfx::buffer(device, "all objects", &all, BufferUsages::STORAGE);
        let cameras = (0..EACH_FRAME).map(|_| {
            let usage = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
            let empty = from_above(0, IVec2::ZERO, [0.0, 1.0]);
            let camera = gfx::buffer(device, "above the ground", &[empty], usage);
            let bindings = surfaces(&finish, &camera, all.as_entire_binding());
            (camera, bindings)
        });
        let cameras = cameras.collect();
        Some(Self {
            draw_bindings: [
                surfaces(&draw, inputs.frame_buffer, inputs.visible.clone()),
                maps_bindings,
            ],
            cameras,
            finish,
            draw,
            targets: formats.map(studio).to_vec(),
            depth: studio(DEPTH_FORMAT),
            maps,
            parts,
            is_ground,
            tiles,
            known,
            below: None,
        })
    }

    /// Whether `draw` draws these objects.
    pub fn has(&self, batch: &Batch) -> bool {
        self.is_ground[batch.mesh]
    }

    /// Call before drawing objects that it has.
    pub fn start(&self, pass: &mut wgpu::RenderPass) {
        pass.set_pipeline(&self.draw);
        for (group, bindings) in self.draw_bindings.iter().enumerate() {
            pass.set_bind_group(group as u32, bindings, &[]);
        }
    }

    /// How high the camera is above the ground, or very high if there is none.
    fn height(&mut self, scene: &Scene, camera: Vec3) -> f32 {
        let place = Vec2::new(camera.x, camera.z);
        if let Some((known, ground)) = self.below
            && known.distance(place) < STEP
        {
            return camera.y - ground;
        }
        let heights = (self.parts.iter())
            .filter(|part| Vec2::new(part.center.x, part.center.z).distance(place) < part.radius)
            .filter_map(|part| {
                let into = part.transform.inverse();
                let high = part.center.y + part.radius;
                let from = into.transform_point3(Vec3::new(place.x, high, place.y));
                let along = into.transform_vector3(Vec3::NEG_Y);
                Some(high - scene.meshes[part.mesh].hit(from, along)?)
            });
        let ground = heights.fold(f32::MIN, f32::max);
        self.below = Some((place, ground));
        camera.y - ground
    }

    /// Finishes some of the ground around the camera. Returns how many tiles are still missing.
    pub fn update(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        scene: &Scene,
        data: &SceneData,
        camera: Vec3,
        forward: Vec3,
    ) -> usize {
        let height = self.height(scene, camera).max(0.0);
        let missing = missing(&self.known, camera, forward, height);
        if missing.is_empty() {
            return 0;
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut number = 0;
        for &(level, cell) in missing.iter().take(EACH_FRAME) {
            self.finish_tile(&mut encoder, queue, data, (level, cell), number);
            self.known[slot(level, cell)] = cell;
            number += 1;
        }
        queue.write_buffer(&self.tiles, 0, bytemuck::cast_slice(&self.known));
        queue.submit([encoder.finish()]);
        missing.len() - number
    }

    fn finish_tile(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        queue: &wgpu::Queue,
        data: &SceneData,
        (level, cell): (u32, IVec2),
        number: usize,
    ) {
        let size = tile_size(level);
        let middle = (cell.as_vec2() + 0.5) * size;
        let parts: Vec<_> = (self.parts.iter())
            .filter(|part| {
                let center = Vec2::new(part.center.x, part.center.z);
                center.distance(middle) < part.radius + size
            })
            .collect();
        let low = parts.iter().map(|part| part.center.y - part.radius);
        let high = parts.iter().map(|part| part.center.y + part.radius);
        let heights = [low.fold(f32::MAX, f32::min), high.fold(f32::MIN, f32::max)];
        // Without any ground, the tile stays empty, and nothing looks at it.
        let heights = if parts.is_empty() {
            [0.0, 1.0]
        } else {
            heights
        };
        let (camera, bindings) = &self.cameras[number];
        let frame = from_above(level, cell, heights);
        queue.write_buffer(camera, 0, bytemuck::bytes_of(&frame));
        let attachments: Vec<_> = (self.targets.iter())
            .map(|target| {
                Some(wgpu::RenderPassColorAttachment {
                    view: target,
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
            label: Some("finish ground"),
            color_attachments: &attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.finish);
        pass.set_bind_group(0, bindings, &[]);
        pass.set_vertex_buffer(0, data.vertices.slice(..));
        pass.set_index_buffer(data.indices.slice(..), wgpu::IndexFormat::Uint32);
        for part in parts {
            let mesh = &data.meshes[part.mesh];
            // Its shape only decides where the material is.
            let allowed = 2.0 * TEXEL * (1 << level) as f32;
            let scale = part.transform.x_axis.length();
            let fits = |(_, error): &&(_, f32)| *error * scale <= allowed;
            let (indices, _) = mesh.lods.iter().rev().find(fits).unwrap_or(&mesh.lods[0]);
            let start = mesh.vertices.start as i32;
            pass.draw_indexed(indices.clone(), start, part.object..part.object + 1);
        }
        drop(pass);
        let place = (cell & IVec2::splat(TILES - 1)).as_uvec2() * TILE;
        for (from, to) in self.targets.iter().zip(&self.maps) {
            encoder.copy_texture_to_texture(
                from.texture().as_image_copy(),
                wgpu::TexelCopyTextureInfo {
                    texture: to,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: place.x,
                        y: place.y,
                        z: level,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: TILE,
                    height: TILE,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_stay_where_they_are_and_the_nearest_come_first() {
        let mut known = vec![NOWHERE; (LEVELS as i32 * TILES * TILES) as usize];
        let camera = Vec3::new(-3000.3, 2.0, 41.7);
        let all = missing(&known, camera, Vec3::X, 2.0);
        assert_eq!(all.len(), known.len());
        let near = |(level, cell): (u32, IVec2)| {
            let middle = (cell.as_vec2() + 0.5) * tile_size(level);
            middle.distance(Vec2::new(camera.x, camera.z)) / tile_size(level)
        };
        assert!(near(all[0]) < 0.8);
        for (level, cell) in all {
            known[slot(level, cell)] = cell;
        }
        // Each has a place of its own.
        assert!(!known.contains(&NOWHERE));
        assert!(missing(&known, camera, Vec3::X, 2.0).is_empty());
        // A step brings one new column in the finest map, and nothing in the coarse ones.
        let step = camera + Vec3::X * tile_size(0);
        let new = missing(&known, step, Vec3::X, 2.0);
        let finest = new.iter().filter(|(level, _)| *level == 0).count();
        assert_eq!(finest, TILES as usize);
        assert!(new.len() < 3 * TILES as usize);
        // From high up, none is of any use.
        assert!(missing(&known, step, Vec3::X, 900.0).is_empty());
    }

    #[test]
    fn a_tile_is_seen_from_above() {
        let (level, cell) = (2, ivec2(-7, 11));
        let [to_screen, back] = from_above(level, cell, [-50.0, 150.0]).screen();
        let corner = cell.as_vec2() * tile_size(level);
        // The corner with the least x and z is at the top left.
        let seen = to_screen.project_point3(Vec3::new(corner.x, 150.0, corner.y));
        assert!(seen.distance(Vec3::new(-1.0, 1.0, 1.0)) < 1e-3, "{seen}");
        let low = back.project_point3(Vec3::new(1.0, -1.0, 0.0));
        let other = corner + tile_size(level);
        assert!(
            low.distance(Vec3::new(other.x, -50.0, other.y)) < 1e-2,
            "{low}"
        );
    }
}
