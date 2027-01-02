//! Decides on the graphics card what each view has to draw.
//!
//! A view is anything the scene is drawn from: the camera, each part of the sun's shadow, and the
//! sides of the lamps that cast shadows.
//! A compute pass goes through all objects and makes a list of the visible ones for each view.

use std::{collections::HashMap, ops::Range};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use wgpu::BufferUsages as Usage;

use crate::{
    gfx, lamp_shadows,
    mesh::MAX_LODS,
    profiler::Profiler,
    scene::Scene,
    scene_data::{Repeated, SceneData},
    shadows::{self, CASCADES},
};

/// The camera, then the parts of the sun's shadow, the sides of lamps, and `LATE`. Must match `VIEWS` in
/// common.wgsl.
pub const VIEWS: usize = LATE + 1;
/// What the camera sees, but didn't in the last frame. Only with occlusion culling.
pub const LATE: usize = FIRST_LAMP_VIEW + lamp_shadows::VIEWS;
pub const FIRST_LAMP_VIEW: usize = 1 + CASCADES;
pub const CAMERA: usize = 0;
/// The numbers that describe one indirect draw.
const DRAW_LENGTH: usize = 5;

/// Must match `View` in common.wgsl. The size is what the offset of a uniform must be a
/// multiple of.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewData {
    view_projection: Mat4,
    /// Pointing inwards. An object behind any of them can't be seen.
    planes: [Vec4; 6],
    /// The largest error that can't be seen: x for each meter from the camera, plus y. z: which view
    /// it is.
    detail: Vec4,
    /// The same for what is larger than `LARGE`.
    ground: Vec4,
    /// See `shadows::kept`. What is completely in there isn't drawn.
    kept: Vec4,
    padding: [Vec4; 3],
}

/// How a shader finds out what an instance is a copy of. Must match `IS_COPY` in common.wgsl.
const IS_COPY: u32 = 1 << 31;
const IS_LATE_COPY: u32 = 1 << 30;
const COPY_ENTRY_SHIFT: u32 = 18;
const COPY_ENTRIES: usize = 1 << 12;

/// Room for the errors of every version, in steps of 4.
const ERRORS: usize = (MAX_LODS + 2).next_multiple_of(4);

/// Must match `MeshInfo` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeshInfo {
    center: [f32; 3],
    radius: f32,
    /// Which indirect draw this batch has, and where its list of objects starts. Its simpler
    /// versions have the draws and lists after that.
    draw: u32,
    first_slot: u32,
    /// How many objects are in the batch, and so how long each list is.
    object_count: u32,
    lod_count: u32,
    /// How far each version is from the full mesh. The last one is `MeshRange::simple_error`.
    errors: [f32; ERRORS],
    /// See `Repeated`. 0 for other meshes.
    copied_lods: u32,
    part_count: u32,
    /// The draw of its first part, and where that is in `copies`.
    first_part: u32,
    first_entry: u32,
}

/// Where the draws of a batch are.
struct BatchDraws {
    /// One for each version of its mesh.
    whole: Range<usize>,
    /// The first of those aren't used if the parts are drawn instead.
    copied: usize,
    parts: Range<usize>,
}

pub struct Visibility {
    views: wgpu::Buffer,
    pipeline: wgpu::ComputePipeline,
    late: wgpu::ComputePipeline,
    lists: Lists,
    foreseen: Foreseen,
}

/// What has a larger radius is as large as the ground. Must match `LARGE` in cull.wgsl.
const LARGE: f32 = 20.0;

/// A batch with more objects is always drawn: finding out would take longer.
const FEW: usize = 8;

/// What can't be in a view, found out on the processor. In a crowd everyone has meshes of their own, so
/// most draws would be of nothing, and writing them down took more time than anything else.
#[derive(Default)]
struct Foreseen {
    /// Around each object of the batches with only a few.
    balls: Vec<Ball>,
    /// For each view, and in it for each batch, a bit for each version that could be drawn. Empty if
    /// nothing is known.
    wanted: Vec<u16>,
    simplifies: bool,
}

