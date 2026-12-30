//! Decides on the graphics card what each view has to draw.
//!
//! A view is anything the scene is drawn from: the camera, each part of the sun's shadow, and the
//! sides of the lamps that cast shadows.
//! A compute pass goes through all objects and makes a list of the visible ones for each view.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec4};
use wgpu::BufferUsages as Usage;

use crate::{gfx, lamp_shadows, profiler::Profiler, scene_data::SceneData, shadows::CASCADES};

/// The camera, then the parts of the sun's shadow, then the sides of lamps. Must match `VIEWS` in
/// common.wgsl.
pub const VIEWS: usize = FIRST_LAMP_VIEW + lamp_shadows::VIEWS;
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
    padding: [Vec4; 5],
}

/// Must match `MeshInfo` in cull.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeshInfo {
    center: [f32; 3],
    radius: f32,
    /// Which indirect draw this mesh has, and where its list of objects starts. Its simpler
    /// versions have the draws and lists after that.
    draw: u32,
    first_slot: u32,
    /// How many objects have this mesh, and so how long each list is.
    object_count: u32,
    lod_count: u32,
    /// How far each version is from the full mesh.
    errors: [f32; 8],
}

pub struct Visibility {
    views: wgpu::Buffer,
    pipeline: wgpu::ComputePipeline,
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
    /// The numbers of the visible objects of each view, for each draw.
    visible: wgpu::Buffer,
    infos: wgpu::Buffer,
    bindings: wgpu::BindGroup,
}

