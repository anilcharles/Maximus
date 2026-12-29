//! Decides on the graphics card what each view has to draw.
//!
//! A view is anything the scene is drawn from: the camera, and each part of the sun's shadow.
//! A compute pass goes through all objects and makes a list of the visible ones for each view.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec4};
use wgpu::BufferUsages as Usage;

use crate::{gfx, profiler::Profiler, scene_data::SceneData, shadows::CASCADES};

/// The camera, then the parts of the sun's shadow. Must match `VIEWS` in common.wgsl.
pub const VIEWS: usize = 1 + CASCADES;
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
    padding: [Vec4; 6],
}

/// Must match `MeshInfo` in cull.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeshInfo {
    center: [f32; 3],
    radius: f32,
    /// Which indirect draw this mesh has, and where its list of objects starts.
    draw: u32,
    first_slot: u32,
    padding: [u32; 2],
}

pub struct Visibility {
    views: wgpu::Buffer,
    draws: wgpu::Buffer,
    /// `draws` before any object has been found to be visible.
    empty_draws: Vec<u32>,
    draws_per_view: usize,
    pub visible: wgpu::Buffer,
    object_count: u32,
    pipeline: wgpu::ComputePipeline,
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

impl Visibility {
    pub fn new(device: &wgpu::Device, frame_buffer: &wgpu::Buffer, data: &SceneData) -> Self {
        let object_count = data.object_count;
        let mut infos = vec![MeshInfo::zeroed(); data.meshes.len()];
        let mut empty_draws = Vec::new();
        for view in 0..VIEWS as u32 {
            for (draw, batch) in data.batches.iter().enumerate() {
                let mesh = &data.meshes[batch.mesh];
                infos[batch.mesh] = MeshInfo {
                    center: mesh.center.to_array(),
                    radius: mesh.radius,
                    draw: draw as u32,
                    first_slot: batch.objects.start,
                    padding: [0; 2],
                };
                empty_draws.extend([
                    mesh.indices.len() as u32,
                    0,
                    mesh.indices.start,
                    mesh.vertices.start,
                    view * object_count + batch.objects.start,
                ]);
            }
        }
        let infos = gfx::buffer(device, "mesh infos", &infos, Usage::STORAGE);
        let views = gfx::buffer(
            device,
            "views",
            &[ViewData::zeroed(); VIEWS],
            Usage::UNIFORM | Usage::COPY_DST,
        );
        let draws = gfx::buffer(
            device,
            "draws",
            &empty_draws,
            Usage::STORAGE | Usage::INDIRECT | Usage::COPY_DST,
        );
        let visible = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("visible objects"),
            size: (u64::from(object_count) * VIEWS as u64 * 4).max(4),
            usage: Usage::STORAGE,
            mapped_at_creation: false,
        });
        let module = gfx::shader(device, "cull", include_str!("shaders/cull.wgsl"));
        let pipeline = gfx::compute_pipeline(device, "cull", &module, "main");
        let bindings = gfx::bind(
            device,
            &pipeline.get_bind_group_layout(0),
            &[
                (0, frame_buffer.as_entire_binding()),
                (1, data.objects.as_entire_binding()),
                (2, infos.as_entire_binding()),
                (3, views.as_entire_binding()),
                (4, draws.as_entire_binding()),
                (5, visible.as_entire_binding()),
            ],
        );
        Self {
            views,
            draws,
            empty_draws,
            draws_per_view: data.batches.len(),
            visible,
            object_count,
            pipeline,
            bindings,
        }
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

    pub fn update(&self, queue: &wgpu::Queue, views: [Mat4; VIEWS]) {
        let views = views.map(|view_projection| ViewData {
            view_projection,
            planes: planes(view_projection),
            padding: [Vec4::ZERO; 6],
        });
        queue.write_buffer(&self.views, 0, bytemuck::cast_slice(&views));
        queue.write_buffer(&self.draws, 0, bytemuck::cast_slice(&self.empty_draws));
    }

    /// Makes the lists of visible objects.
    pub fn cull(&self, encoder: &mut wgpu::CommandEncoder, profiler: &mut Option<&mut Profiler>) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("cull"),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.compute("cull")),
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bindings, &[]);
        pass.dispatch_workgroups(self.object_count.div_ceil(64), 1, 1);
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
        for (index, batch) in data.batches.iter().enumerate() {
            if choose(batch) {
                let draw = view * self.draws_per_view + index;
                pass.draw_indexed_indirect(&self.draws, (draw * DRAW_LENGTH * 4) as u64);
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