struct Ball {
    batch: usize,
    center: Vec3,
    radius: f32,
    scale: f32,
}

impl Ball {
    /// The least and the most that the graphics card can find for the distance to it. Inside it, that
    /// has to be 0, because then only the whole mesh is good enough.
    fn distances(&self, eye: Vec3) -> [f32; 2] {
        let distance = self.center.distance(eye) - self.radius;
        let doubt = 0.01 + self.radius * 0.005;
        [distance - doubt, distance + doubt].map(|distance| distance.max(0.0))
    }
}

/// What `Visibility::update` needs to know to leave out draws.
pub struct Foresight<'a> {
    pub scene: &'a Scene,
    pub data: &'a SceneData,
    pub time: f32,
    pub camera: Vec3,
    pub culls: bool,
    pub simplifies: bool,
    pub is_drawn: &'a dyn Fn(usize) -> bool,
}

/// The versions that could be chosen if an error between these can't be seen. The graphics card can come
/// to slightly different numbers.
fn versions(data: &SceneData, batch: usize, allowed: [f32; 2]) -> u16 {
    let lods = &data.meshes[data.batches[batch].mesh].lods;
    let simplest = |allowed: f32| lods.iter().rposition(|(_, error)| *error <= allowed);
    let first = simplest(allowed[0] * 0.98).unwrap_or(0);
    let last = simplest(allowed[1] * 1.02).unwrap_or(0);
    (first..=last).fold(0, |bits, lod| bits | 1 << lod)
}

/// All versions of every batch whose balls aren't known, and none of the others.
fn unknown(data: &SceneData, balls: &[Ball]) -> Vec<u16> {
    let mut wanted = vec![u16::MAX; data.batches.len()];
    for ball in balls {
        wanted[ball.batch] = 0;
    }
    wanted
}

impl Foreseen {
    fn new(given: &Foresight, views: &[(Mat4, [[f32; 2]; 2]); VIEWS]) -> Self {
        let Foresight { scene, data, .. } = *given;
        let mut balls = Vec::new();
        for (batch, own) in data.batches.iter().enumerate() {
            let objects = own.objects.start as usize..own.objects.end as usize;
            let mesh = &data.meshes[own.mesh];
            let Some(objects) = scene.objects.get(objects) else {
                return Self::default();
            };
            let is_known = objects.len() <= FEW
                && mesh.repeated.is_none()
                // The wind moves it further than the ball around it.
                && objects.iter().all(|object| object.sway <= 0.0);
            if !is_known {
                continue;
            }
            balls.extend(objects.iter().map(|object| {
                let place = object.transform_at(given.time);
                let axes = [place.x_axis, place.y_axis, place.z_axis];
                let scale = axes.map(|axis| axis.truncate().length());
                let scale = scale.into_iter().fold(0.0, f32::max);
                Ball {
                    batch,
                    center: place.transform_point3(mesh.center),
                    radius: mesh.radius * scale * 1.001 + 0.001,
                    scale,
                }
            }));
        }
        let none = unknown(data, &balls);
        let mut wanted = Vec::with_capacity(VIEWS * none.len());
        for (view, (view_projection, errors)) in views.iter().enumerate() {
            let first = wanted.len();
            if !(given.is_drawn)(view) {
                wanted.resize(first + none.len(), u16::MAX);
                continue;
            }
            wanted.extend_from_slice(&none);
            let planes = planes(*view_projection);
            for ball in &balls {
                let center = ball.center.extend(1.0);
                let is_outside = |plane: &Vec4| plane.dot(center) < -ball.radius;
                if given.culls && planes.iter().any(is_outside) {
                    continue;
                }
                if !given.simplifies {
                    wanted[first + ball.batch] |= 1;
                    continue;
                }
                let distances = ball.distances(given.camera);
                let size = ball.radius / LARGE;
                for (is_large, [per_meter, always]) in [true, false].into_iter().zip(errors) {
                    // Close to the limit, the graphics card may take either.
                    if size > 1.01 && !is_large || size < 0.99 && is_large {
                        continue;
                    }
                    let allowed =
                        distances.map(|distance| (per_meter * distance + always) / ball.scale);
                    wanted[first + ball.batch] |= versions(data, ball.batch, allowed);
                }
            }
        }
        Self {
            balls,
            wanted,
            simplifies: given.simplifies,
        }
    }
}

