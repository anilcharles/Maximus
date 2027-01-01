//! Decides on the graphics card what each view has to draw.
//!
//! A view is anything the scene is drawn from: the camera, each part of the sun's shadow, and the
//! sides of the lamps that cast shadows.
//! A compute pass goes through all objects and makes a list of the visible ones for each view.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec4};
use wgpu::BufferUsages as Usage;

use crate::{
    gfx, lamp_shadows,
    mesh::MAX_LODS,
    profiler::Profiler,
    scene_data::SceneData,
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
    /// The largest error that can't be seen: x for each meter from the camera, plus y.
    detail: Vec4,
    /// See `shadows::kept`. What is completely in there isn't drawn.
    kept: Vec4,
    padding: [Vec4; 4],
}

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
}

pub struct Visibility {
    views: wgpu::Buffer,
    pipeline: wgpu::ComputePipeline,
    late: wgpu::ComputePipeline,
    lists: Lists,
}

/// The lists of visible objects, which depend on what is in the scene.
struct Lists {
    draw_buffer: wgpu::Buffer,
    /// `draw_buffer` before any object has been found to be visible.
    empty_draws: Vec<u32>,
    draws_per_view: usize,
    /// The first draw of each batch, and how many versions its mesh has.
    batch_draws: Vec<(usize, usize)>,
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
            });
            batch_draws.push((draws.len(), mesh.lods.len()));
            for _ in &mesh.lods {
                draws.push(slots);
                slots += object_count;
            }
        }
        // Most scenes have fewer lamps than can cast shadows. Nothing is ever put in the lists of the
        // others, and with many objects they would take far more memory than the objects.
        let lamps = (data.light_count as usize).min(lamp_shadows::LAMPS) * lamp_shadows::FACES;
        let mut lists = 0;
        let mut empty_draws: Vec<u32> = Vec::with_capacity(VIEWS * draws.len() * DRAW_LENGTH);
        for view in 0..VIEWS {
            let is_used = view < FIRST_LAMP_VIEW + lamps || view == LATE;
            let first = lists * u32::from(is_used) * slots;
            empty_draws.extend(draws.iter().flat_map(|slot| [0, 0, 0, 0, first + slot]));
            lists += u32::from(is_used);
        }
        let infos = gfx::buffer(device, "mesh infos", &infos, Usage::STORAGE);
        let draw_buffer = gfx::buffer(
            device,
            "draws",
            &empty_draws,
            Usage::STORAGE | Usage::INDIRECT | Usage::COPY_DST | Usage::COPY_SRC,
        );
        let visible = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("visible objects"),
            size: (u64::from(slots) * u64::from(lists) * 4).max(4),
            usage: Usage::STORAGE,
            mapped_at_creation: false,
        });
        // New buffers are empty: nothing was seen yet.
        let seen = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("seen objects"),
            size: (u64::from(data.object_count) * 4).max(4),
            usage: Usage::STORAGE,
            mapped_at_creation: false,
        });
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
            ],
        );
        let mut lists = Self {
            draw_buffer,
            empty_draws,
            draws_per_view: draws.len(),
            batch_draws,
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
        for (batch, (first, _)) in data.batches.iter().zip(&self.batch_draws) {
            let mesh = &data.meshes[batch.mesh];
            for (lod, (indices, _)) in mesh.lods.iter().enumerate() {
                for view in 0..VIEWS {
                    let at = (view * self.draws_per_view + first + lod) * DRAW_LENGTH;
                    self.empty_draws[at] = indices.len() as u32;
                    self.empty_draws[at + 2] = indices.start;
                    self.empty_draws[at + 3] = mesh.vertices.start;
                }
            }
        }
    }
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
    }

    /// Call when meshes are somewhere else in the same buffers.
    pub fn meshes_moved(&mut self, queue: &wgpu::Queue, data: &SceneData) {
        self.lists.find_meshes(data);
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

    /// What shaders know about each batch of objects.
    pub fn infos(&self) -> wgpu::BindingResource<'_> {
        self.lists.infos.as_entire_binding()
    }

    /// The indirect draws of one view, before anything is found to be visible in it.
    pub fn empty_draws(&self) -> &[u32] {
        &self.lists.empty_draws[..self.lists.draws_per_view * DRAW_LENGTH]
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
    pub fn update(
        &self,
        queue: &wgpu::Queue,
        views: [(Mat4, [f32; 3]); VIEWS],
        kept: [Vec4; CASCADES],
        ground_error: f32,
    ) {
        let mut views = views.map(|(view_projection, [per_meter, ground, other])| ViewData {
            view_projection,
            planes: planes(view_projection),
            detail: Vec4::new(per_meter, ground, other, per_meter),
            kept: shadows::kept(None),
            padding: [Vec4::ZERO; 4],
        });
        views[0].detail.w = views[0].detail.x * ground_error;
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
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("cull"),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.compute("cull")),
        });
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
            ],
        );
        let name = "cull late";
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(name),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.compute(name)),
        });
        pass.set_pipeline(&self.late);
        pass.set_bind_group(0, &bindings, &[]);
        pass.dispatch_workgroups(lists.object_count.div_ceil(64), 1, 1);
    }

    /// How many objects and triangles the camera saw in the last frame that was drawn.
    #[cfg(test)]
    pub fn counts(&self, gpu: &crate::gpu::Gpu) -> [u64; 2] {
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: self.lists.draw_buffer.size(),
            usage: Usage::MAP_READ | Usage::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.lists.draw_buffer, 0, &readback, 0, readback.size());
        gpu.queue.submit([encoder.finish()]);
        let numbers: Vec<u32> = bytemuck::pod_collect_to_vec(&gpu.read_buffer(&readback).unwrap());
        let length = self.lists.draws_per_view * DRAW_LENGTH;
        let mut counts = [0; 2];
        for view in [CAMERA, LATE] {
            for draw in numbers[view * length..][..length].chunks(DRAW_LENGTH) {
                counts[0] += u64::from(draw[1]);
                counts[1] += u64::from(draw[1]) * u64::from(draw[0] / 3);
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
        self.draw_with(pass, data, &self.lists.draw_buffer, first, choose);
    }

    /// The same with other draws, in the order of `empty_draws`, that start at `first_draw`.
    pub fn draw_with(
        &self,
        pass: &mut wgpu::RenderPass,
        data: &SceneData,
        draws: &wgpu::Buffer,
        first_draw: usize,
        choose: impl Fn(&crate::scene_data::Batch) -> bool,
    ) {
        pass.set_vertex_buffer(0, data.vertices.slice(..));
        pass.set_index_buffer(data.indices.slice(..), wgpu::IndexFormat::Uint32);
        for (batch, (first, count)) in data.batches.iter().zip(&self.lists.batch_draws) {
            if choose(batch) {
                for draw in *first..first + count {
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
    use glam::{Vec3, vec3};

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
