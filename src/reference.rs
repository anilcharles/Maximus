//! Makes the pictures that techniques are compared with, by following light through the scene.
//!
//! This uses ray queries. On a Mac without ray tracing hardware they run in software, which is
//! slow but gives the same picture.

use std::error::Error;

use crate::{
    gfx::{self, view},
    gpu::Gpu,
    renderer::{Frame, Renderer},
    scene_data,
};

/// What rays can hit. Must match the masks in path_trace.wgsl.
const GLOWING: u8 = 2;
const NOT_GLOWING: u8 = 1;

pub struct Reference {
    pipeline: wgpu::ComputePipeline,
    bindings: wgpu::BindGroup,
    blases: Vec<wgpu::Blas>,
    tlas: wgpu::Tlas,
}

impl Reference {
    pub fn new(gpu: &Gpu, renderer: &Renderer) -> Result<Self, Box<dyn Error>> {
        let device = &gpu.device;
        if !device
            .features()
            .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
        {
            return Err("reference pictures need a graphics card with ray queries".into());
        }
        let data = renderer.data();
        let blases = create_blases(gpu, renderer);
        // Without this wait, the first picture of a large scene came out empty on Metal.
        gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        let tlas = device.create_tlas(&wgpu::CreateTlasDescriptor {
            label: Some("world"),
            max_instances: renderer.scene.objects.len() as u32,
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        });

        let module = gfx::shader(
            device,
            "path trace",
            include_str!("shaders/path_trace.wgsl"),
        );
        let pipeline = gfx::compute_pipeline(device, "path trace", &module, "main");
        let starts: Vec<[u32; 2]> = data
            .meshes
            .iter()
            .map(|mesh| [mesh.lods[0].0.start, mesh.vertices.start])
            .collect();
        let meshes = gfx::buffer(device, "mesh starts", &starts, wgpu::BufferUsages::STORAGE);
        let total = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("total light"),
            size: u64::from(renderer.size().element_product()) * 16,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let bindings = gfx::bind(
            device,
            &pipeline.get_bind_group_layout(0),
            &[
                (0, renderer.frame_buffer().as_entire_binding()),
                (1, tlas.as_binding()),
                (2, data.objects.as_entire_binding()),
                (3, data.materials.as_entire_binding()),
                (4, meshes.as_entire_binding()),
                (5, data.vertices.as_entire_binding()),
                (6, data.indices.as_entire_binding()),
                (7, data.lights.as_entire_binding()),
                (8, total.as_entire_binding()),
                (9, view(renderer.hdr())),
            ],
        );
        Ok(Self {
            pipeline,
            bindings,
            blases,
            tlas,
        })
    }

    /// Draws a frame to `output`, following `samples` paths of light for each pixel.
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        renderer: &mut Renderer,
        output: &wgpu::TextureView,
        frame: &Frame,
        samples: u32,
    ) -> Result<(), Box<dyn Error>> {
        let mut uniform = renderer.prepare(frame);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        for (index, object) in renderer.scene.objects.iter().enumerate() {
            let glows = renderer.scene.materials[object.material].emission > 0.0;
            let transform = scene_data::rows(object.transform_at(frame.time));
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
        gpu.queue.submit([encoder.finish()]);

        // One submission for each sample, so that no command runs long enough to be stopped.
        for sample in 0..samples {
            uniform.sample = sample;
            renderer.write_frame(&uniform);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            gfx::compute(
                &mut encoder,
                &mut None,
                "path trace",
                &self.pipeline,
                &self.bindings,
                renderer.size().into(),
            );
            gpu.queue.submit([encoder.finish()]);
            gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        }
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        renderer.tonemap(&mut encoder, output, &mut None);
        gpu.queue.submit([encoder.finish()]);
        Ok(())
    }
}

/// Prepares every mesh for tracing rays.
fn create_blases(gpu: &Gpu, renderer: &Renderer) -> Vec<wgpu::Blas> {
    let data = renderer.data();
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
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
            let blas = gpu.device.create_blas(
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
    gpu.queue.submit([encoder.finish()]);
    blases
}
