//! What rays can hit, for shaders that follow light through the scene.
//!
//! This uses ray queries. On a Mac without ray tracing hardware they run in software, which is
//! slower but gives the same result.

use crate::{
    gfx,
    scene::Scene,
    scene_data::{self, SceneData},
};

/// What rays can hit. Must match the masks in rays.wgsl.
const GLOWING: u8 = 2;
const NOT_GLOWING: u8 = 1;

pub struct World {
    blases: Vec<wgpu::Blas>,
    pub tlas: wgpu::Tlas,
    /// Where each mesh starts, and whether it is seen from both sides.
    pub meshes: wgpu::Buffer,
}

impl World {
    pub fn is_possible(device: &wgpu::Device) -> bool {
        let needed = wgpu::Features::EXPERIMENTAL_RAY_QUERY;
        device.features().contains(needed)
    }

    /// Only call this if it is possible.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        data: &SceneData,
    ) -> Self {
        let blases = create_blases(device, queue, data);
        // Without this wait, the first picture of a large scene came out empty on Metal.
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the graphics card stopped");
        let meshes: Vec<[u32; 4]> = data
            .meshes
            .iter()
            .zip(&scene.meshes)
            .map(|(range, mesh)| {
                let two_sided = u32::from(mesh.two_sided);
                [range.lods[0].0.start, range.vertices.start, two_sided, 0]
            })
            .collect();
        Self {
            blases,
            tlas: device.create_tlas(&wgpu::CreateTlasDescriptor {
                label: Some("world"),
                max_instances: scene.objects.len().max(1) as u32,
                flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                update_mode: wgpu::AccelerationStructureUpdateMode::Build,
            }),
            meshes: gfx::buffer(device, "meshes", &meshes, wgpu::BufferUsages::STORAGE),
        }
    }

    /// Puts every object where it is at `time`. With `only_moving`, the others are still right.
    pub fn place(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        time: f32,
        only_moving: bool,
    ) {
        for (index, object) in scene.objects.iter().enumerate() {
            if only_moving && object.motion.is_none() {
                continue;
            }
            let glows = scene.materials[object.material].emission > 0.0;
            let transform = scene_data::rows(object.transform_at(time));
            self.tlas[index] = Some(wgpu::TlasInstance::new(
                &self.blases[object.mesh],
                bytemuck::cast(transform),
                index as u32,
                if glows { GLOWING } else { NOT_GLOWING },
                0,
                wgpu::AccelerationStructureInstanceFlags::empty(),
            ));
        }
        encoder.build_acceleration_structures([], [&self.tlas]);
    }
}

/// Prepares every mesh for tracing rays.
fn create_blases(device: &wgpu::Device, queue: &wgpu::Queue, data: &SceneData) -> Vec<wgpu::Blas> {
    let mut encoder = device.create_command_encoder(&Default::default());
    let blases = data
        .meshes
        .iter()
        .map(|mesh| {
            let indices = &mesh.lods[0].0;
            let size = wgpu::BlasTriangleGeometrySizeDescriptor {
                vertex_format: wgpu::VertexFormat::Float32x3,
                vertex_count: mesh.vertices.len() as u32,
                index_format: Some(wgpu::IndexFormat::Uint32),
                index_count: Some(indices.len() as u32),
                flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
            };
            let blas = device.create_blas(
                &wgpu::CreateBlasDescriptor {
                    label: Some("mesh"),
                    flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                    update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                },
                wgpu::BlasGeometrySizeDescriptors::Triangles {
                    descriptors: vec![size.clone()],
                },
            );
            encoder.build_acceleration_structures(
                [&wgpu::BlasBuildEntry {
                    blas: &blas,
                    geometry: wgpu::BlasGeometries::TriangleGeometries(vec![
                        wgpu::BlasTriangleGeometry {
                            size: &size,
                            vertex_buffer: &data.vertices,
                            first_vertex: mesh.vertices.start,
                            vertex_stride: size_of::<crate::mesh::Vertex>() as u64,
                            index_buffer: Some(&data.indices),
                            first_index: Some(indices.start),
                            transform_buffer: None,
                            transform_buffer_offset: None,
                        },
                    ]),
                }],
                [],
            );
            blas
        })
        .collect();
    queue.submit([encoder.finish()]);
    blases
}