/// The sides of what a view can see. From "Fast Extraction of Viewing Frustum Planes from the
/// World-View-Projection Matrix" (Gribb and Hartmann, 2001).
fn planes(view_projection: Mat4) -> [Vec4; 6] {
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
        old: Option<(&wgpu::Queue, &Self)>,
    ) -> (Self, bool) {
        let mut infos = vec![MeshInfo::zeroed(); data.meshes.len()];
        let mut batch_draws = Vec::new();
        // For one view: the mesh, the version and the first slot of each draw.
        let mut draws = Vec::new();
        let mut slots = 0;
        for batch in &data.batches {
            let mesh = &data.meshes[batch.mesh];
            let object_count = batch.objects.len() as u32;
            let mut errors = [0.0; 8];
            for (error, (_, known)) in errors.iter_mut().zip(&mesh.lods) {
                *error = *known;
            }
            infos[batch.mesh] = MeshInfo {
                center: mesh.center.to_array(),
                radius: mesh.radius,
                draw: draws.len() as u32,
                first_slot: slots,
                object_count,
                lod_count: mesh.lods.len() as u32,
                errors,
            };
            batch_draws.push((draws.len(), mesh.lods.len()));
            for (indices, _) in &mesh.lods {
                draws.push((indices.clone(), mesh.vertices.start, slots));
                slots += object_count;
            }
        }
        // Room to spare, so that objects can come and go without new buffers.
        let room = |needed: usize, known: Option<&wgpu::Buffer>, size: usize| {
            let known = known.map_or(0, |buffer| buffer.size() as usize / size);
            needed.max(1).next_power_of_two().max(known)
        };
        let old_lists = old.map(|(_, lists)| lists);
        let draw_size = VIEWS * DRAW_LENGTH * 4;
        let draws_per_view = room(draws.len(), old_lists.map(|l| &l.draw_buffer), draw_size);
        let slots_per_view = room(slots as usize, old_lists.map(|l| &l.visible), VIEWS * 4);
        let spare = (0..draws_per_view - draws.len()).map(|_| (0..0, 0, 0));
        draws.extend(spare);
        let slots = slots_per_view as u32;
        let empty_draws: Vec<u32> = (0..VIEWS as u32)
            .flat_map(|view| draws.iter().map(move |draw| (view, draw)))
            .flat_map(|(view, (indices, first_vertex, first_slot))| {
                let count = indices.len() as u32;
                [
                    count,
                    0,
                    indices.start,
                    *first_vertex,
                    view * slots + first_slot,
                ]
            })
            .collect();
        // The buffers that are there, if everything fits.
        let kept = old.filter(|(_, lists)| {
            lists.empty_draws.len() == empty_draws.len()
                && lists.visible.size() == (slots_per_view * VIEWS * 4) as u64
        });
        let new = kept.is_none();
        let (infos, draw_buffer, visible) = match kept {
            Some((queue, lists)) => {
                queue.write_buffer(&lists.infos, 0, bytemuck::cast_slice(&infos));
                (
                    lists.infos.clone(),
                    lists.draw_buffer.clone(),
                    lists.visible.clone(),
                )
            }
            None => (
                gfx::buffer(
                    device,
                    "mesh infos",
                    &infos,
                    Usage::STORAGE | Usage::COPY_DST,
                ),
                gfx::buffer(
                    device,
                    "draws",
                    &empty_draws,
                    Usage::STORAGE | Usage::INDIRECT | Usage::COPY_DST,
                ),
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("visible objects"),
                    size: (slots_per_view * VIEWS * 4) as u64,
                    usage: Usage::STORAGE,
                    mapped_at_creation: false,
                }),
            ),
        };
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
            ],
        );
        let lists = Self {
            draw_buffer,
            empty_draws,
            draws_per_view,
            batch_draws,
            visible,
            infos,
            bindings,
        };
        (lists, new)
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
            lists: Lists::new(device, &pipeline, &views, frame_buffer, data, None).0,
            views,
            pipeline,
        }
    }

    /// Call when `data` has other objects, or new buffers. Returns true if `visible` is a new
    /// buffer afterwards.
    pub fn objects_changed(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame_buffer: &wgpu::Buffer,
        data: &SceneData,
    ) -> bool {
        let old = Some((queue, &self.lists));
        let (lists, new) = Lists::new(device, &self.pipeline, &self.views, frame_buffer, data, old);
        self.lists = lists;
        new
    }

    /// The numbers of the visible objects.
    pub fn visible(&self) -> wgpu::BindingResource<'_> {
        self.lists.visible.as_entire_binding()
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
    pub fn update(&self, queue: &wgpu::Queue, views: [(Mat4, [f32; 2]); VIEWS]) {
        let views = views.map(|(view_projection, [per_meter, always])| ViewData {
            view_projection,
            planes: planes(view_projection),
            detail: Vec4::new(per_meter, always, 0.0, 0.0),
            padding: [Vec4::ZERO; 5],
        });
        queue.write_buffer(&self.views, 0, bytemuck::cast_slice(&views));
        queue.write_buffer(
            &self.lists.draw_buffer,
            0,
            bytemuck::cast_slice(&self.lists.empty_draws),
        );
    }

    /// Makes the lists of visible objects.
    pub fn cull(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        object_count: u32,
        profiler: &mut Option<&mut Profiler>,
    ) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("cull"),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.compute("cull")),
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.lists.bindings, &[]);
        pass.dispatch_workgroups(object_count.div_ceil(64), 1, 1);
    }

    /// Draws the visible objects of a view. `choose` picks which meshes to draw.
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass,
        data: &SceneData,
        view: usize,
        choose: impl Fn(&crate::scene_data::Batch) -> bool,
    ) {
        pass.set_vertex_buffer(0, data.vertices.slice(..));
        pass.set_index_buffer(data.indices.slice(..), wgpu::IndexFormat::Uint32);
        for (batch, (first, count)) in data.batches.iter().zip(&self.lists.batch_draws) {
            if choose(batch) {
                for draw in *first..first + count {
                    let offset = (view * self.lists.draws_per_view + draw) * DRAW_LENGTH * 4;
                    pass.draw_indexed_indirect(&self.lists.draw_buffer, offset as u64);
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