/// The lists of visible objects, which depend on what is in the scene.
struct Lists {
    draw_buffer: wgpu::Buffer,
    /// `draw_buffer` before any object has been found to be visible.
    empty_draws: Vec<u32>,
    draws_per_view: usize,
    /// How many of those aren't parts. They come first.
    whole_draws: usize,
    batch_draws: Vec<BatchDraws>,
    /// See `IS_COPY` in common.wgsl.
    copies: wgpu::Buffer,
    visible: wgpu::Buffer,
    /// Which objects the camera saw in the last frame.
    seen: wgpu::Buffer,
    infos: wgpu::Buffer,
    object_count: u32,
    bindings: wgpu::BindGroup,
}

/// The sides of what a view can see. From "Fast Extraction of Viewing Frustum Planes from the
/// World-View-Projection Matrix" (Gribb and Hartmann, 2001).
pub fn planes(view_projection: Mat4) -> [Vec4; 6] {
    let [x, y, z, w] = [0, 1, 2, 3].map(|row| view_projection.row(row));
    [w + x, w - x, w + y, w - y, z, w - z].map(|plane| {
        let length = plane.truncate().length();
        // A plane at infinity has no direction, and nothing is behind it.
        if length < 1e-6 {
            Vec4::W
        } else {
            plane / length
        }
    })
}

impl BatchDraws {
    /// Those to draw, with or without copies of parts.
    fn drawn(&self, copies: bool) -> impl Iterator<Item = usize> {
        let (copied, parts) = match copies {
            true => (self.copied, self.parts.clone()),
            false => (0, 0..0),
        };
        (self.whole.start + copied..self.whole.end).chain(parts)
    }
}

impl Lists {
    fn new(
        device: &wgpu::Device,
        pipeline: &wgpu::ComputePipeline,
        views: &wgpu::Buffer,
        frame_buffer: &wgpu::Buffer,
        data: &SceneData,
    ) -> Self {
        let mut infos = Vec::with_capacity(data.batches.len());
        let mut batch_draws = Vec::new();
        // For one view: the first slot of each draw.
        let mut draws = Vec::new();
        let mut slots = 0;
        for batch in &data.batches {
            let mesh = &data.meshes[batch.mesh];
            let object_count = batch.objects.len() as u32;
            let mut errors = [0.0; ERRORS];
            for (error, (_, known)) in errors.iter_mut().zip(&mesh.lods) {
                *error = *known;
            }
            errors[ERRORS - 1] = mesh.simple_error();
            infos.push(MeshInfo {
                center: mesh.center.to_array(),
                radius: mesh.radius,
                draw: draws.len() as u32,
                first_slot: slots,
                object_count,
                lod_count: mesh.lods.len() as u32,
                errors,
                ..MeshInfo::zeroed()
            });
            batch_draws.push(BatchDraws {
                whole: draws.len()..draws.len() + mesh.lods.len(),
                copied: 0,
                parts: 0..0,
            });
            for _ in &mesh.lods {
                draws.push(slots);
                slots += object_count;
            }
        }
        let whole_draws = draws.len();
        let (entries, places) = find_parts(data, &mut infos, &mut batch_draws, whole_draws);
        // Most scenes have fewer lamps than can cast shadows. Nothing is ever put in the lists of the
        // others, and with many objects they would take far more memory than the objects.
        let lamps = (data.light_count as usize).min(lamp_shadows::LAMPS) * lamp_shadows::FACES;
        let mut lists = 0;
        let length = (whole_draws + entries.len()) * DRAW_LENGTH;
        let mut empty_draws: Vec<u32> = Vec::with_capacity(VIEWS * length);
        for view in 0..VIEWS {
            let is_used = view < FIRST_LAMP_VIEW + lamps || view == LATE;
            let first = lists * u32::from(is_used) * slots;
            lists += u32::from(is_used);
            let late = if view == LATE { IS_LATE_COPY } else { 0 };
            let wholes = draws.iter().map(|slot| first + slot);
            let parts = 0..entries.len() as u32;
            let parts = parts.map(|part| IS_COPY | late | part << COPY_ENTRY_SHIFT);
            empty_draws.extend(wholes.chain(parts).flat_map(|first| [0, 0, 0, 0, first]));
        }
        let entry = |entry: &[u32; 4]| Vec4::from_array(entry.map(f32::from_bits));
        let mut copies: Vec<Vec4> = entries.iter().map(entry).collect();
        copies.extend(places);
        // An empty buffer can't be bound.
        copies.resize(copies.len().max(1), Vec4::ZERO);
        let copies = gfx::buffer(device, "copies", &copies, Usage::STORAGE);
        let infos = gfx::buffer(device, "mesh infos", &infos, Usage::STORAGE);
        let draw_buffer = gfx::buffer(
            device,
            "draws",
            &empty_draws,
            Usage::STORAGE | Usage::INDIRECT | Usage::COPY_DST | Usage::COPY_SRC,
        );
        let size = u64::from(slots) * u64::from(lists) * 4;
        let visible = gfx::empty_buffer(device, "visible objects", size, Usage::STORAGE);
        // Nothing was seen yet.
        let size = u64::from(data.object_count) * 4;
        let seen = gfx::empty_buffer(device, "seen objects", size, Usage::STORAGE);
        let bindings = gfx::bind(
            device,
            &pipeline.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (1, data.objects.as_entire_binding()),
                (2, infos.as_entire_binding()),
                (3, views.as_entire_binding()),
                (4, draw_buffer.as_entire_binding()),
                (5, visible.as_entire_binding()),
                (6, data.materials.as_entire_binding()),
                (7, data.stand_ins.as_entire_binding()),
                (8, seen.as_entire_binding()),
                (10, copies.as_entire_binding()),
            ],
        );
        let mut lists = Self {
            draw_buffer,
            empty_draws,
            draws_per_view: whole_draws + entries.len(),
            whole_draws,
            batch_draws,
            copies,
            visible,
            seen,
            infos,
            object_count: data.object_count,
            bindings,
        };
        lists.find_meshes(data);
        lists
    }

    /// Finds out where each mesh is in the shared buffers.
    fn find_meshes(&mut self, data: &SceneData) {
        for (batch, draws) in data.batches.iter().zip(&self.batch_draws) {
            let mesh = &data.meshes[batch.mesh];
            let parts = mesh.repeated.iter().flat_map(Repeated::draws);
            for (draw, (indices, vertex, _)) in draws.parts.clone().zip(parts) {
                for view in 0..VIEWS {
                    let at = (view * self.draws_per_view + draw) * DRAW_LENGTH;
                    self.empty_draws[at] = indices.len() as u32;
                    self.empty_draws[at + 2] = indices.start;
                    self.empty_draws[at + 3] = vertex;
                }
            }
            for (lod, (indices, _)) in mesh.lods.iter().enumerate() {
                for view in 0..VIEWS {
                    let at = (view * self.draws_per_view + draws.whole.start + lod) * DRAW_LENGTH;
                    self.empty_draws[at] = indices.len() as u32;
                    self.empty_draws[at + 2] = indices.start;
                    self.empty_draws[at + 3] = mesh.vertices.start;
                }
            }
        }
    }
}

/// The indices, the first vertex and the instances.
type PartDraw = (Range<u32>, i32, Range<u32>);

/// What a shader needs as `copies` to draw a single object with one version of its parts, and what to
/// draw. `visible` has to be a 0 for every view.
pub fn draw_parts(repeated: &Repeated, lod: usize) -> (Vec<Vec4>, Vec<PartDraw>) {
    let (mut entries, mut places) = (Vec::new(), Vec::<Vec4>::new());
    let mut draws = Vec::new();
    for (number, part) in repeated.parts.iter().enumerate() {
        let (start, count) = (
            repeated.parts.len() + places.len(),
            part.places.len() as u32,
        );
        entries.push(Vec4::from_array(
            [0, start as u32, count, 1].map(f32::from_bits),
        ));
        places.extend(part.places.iter().flatten());
        let first = IS_COPY | (number as u32) << COPY_ENTRY_SHIFT;
        draws.push((
            part.lods[lod].clone(),
            part.first_vertex as i32,
            first..first + count,
        ));
    }
    entries.extend(places);
    (entries, draws)
}

/// Gives every part of every batch a draw after the others, and says where its copies are: the entries
/// and the places that are in `copies` one after the other.
fn find_parts(
    data: &SceneData,
    infos: &mut [MeshInfo],
    draws: &mut [BatchDraws],
    first_draw: usize,
) -> (Vec<[u32; 4]>, Vec<Vec4>) {
    let mut entries: Vec<[u32; 4]> = Vec::new();
    let mut places: Vec<Vec4> = Vec::new();
    // Batches with the same mesh share them.
    let mut known = HashMap::new();
    for ((batch, info), draws) in data.batches.iter().zip(infos).zip(draws) {
        let Some(repeated) = &data.meshes[batch.mesh].repeated else {
            continue;
        };
        let count = repeated.parts.len() * repeated.lods;
        // Without room, the simplest version that is whole has to do.
        if entries.len() + count > COPY_ENTRIES {
            log::warn!("too many different trees for hierarchical instancing");
            continue;
        }
        info.copied_lods = repeated.lods as u32;
        info.part_count = repeated.parts.len() as u32;
        info.first_part = (first_draw + entries.len()) as u32;
        info.first_entry = entries.len() as u32;
        draws.copied = repeated.lods;
        draws.parts = first_draw + entries.len()..first_draw + entries.len() + count;
        let starts = known.entry(batch.mesh).or_insert_with(|| {
            let parts = repeated.parts.iter().map(|part| {
                let start = places.len() as u32;
                places.extend(part.places.iter().flatten());
                start
            });
            parts.collect::<Vec<u32>>()
        });
        let most = repeated.parts.iter().map(|part| part.places.len()).max();
        let most = (1 << COPY_ENTRY_SHIFT) / most.unwrap_or(1).max(1) as u32;
        for lod in 0..repeated.lods as u32 {
            let list = info.first_slot + lod * info.object_count;
            for (part, start) in repeated.parts.iter().zip(starts.iter()) {
                entries.push([list, *start, part.places.len() as u32, most]);
            }
        }
    }
    // The places come after the entries.
    let after = entries.len() as u32;
    for entry in &mut entries {
        entry[1] += after;
    }
    (entries, places)
}

impl Visibility {
    pub fn new(device: &wgpu::Device, frame_buffer: &wgpu::Buffer, data: &SceneData) -> Self {
        let views = gfx::buffer(
            device,
            "views",
            &[ViewData::zeroed(); VIEWS],
            Usage::UNIFORM | Usage::COPY_DST,
        );
        let module = gfx::shader(device, "cull", include_str!("shaders/cull.wgsl"));
        let pipeline = gfx::compute_pipeline(device, "cull", &module, "main");
        Self {
            lists: Lists::new(device, &pipeline, &views, frame_buffer, data),
            views,
            pipeline,
            late: gfx::compute_pipeline(device, "cull late", &module, "find_late"),
            foreseen: Foreseen::default(),
        }
    }

    /// Call when `data` has new buffers. `visible` is a new one afterwards.
    pub fn objects_replaced(
        &mut self,
        device: &wgpu::Device,
        frame_buffer: &wgpu::Buffer,
        data: &SceneData,
    ) {
        self.lists = Lists::new(device, &self.pipeline, &self.views, frame_buffer, data);
        self.foreseen = Foreseen::default();
    }

    /// Call when meshes are somewhere else in the same buffers.
    pub fn meshes_moved(&mut self, queue: &wgpu::Queue, data: &SceneData) {
        self.lists.find_meshes(data);
        self.foreseen = Foreseen::default();
        let draws = bytemuck::cast_slice(&self.lists.empty_draws);
        queue.write_buffer(&self.lists.draw_buffer, 0, draws);
    }

    /// The numbers of the visible objects.
    pub fn visible(&self) -> wgpu::BindingResource<'_> {
        self.lists.visible.as_entire_binding()
    }

    /// See `seen` in cull.wgsl.
    pub fn seen(&self) -> &wgpu::Buffer {
        &self.lists.seen
    }

    /// Where the copies of repeated parts are.
    pub fn copies(&self) -> wgpu::BindingResource<'_> {
        self.lists.copies.as_entire_binding()
    }

    /// What shaders know about each batch of objects.
    pub fn infos(&self) -> wgpu::BindingResource<'_> {
        self.lists.infos.as_entire_binding()
    }

    /// The indirect draws of one view, before anything is found to be visible in it. Without parts:
    /// detailed versions are then the simplest one that is whole.
    pub fn empty_draws(&self) -> &[u32] {
        &self.lists.empty_draws[..self.lists.whole_draws * DRAW_LENGTH]
    }

    /// All views, for shaders that need to know where they are.
    pub fn views(&self) -> wgpu::BindingResource<'_> {
        self.views.as_entire_binding()
    }

    /// One view, to draw it.
    pub fn view(&self, index: usize) -> wgpu::BindingResource<'_> {
        let size = size_of::<ViewData>() as u64;
        wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &self.views,
            offset: index as u64 * size,
            size: wgpu::BufferSize::new(size),
        })
    }

    /// Each view has the largest error that can't be seen in it: for each meter from the
    /// camera, and in addition to that.
    /// This is once for what is as large as the ground, and then for everything else.
    pub fn update(
        &mut self,
        queue: &wgpu::Queue,
        views: [(Mat4, [[f32; 2]; 2]); VIEWS],
        kept: [Vec4; CASCADES],
        given: &Foresight,
    ) {
        self.foreseen = Foreseen::new(given, &views);
        let mut views: [ViewData; VIEWS] = std::array::from_fn(|view| {
            let (view_projection, [[far, always], [per_meter, other]]) = views[view];
            ViewData {
                view_projection,
                planes: planes(view_projection),
                detail: Vec4::new(per_meter, other, view as f32, 0.0),
                ground: Vec4::new(far, always, 0.0, 0.0),
                kept: shadows::kept(None),
                padding: [Vec4::ZERO; 3],
            }
        });
        for (view, kept) in views[1..].iter_mut().zip(kept) {
            view.kept = kept;
        }
        queue.write_buffer(&self.views, 0, bytemuck::cast_slice(&views));
        self.restart(queue);
    }

    /// Empties the lists, to call `cull` again for the same views.
    pub fn restart(&self, queue: &wgpu::Queue) {
        queue.write_buffer(
            &self.lists.draw_buffer,
            0,
            bytemuck::cast_slice(&self.lists.empty_draws),
        );
    }

    /// Makes the lists of visible objects.
    pub fn cull(&self, encoder: &mut wgpu::CommandEncoder, profiler: &mut Option<&mut Profiler>) {
        let mut pass = gfx::compute_pass(encoder, profiler, "cull");
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.lists.bindings, &[]);
        pass.dispatch_workgroups(self.lists.object_count.div_ceil(64), 1, 1);
    }

    /// Makes the list for `LATE`, once everything that was seen in the last frame is drawn.
    pub fn cull_late(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        frame_buffer: &wgpu::Buffer,
        data: &SceneData,
        pyramid: &wgpu::TextureView,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let lists = &self.lists;
        let bindings = gfx::bind(
            device,
            &self.late.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (1, data.objects.as_entire_binding()),
                (2, lists.infos.as_entire_binding()),
                (3, self.views.as_entire_binding()),
                (4, lists.draw_buffer.as_entire_binding()),
                (5, lists.visible.as_entire_binding()),
                (7, data.stand_ins.as_entire_binding()),
                (8, lists.seen.as_entire_binding()),
                (9, gfx::view(pyramid)),
                (10, lists.copies.as_entire_binding()),
            ],
        );
        let mut pass = gfx::compute_pass(encoder, profiler, "cull late");
        pass.set_pipeline(&self.late);
        pass.set_bind_group(0, &bindings, &[]);
        pass.dispatch_workgroups(lists.object_count.div_ceil(64), 1, 1);
    }

    /// How many objects and triangles the camera saw in the last frame that was drawn.
    #[cfg(test)]
    pub fn counts(&self, gpu: &crate::gpu::Gpu) -> [u64; 2] {
        let numbers = gfx::read_numbers(gpu, &self.lists.draw_buffer);
        let length = self.lists.draws_per_view * DRAW_LENGTH;
        let mut counts = [0; 2];
        for view in [CAMERA, LATE] {
            let draw = |draw: usize| &numbers[view * length + draw * DRAW_LENGTH..][..2];
            let triangles = |draw: &[u32]| u64::from(draw[1]) * u64::from(draw[0] / 3);
            for batch in &self.lists.batch_draws {
                let objects = batch.whole.clone().map(|number| u64::from(draw(number)[1]));
                counts[0] += objects.sum::<u64>();
                let drawn = batch.drawn(true).map(|number| triangles(draw(number)));
                counts[1] += drawn.sum::<u64>();
            }
        }
        counts
    }

    /// How many draws are written down for the views that are drawn, and how many there would be without
    /// `Foreseen`. Fails if one is left out that the graphics card found something for.
    #[cfg(test)]
    pub fn check_foreseen(&self, gpu: &crate::gpu::Gpu, views: &[usize]) -> [usize; 2] {
        let numbers = gfx::read_numbers(gpu, &self.lists.draw_buffer);
        let batches = self.lists.batch_draws.len();
        let mut counts = [0; 2];
        for &view in views {
            for (batch, own) in self.lists.batch_draws.iter().enumerate() {
                let wanted = self.foreseen.wanted[view * batches + batch];
                for (lod, draw) in own.whole.clone().enumerate() {
                    let is_wanted = wanted >> lod & 1 == 1;
                    counts[0] += usize::from(is_wanted);
                    counts[1] += 1;
                    let at = (view * self.lists.draws_per_view + draw) * DRAW_LENGTH;
                    let found = numbers[at + 1];
                    assert!(is_wanted || found == 0, "view {view}, batch {batch}, {lod}");
                }
            }
        }
        counts
    }

    /// Draws the visible objects of a view. `choose` picks which meshes to draw.
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass,
        data: &SceneData,
        view: usize,
        choose: impl Fn(&crate::scene_data::Batch) -> bool,
    ) {
        let first = view * self.lists.draws_per_view;
        let batches = data.batches.len();
        let wanted = (self.foreseen.wanted).get(view * batches..(view + 1) * batches);
        let draws = (&self.lists.draw_buffer, first);
        self.draw_from(pass, data, draws, true, wanted, choose);
    }

    /// The versions of each batch that a view can need, for `draw_with`. `find` says for a ball which
    /// errors can't be seen where it is in the view.
    pub fn foresee(
        &self,
        data: &SceneData,
        find: impl Fn(Vec3, f32, &mut dyn FnMut(f32)),
    ) -> Vec<u16> {
        let mut wanted = unknown(data, &self.foreseen.balls);
        for ball in &self.foreseen.balls {
            find(ball.center, ball.radius, &mut |allowed| {
                wanted[ball.batch] |= match self.foreseen.simplifies {
                    true => versions(data, ball.batch, [allowed / ball.scale; 2]),
                    false => 1,
                };
            });
        }
        wanted
    }

    /// The same with other draws, in the order of `empty_draws`, that start at `first_draw`. `wanted` is
    /// from `foresee`.
    pub fn draw_with(
        &self,
        pass: &mut wgpu::RenderPass,
        data: &SceneData,
        draws: &wgpu::Buffer,
        first_draw: usize,
        wanted: Option<&[u16]>,
        choose: impl Fn(&crate::scene_data::Batch) -> bool,
    ) {
        self.draw_from(pass, data, (draws, first_draw), false, wanted, choose);
    }

    fn draw_from(
        &self,
        pass: &mut wgpu::RenderPass,
        data: &SceneData,
        (draws, first_draw): (&wgpu::Buffer, usize),
        copies: bool,
        wanted: Option<&[u16]>,
        choose: impl Fn(&crate::scene_data::Batch) -> bool,
    ) {
        pass.set_vertex_buffer(0, data.vertices.slice(..));
        pass.set_index_buffer(data.indices.slice(..), wgpu::IndexFormat::Uint32);
        let batches = data.batches.iter().zip(&self.lists.batch_draws);
        for (index, (batch, own)) in batches.enumerate() {
            let wanted = wanted.map_or(u16::MAX, |wanted| wanted[index]);
            if wanted != 0 && choose(batch) {
                for draw in own.drawn(copies) {
                    let lod = draw - own.whole.start;
                    if own.whole.contains(&draw) && wanted >> lod & 1 == 0 {
                        continue;
                    }
                    let offset = (first_draw + draw) * DRAW_LENGTH * 4;
                    pass.draw_indexed_indirect(draws, offset as u64);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use glam::vec3;

    /// Also right at a small object, inside a large one and far from a huge one.
    #[test]
    fn distances_are_never_mistaken() {
        for still in [0.05_f32, 1.0, 7.0, 700.0] {
            let ball = Ball {
                batch: 0,
                center: vec3(3.0, 1.0, -2.0),
                radius: still * 1.001 + 0.001,
                scale: 1.0,
            };
            for step in 0..2000 {
                let far = (step as f32 / 500.0).powi(3) * still;
                let eye = ball.center + Vec3::X * far;
                // As in cull.wgsl.
                let found = (ball.center.distance(eye) - still).max(0.0);
                let [least, most] = ball.distances(eye);
                assert!(least <= found && found <= most, "{still}, {far}");
                assert!(far > still || least == 0.0, "{still}, {far}");
            }
        }
    }

    #[test]
    fn planes_keep_what_the_camera_sees() {
        let camera = Camera::new(Vec3::ZERO, Vec3::NEG_Z);
        let planes = planes(camera.view_projection(1.0));
        let inside = |point: Vec3| {
            planes
                .iter()
                .all(|plane| plane.dot(point.extend(1.0)) >= 0.0)
        };
        assert!(inside(vec3(0.0, 0.0, -10.0)));
        assert!(inside(vec3(0.0, 0.0, -1.0e6)));
        assert!(!inside(vec3(0.0, 0.0, 10.0)));
        assert!(!inside(vec3(20.0, 0.0, -10.0)));
        assert!(!inside(vec3(0.0, -20.0, -10.0)));
    }
}
