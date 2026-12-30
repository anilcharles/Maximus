//! A prototype of virtualized geometry, kept apart from the renderer: `docs/virtualized-geometry.md`.
//!
//! Every mesh is cut into clusters of up to 128 triangles. Neighbouring clusters are simplified
//! together, again and again, which gives a graph of clusters from exact to coarse. For every
//! picture the graphics card picks clusters from it, each just exact enough for its distance. From
//! "A Deep Dive into Nanite Virtualized Geometry" (Karis et al., 2021), but without its software
//! rasterizer, which needs 64-bit atomics that an M1 doesn't have.

mod aggregate;

use std::{
    error::Error,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

use bytemuck::{Pod, Zeroable};
use glam::{UVec2, Vec3, Vec4, uvec2};
use wgpu::{BufferUsages as Usage, TextureFormat as Format, TextureUsages};

use crate::{
    animation::Moves,
    bench::{self, Stats},
    camera::Camera,
    document::{Document, Library},
    gfx::{self, view},
    gpu::Gpu,
    mesh::{Mesh, Vertex},
    picture::{self, Canvas},
    profiler::Profiler,
    renderer::{Frame, Renderer},
    scene::Scene,
    scenes,
    settings::Settings,
    visibility,
};

/// The most triangles, and vertices, of a cluster. Must match `TRIANGLES` in shared.wgsl.
const TRIANGLES: usize = 128;
/// Must match `CHUNK` in shared.wgsl.
const CHUNK: usize = 64;
/// How many clusters can be drawn at once: half of them solid, half with holes or two sides.
const MOST_VISIBLE: u64 = 1 << 21;
/// A dispatch can't have more groups than this.
const MOST_CHUNKS: u64 = 65_535;
/// The numbers of `Arguments` in shared.wgsl.
const ARGUMENTS: usize = 11;

const SIZE: UVec2 = uvec2(2560, 1440);
/// Without a graphics card, only to see that it works.
const SOFTWARE_SIZE: UVec2 = uvec2(1280, 720);

/// Must match `Cluster` in shared.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ClusterData {
    bounds: [f32; 4],
    own_ball: [f32; 4],
    parent_ball: [f32; 4],
    own_error: f32,
    parent_error: f32,
    first: u32,
    counts: u32,
}

impl ClusterData {
    fn triangles(&self) -> usize {
        (self.counts >> 16) as usize
    }
}

/// Must match `ClusteredMesh` in shared.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeshData {
    bounds: [f32; 4],
    first_cluster: u32,
    cluster_count: u32,
    kind: u32,
    padding: u32,
}

/// Must match `Params` in shared.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    planes: [Vec4; 6],
    error_per_meter: f32,
    show_clusters: u32,
    padding: [u32; 2],
}

/// The clusters of one mesh, from exact to coarse.
#[derive(Default)]
struct Clusters {
    clusters: Vec<ClusterData>,
    /// For each cluster the numbers of its vertices, then three corners packed into each triangle.
    data: Vec<u32>,
    /// Vertices that the mesh doesn't have. Their numbers come after those of the mesh.
    vertices: Vec<Vertex>,
    uvs: Vec<[f32; 2]>,
}

fn ball(bounds: &meshopt::ClodBounds) -> [f32; 4] {
    let [x, y, z] = bounds.center;
    [x, y, z, bounds.radius]
}

impl Clusters {
    fn new(mesh: &Mesh) -> Self {
        aggregate::build(mesh).unwrap_or_else(|| Self::of_surface(mesh))
    }

    fn of_surface(mesh: &Mesh) -> Self {
        let bytes: &[u8] = bytemuck::cast_slice(&mesh.vertices);
        let vertices = meshopt::VertexDataAdapter::new(bytes, size_of::<Vertex>(), 0)
            .expect("vertices start with their position");
        // The direction, and the place on the images. Those of a mesh without images are zero.
        let attributes: Vec<[f32; 5]> = (mesh.vertices.iter().enumerate())
            .map(|(index, vertex)| {
                let [x, y, z] = vertex.normal;
                let [u, v] = mesh.uvs.get(index).copied().unwrap_or_default();
                [x, y, z, u, v]
            })
            .collect();
        let input = meshopt::ClodMesh {
            vertex_attributes: attributes.as_flattened(),
            vertex_attributes_stride: size_of::<[f32; 5]>(),
            attribute_weights: &[0.5, 0.5, 0.5, 0.5, 0.5],
            // Where images have a seam, both sides stay together.
            attribute_protect_mask: 0b11000,
            ..meshopt::ClodMesh::new(&mesh.indices, &vertices)
        };
        let config = meshopt::clod_default_config(TRIANGLES);
        let mut out = Self::default();
        let mut groups: Vec<meshopt::ClodBounds> = Vec::new();
        meshopt::clod_build(config, &input, |group, clusters| {
            for cluster in clusters {
                // The group that this cluster is a simpler version of. The most exact have none.
                let own = usize::try_from(cluster.refined).ok().map(|i| groups[i]);
                let (numbers, corners) = meshopt::clod_local_indices(cluster.indices);
                out.clusters.push(ClusterData {
                    bounds: ball(&cluster.bounds),
                    own_ball: own.as_ref().map_or([0.0; 4], ball),
                    parent_ball: ball(&group.simplified),
                    own_error: own.map_or(0.0, |own| own.error),
                    parent_error: group.simplified.error,
                    first: out.data.len() as u32,
                    counts: numbers.len() as u32 | ((corners.len() / 3) as u32) << 16,
                });
                out.data.extend(numbers);
                let triangles = corners.as_chunks::<3>().0;
                out.data.extend(
                    triangles
                        .iter()
                        .map(|&[a, b, c]| u32::from_le_bytes([a, b, c, 0])),
                );
            }
            groups.push(group.simplified);
            groups.len() as i32 - 1
        });
        out
    }

    /// The clusters that together are the whole mesh, no further than `error` from the real one.
    fn cut(&self, error: f32) -> impl Iterator<Item = &ClusterData> {
        let fits = move |c: &&ClusterData| c.own_error <= error && c.parent_error > error;
        self.clusters.iter().filter(fits)
    }

    fn triangles(&self, error: f32) -> usize {
        self.cut(error).map(ClusterData::triangles).sum()
    }
}

/// Uses all cores, because a detailed mesh takes a while.
fn build_all(meshes: &[Arc<Mesh>]) -> Vec<Clusters> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..cores {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(mesh) = meshes.get(index) else {
                        return;
                    };
                    let clusters = Clusters::new(mesh);
                    done.lock()
                        .expect("no thread stopped")
                        .push((index, clusters));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("no thread stopped");
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, clusters)| clusters).collect()
}

/// Reads the numbers that the graphics card counted: see `Arguments` in shared.wgsl.
struct Counts {
    clusters: [u32; 2],
    triangles: u32,
    lost: u32,
}

struct Virtualized {
    params: wgpu::Buffer,
    arguments: wgpu::Buffer,
    /// How many groups of `cull_clusters` to run.
    dispatch: wgpu::Buffer,
    empty_arguments: [u32; ARGUMENTS],
    readback: wgpu::Buffer,
    /// `cull_objects`, `count_chunks` and `cull_clusters`.
    cull: [(wgpu::ComputePipeline, wgpu::BindGroup); 3],
    /// For clusters that are solid, and for the others.
    draw: [(wgpu::RenderPipeline, wgpu::BindGroup); 2],
    material: (wgpu::ComputePipeline, wgpu::BindGroup),
    visibility_buffer: wgpu::TextureView,
    depth: wgpu::TextureView,
    /// Bytes of clusters, their triangles and their vertices.
    memory: u64,
}

impl Virtualized {
    /// Call after the renderer has the size that is drawn at.
    fn new(gpu: &Gpu, renderer: &Renderer, all: &[Clusters]) -> Self {
        let device = &gpu.device;
        let scene = &renderer.scene;
        let data = renderer.data();
        let (mut clusters, mut numbers, mut meshes) = (Vec::new(), Vec::new(), Vec::new());
        let (mut vertices, mut uvs) = (Vec::new(), Vec::new());
        for ((own, mesh), source) in all.iter().zip(&data.meshes).zip(&scene.meshes) {
            let [x, y, z] = mesh.center.to_array();
            // Pieces that have grown can reach out of the mesh.
            let grown = own.clusters.iter().filter(|_| !own.vertices.is_empty());
            let reach = grown.map(|cluster| {
                let [x, y, z, radius] = cluster.bounds;
                mesh.center.distance(Vec3::new(x, y, z)) + radius
            });
            meshes.push(MeshData {
                bounds: [x, y, z, reach.fold(mesh.radius, f32::max)],
                first_cluster: clusters.len() as u32,
                cluster_count: own.clusters.len() as u32,
                kind: 0,
                padding: 0,
            });
            let first = numbers.len() as u32;
            clusters.extend(own.clusters.iter().map(|cluster| ClusterData {
                first: cluster.first + first,
                ..*cluster
            }));
            let first_vertex = vertices.len() as u32;
            vertices.extend_from_slice(&source.vertices);
            vertices.extend_from_slice(&own.vertices);
            uvs.extend_from_slice(&source.uvs);
            uvs.resize(first_vertex as usize + source.vertices.len(), [0.0; 2]);
            uvs.extend_from_slice(&own.uvs);
            // The number of each vertex among those of all meshes.
            numbers.extend_from_slice(&own.data);
            for cluster in &own.clusters {
                let start = (first + cluster.first) as usize;
                for number in &mut numbers[start..start + (cluster.counts & 0xffff) as usize] {
                    *number += first_vertex;
                }
            }
        }
        for batch in &data.batches {
            meshes[batch.mesh].kind = u32::from(batch.two_sided || batch.cutout);
        }
        let chunk_count: u64 = (scene.objects.iter())
            .map(|object| u64::from(meshes[object.mesh].cluster_count).div_ceil(CHUNK as u64))
            .sum();
        let storage = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: Usage::STORAGE,
                mapped_at_creation: false,
            })
        };
        let chunks = storage("chunks", chunk_count.clamp(1, MOST_CHUNKS) * 8);
        let visible = storage("visible clusters", MOST_VISIBLE * 8);
        let clusters = gfx::buffer(device, "clusters", &clusters, Usage::STORAGE);
        let numbers = gfx::buffer(device, "cluster data", &numbers, Usage::STORAGE);
        let vertices = gfx::buffer(device, "cluster vertices", &vertices, Usage::STORAGE);
        let uvs = gfx::buffer(device, "cluster uvs", &uvs, Usage::STORAGE);
        let meshes = gfx::buffer(device, "clustered meshes", &meshes, Usage::STORAGE);
        let params = gfx::buffer(
            device,
            "params",
            &[Params::zeroed()],
            Usage::UNIFORM | Usage::COPY_DST,
        );
        let mut empty_arguments = [0; ARGUMENTS];
        for (kind, draw) in empty_arguments[..8]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .enumerate()
        {
            let first = kind as u32 * (MOST_VISIBLE / 2) as u32;
            *draw = [TRIANGLES as u32 * 3, 0, 0, first];
        }
        let arguments = gfx::buffer(
            device,
            "arguments",
            &empty_arguments,
            Usage::STORAGE | Usage::INDIRECT | Usage::COPY_DST | Usage::COPY_SRC,
        );
        let dispatch = gfx::buffer(
            device,
            "dispatch",
            &[[0u32; 4]],
            Usage::STORAGE | Usage::INDIRECT,
        );
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("arguments readback"),
            size: arguments.size(),
            usage: Usage::MAP_READ | Usage::COPY_DST,
            mapped_at_creation: false,
        });

        let size = renderer.size().into();
        let target = |label, format| {
            gfx::texture(
                device,
                label,
                size,
                format,
                TextureUsages::RENDER_ATTACHMENT,
            )
        };
        let visibility_buffer = target("visibility buffer", Format::R32Uint);
        let depth = target("visibility depth", Format::Depth32Float);

        let frame = renderer.frame_buffer().as_entire_binding();
        let module = shader(device, "virtualized culling", &[CULL]);
        let cull_resources = [
            (0, frame.clone()),
            (1, data.objects.as_entire_binding()),
            (2, meshes.as_entire_binding()),
            (3, params.as_entire_binding()),
            (4, chunks.as_entire_binding()),
            (5, arguments.as_entire_binding()),
            (6, clusters.as_entire_binding()),
            (7, visible.as_entire_binding()),
            (8, dispatch.as_entire_binding()),
        ];
        let cull = [
            ("cull_objects", &[1, 2, 3, 4, 5][..]),
            ("count_chunks", &[4, 5, 8]),
            ("cull_clusters", &[0, 1, 2, 3, 4, 5, 6, 7]),
        ]
        .map(|(entry, used)| {
            let pipeline = gfx::compute_pipeline(device, entry, &module, entry);
            let bindings = bind_used(
                device,
                &pipeline.get_bind_group_layout(0),
                &cull_resources,
                used,
            );
            (pipeline, bindings)
        });

        let resources = [
            (0, frame),
            (1, data.objects.as_entire_binding()),
            (2, clusters.as_entire_binding()),
            (3, visible.as_entire_binding()),
            (4, numbers.as_entire_binding()),
            (5, vertices.as_entire_binding()),
            (6, uvs.as_entire_binding()),
            (7, data.materials.as_entire_binding()),
            (8, view(&data.colors)),
            (9, view(&data.values)),
            (10, wgpu::BindingResource::Sampler(&data.image_sampler)),
            (11, view(&visibility_buffer)),
            (12, view(renderer.hdr())),
            (13, params.as_entire_binding()),
        ];
        let module = shader(device, "visibility buffer", &[GEOMETRY]);
        let draw = [
            (
                Some(wgpu::Face::Back),
                "fs_main",
                &[0, 1, 2, 3, 4, 5, 6][..],
            ),
            (None, "fs_cutout", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 10]),
        ]
        .map(|(cull_mode, entry, used)| {
            let pipeline = draw_pipeline(device, &module, cull_mode, entry);
            let layout = pipeline.get_bind_group_layout(0);
            let bindings = bind_used(device, &layout, &resources, used);
            (pipeline, bindings)
        });
        let module = shader(device, "visible materials", &[GEOMETRY, MATERIAL]);
        let pipeline = gfx::compute_pipeline(device, "visible materials", &module, "main");
        let layout = pipeline.get_bind_group_layout(0);
        let material = gfx::bind(device, &layout, &resources);
        Self {
            memory: [&clusters, &numbers, &vertices, &uvs]
                .map(wgpu::Buffer::size)
                .iter()
                .sum(),
            params,
            dispatch,
            arguments,
            empty_arguments,
            readback,
            cull,
            draw,
            material: (pipeline, material),
            visibility_buffer,
            depth,
        }
    }

    /// Draws a frame to `output`. Clusters may differ from the real surface by `pixels` in the
    /// picture.
    fn draw(
        &self,
        gpu: &Gpu,
        renderer: &mut Renderer,
        output: &wgpu::TextureView,
        frame: &Frame,
        (pixels, show_clusters): (f32, bool),
        mut profiler: Option<&mut Profiler>,
    ) {
        renderer.prepare(frame);
        let size = renderer.size().as_vec2();
        let aspect = size.x / size.y;
        let params = Params {
            planes: visibility::planes(frame.camera.view_projection(aspect)),
            error_per_meter: pixels * 2.0 * frame.camera.slopes(aspect).y / size.y,
            show_clusters: u32::from(show_clusters),
            padding: [0; 2],
        };
        gpu.queue
            .write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        let empty = bytemuck::bytes_of(&self.empty_arguments);
        gpu.queue.write_buffer(&self.arguments, 0, empty);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        if let Some(profiler) = &mut profiler {
            profiler.start_frame();
        }
        let names = ["cull objects", "count chunks", "cull clusters"];
        for (name, (pipeline, bindings)) in names.into_iter().zip(&self.cull) {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(name),
                timestamp_writes: profiler.as_mut().map(|profiler| profiler.compute(name)),
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bindings, &[]);
            match name {
                "cull objects" => {
                    pass.dispatch_workgroups(renderer.data().object_count.div_ceil(64), 1, 1);
                }
                "count chunks" => pass.dispatch_workgroups(1, 1, 1),
                _ => pass.dispatch_workgroups_indirect(&self.dispatch, 0),
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("visibility buffer"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.visibility_buffer,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: profiler
                    .as_mut()
                    .map(|profiler| profiler.render("visibility buffer")),
                ..Default::default()
            });
            for (kind, (pipeline, bindings)) in self.draw.iter().enumerate() {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, bindings, &[]);
                pass.draw_indirect(&self.arguments, kind as u64 * 16);
            }
        }
        let (pipeline, bindings) = &self.material;
        gfx::compute(
            &mut encoder,
            &mut profiler,
            "materials",
            pipeline,
            bindings,
            renderer.size().into(),
        );
        renderer.tonemap(&mut encoder, output, &mut profiler);
        if let Some(profiler) = profiler {
            profiler.end_frame(&mut encoder);
        }
        gpu.queue.submit([encoder.finish()]);
    }

    /// What the last frame drew.
    fn counts(&self, gpu: &Gpu) -> Result<Counts, Box<dyn Error>> {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.arguments, 0, &self.readback, 0, self.arguments.size());
        gpu.queue.submit([encoder.finish()]);
        let numbers: Vec<u32> = bytemuck::pod_collect_to_vec(&gpu.read_buffer(&self.readback)?);
        Ok(Counts {
            clusters: [numbers[1], numbers[5]],
            triangles: numbers[9],
            lost: numbers[10],
        })
    }
}

const CULL: &str = include_str!("virtualized_geometry/cull.wgsl");
const GEOMETRY: &str = include_str!("virtualized_geometry/geometry.wgsl");
const MATERIAL: &str = include_str!("virtualized_geometry/material.wgsl");

fn shader(device: &wgpu::Device, label: &str, parts: &[&str]) -> wgpu::ShaderModule {
    let shared = include_str!("virtualized_geometry/shared.wgsl");
    gfx::shader(device, label, &format!("{shared}{}", parts.concat()))
}

/// Binds those of `resources` that a pipeline uses. It has no place for the others.
fn bind_used(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    resources: &[(u32, wgpu::BindingResource)],
    used: &[u32],
) -> wgpu::BindGroup {
    let used: Vec<_> = resources
        .iter()
        .filter(|(binding, _)| used.contains(binding))
        .cloned()
        .collect();
    gfx::bind(device, layout, &used)
}

fn draw_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    cull_mode: Option<wgpu::Face>,
    entry_point: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("visibility buffer"),
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry_point),
            compilation_options: Default::default(),
            targets: &[Some(Format::R32Uint.into())],
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: Format::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// What to measure.
pub struct Options {
    /// A saved scene, seen from where it was saved. Otherwise `scenes` are measured.
    pub file: Option<PathBuf>,
    pub scenes: Vec<String>,
    pub dir: PathBuf,
    pub quick: bool,
}

/// A way to draw the scene.
#[derive(Clone, Copy)]
enum Way {
    /// How the renderer draws today, with this list of techniques.
    Today(&'static str),
    /// Clusters that may be wrong by this many pixels.
    Virtualized(f32),
}

const WAYS: [(&str, Way); 5] = [
    ("today, full detail", Way::Today("none+sun+sky+culling")),
    ("today", Way::Today("none+sun+sky+culling+lod")),
    ("virtualized, full detail", Way::Virtualized(0.0)),
    ("virtualized, 0.5 pixels", Way::Virtualized(0.5)),
    ("virtualized, 1 pixel", Way::Virtualized(1.0)),
];

struct Prototype<'a> {
    gpu: &'a Gpu,
    renderer: Renderer,
    virtualized: Virtualized,
    canvas: Canvas,
    camera: Camera,
    time: f32,
}

impl Prototype<'_> {
    fn draw(
        &mut self,
        way: Way,
        show_clusters: bool,
        profiler: Option<&mut Profiler>,
    ) -> Result<(), Box<dyn Error>> {
        let mut frame = Frame {
            camera: self.camera,
            time: self.time,
            settings: Settings::NONE,
            grid: false,
        };
        match way {
            Way::Today(techniques) => {
                frame.settings = Settings::parse(techniques)?;
                self.renderer.draw(&self.canvas.view, &frame, profiler);
            }
            Way::Virtualized(pixels) => self.virtualized.draw(
                self.gpu,
                &mut self.renderer,
                &self.canvas.view,
                &frame,
                (pixels, show_clusters),
                profiler,
            ),
        }
        self.gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        Ok(())
    }

    /// The triangles that the renderer draws today, worked out as in cull.wgsl.
    fn triangles_today(&self, lod: bool) -> usize {
        self.triangles_in_view(|mesh, allowed| {
            let lods = &self.renderer.data().meshes[mesh].lods;
            let fits = |(_, error): &&(std::ops::Range<u32>, f32)| lod && *error <= allowed;
            let chosen = lods.iter().rev().find(fits).unwrap_or(&lods[0]);
            chosen.0.len() / 3
        })
    }

    /// The triangles if each object had one version of its mesh, made in the same way as the
    /// clusters and as exact as today's. Shows what choosing for each cluster adds.
    fn triangles_of_whole_meshes(&self, clusters: &[Clusters]) -> usize {
        self.triangles_in_view(|mesh, allowed| clusters[mesh].triangles(allowed))
    }

    /// Adds up `count` for the objects in view. It gets the mesh and the error that can't be seen.
    fn triangles_in_view(&self, count: impl Fn(usize, f32) -> usize) -> usize {
        let size = self.renderer.size().as_vec2();
        let aspect = size.x / size.y;
        let planes = visibility::planes(self.camera.view_projection(aspect));
        let per_meter = self.camera.slopes(aspect).y / size.y;
        let mut sum = 0;
        for object in &self.renderer.scene.objects {
            let mesh = &self.renderer.data().meshes[object.mesh];
            let transform = object.transform_at(self.time);
            let axes = [transform.x_axis, transform.y_axis, transform.z_axis];
            let scale = axes
                .map(|axis| axis.length())
                .into_iter()
                .fold(0.0, f32::max);
            let center = transform.transform_point3(mesh.center);
            let radius = mesh.radius * scale;
            if (planes.iter()).any(|plane| plane.dot(center.extend(1.0)) < -radius) {
                continue;
            }
            let distance = (center.distance(self.camera.position) - radius).max(0.0);
            let allowed = per_meter * distance / scale;
            sum += count(object.mesh, allowed);
        }
        sum
    }
}

fn millions(number: usize) -> String {
    format!("{:.2} M", number as f64 / 1.0e6)
}

fn mebibytes(bytes: u64) -> String {
    format!("{:.0} MiB", bytes as f64 / f64::from(1 << 20))
}

fn open(gpu: &Gpu, file: &Path) -> Result<(Scene, Camera), Box<dyn Error>> {
    let document = Document::open(file)?;
    let mut library = Library::new();
    library.largest_buffer = gpu.largest_buffer();
    if let Some(error) = library.load_all(&document).into_iter().next() {
        return Err(error.into());
    }
    let scene = library.scene(&document, Moves::Nothing);
    let camera = document.view.map(|view| view.camera());
    let camera = camera.unwrap_or_else(|| (scene.path)(0.0));
    Ok((scene, camera))
}

/// Draws each scene as today and with clusters, and writes `report.md` and pictures.
pub fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    // Also asks for ray queries, only because that allows larger buffers.
    let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
    let (size, warm_up, frames) = match (gpu.is_software(), options.quick) {
        (true, _) => (SOFTWARE_SIZE, 0, 1),
        (false, true) => (SIZE, 10, 30),
        (false, false) => (SIZE, 30, 200),
    };
    let mut report = format!("# Virtualized geometry\n\n{}\n", gpu.report());
    if gpu.is_software() {
        report += "**The times are not valid:** the processor stood in for a graphics card.\n\n";
    }
    if cfg!(debug_assertions) {
        report += "**The times are not valid:** this is a debug build. Use `--release`.\n\n";
    }
    let turns = if gpu.is_software() { 1 } else { bench::RUNS };
    writeln!(
        report,
        "{}x{}, lit by the sun and the sky only, without shadows and ambient occlusion. Today's \
         way also reflects the sky. The ways took turns, {turns} times with \
         {frames} frames each. Times are in milliseconds on the graphics card, from the fastest \
         turn. Today's triangles are worked out on the processor.",
        size.x, size.y
    )?;
    let time = 270.0 / 60.0;
    let scenes: Vec<(String, Scene, Camera, f32)> = match &options.file {
        Some(file) => {
            let (scene, camera) = open(&gpu, file)?;
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            vec![(name.into_owned(), scene, camera, 0.0)]
        }
        None => (options.scenes.iter())
            .map(|name| {
                let scene = scenes::by_name(name).ok_or("unknown scene")?;
                let camera = (scene.path)(time);
                Ok((name.clone(), scene, camera, time))
            })
            .collect::<Result<_, &str>>()?,
    };
    for (name, scene, camera, time) in scenes {
        let start = Instant::now();
        let clusters = build_all(&scene.meshes);
        let built = start.elapsed();
        let renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let mut prototype = Prototype {
            virtualized: Virtualized::new(&gpu, &renderer, &clusters),
            canvas: Canvas::new(&gpu, size),
            gpu: &gpu,
            renderer,
            camera,
            time,
        };
        let scene = &prototype.renderer.scene;
        let cluster_count: usize = clusters.iter().map(|own| own.clusters.len()).sum();
        let data = prototype.renderer.data();
        let source = data.vertices.size() + data.indices.size() + data.uvs.size();
        write!(
            report,
            "\n## {name}\n\n- {} objects, {} triangles, in {} meshes with {}\n\
             - {cluster_count} clusters, built in {built:.1?}\n\
             - Memory: {} for clusters with their triangles and vertices, {} for today's triangles and \
             vertices\n",
            scene.objects.len(),
            millions(scene.triangles()),
            scene.meshes.len(),
            millions(scene.meshes.iter().map(|mesh| mesh.indices.len() / 3).sum()),
            mebibytes(prototype.virtualized.memory),
            mebibytes(source),
        )?;

        let mut fastest = WAYS.map(|_| None::<(Stats, Vec<(&str, f64)>)>);
        if let Some(mut profiler) = Profiler::new(&gpu, frames).filter(|_| !gpu.is_software()) {
            for _ in 0..turns {
                for ((_, way), best) in WAYS.iter().zip(&mut fastest) {
                    for _ in 0..warm_up {
                        prototype.draw(*way, false, None)?;
                    }
                    for _ in 0..frames {
                        prototype.draw(*way, false, Some(&mut profiler))?;
                    }
                    let times = profiler.read(&gpu)?;
                    let whole = times.iter().map(|passes| bench::frame_time(passes));
                    let stats = Stats::new(whole.collect()).ok_or("no frames were measured")?;
                    if (best.as_ref()).is_none_or(|(known, _)| stats.average < known.average) {
                        *best = Some((stats, bench::average_passes(&times)));
                    }
                }
            }
        }
        report += "\n| Way | Triangles drawn | Clusters: solid, other | FLIP from full detail | \
                   GPU average | GPU 99% |\n|---|---|---|---|---|---|\n";
        let mut passes = String::new();
        let mut full_detail = None;
        for ((label, way), best) in WAYS.into_iter().zip(fastest) {
            let file = format!(
                "{name}-{}.png",
                label.replace([',', ' '], "-").replace("--", "-")
            );
            prototype.draw(way, false, None)?;
            let (triangles, drawn) = match way {
                Way::Today(techniques) => (
                    prototype.triangles_today(techniques.ends_with("lod")),
                    String::new(),
                ),
                Way::Virtualized(_) => {
                    let counts = prototype.virtualized.counts(&gpu)?;
                    if counts.lost > 0 {
                        writeln!(
                            passes,
                            "- **{} clusters were left out** of {label}",
                            counts.lost
                        )?;
                    }
                    let [solid, other] = counts.clusters;
                    (counts.triangles as usize, format!("{solid}, {other}"))
                }
            };
            let picture = prototype.canvas.read(&gpu)?;
            picture.save(&options.dir.join(&file))?;
            let full = label.ends_with("full detail");
            let flip = match &full_detail {
                Some(reference) if !full => bench::difference(&picture, reference)?,
                _ => None,
            };
            if full {
                full_detail = Some(picture);
            }
            let flip = flip.map_or(String::new(), |score| format!("{score:.4}"));
            let times = match best {
                Some((stats, each)) => {
                    let each: Vec<_> = (each.iter())
                        .map(|(name, time)| format!("{name} {time:.2}"))
                        .collect();
                    writeln!(passes, "- {label}: {}", each.join(", "))?;
                    format!("{:.2} | {:.2}", stats.average, stats.p99)
                }
                None => "not measured | not measured".into(),
            };
            let triangles = millions(triangles);
            writeln!(
                report,
                "| {label} | {triangles} | {drawn} | {flip} | {times} |"
            )?;
        }
        write!(
            report,
            "\nOne version of each mesh for a whole object, made like the clusters and wrong by at \
             most 0.5 pixels, would draw {} triangles.\n",
            millions(prototype.triangles_of_whole_meshes(&clusters))
        )?;
        if !passes.is_empty() {
            write!(report, "\nEach pass, which can overlap:\n\n{passes}")?;
        }
        prototype.draw(Way::Virtualized(1.0), true, None)?;
        let file = options.dir.join(format!("{name}-clusters.png"));
        prototype.canvas.read(&gpu)?.save(&file)?;

        report += "\nTriangles if every mesh had one version for path tracing, by its largest error:\n\n\
                   | Error | Triangles to build for |\n|---|---|\n";
        for error in [0.0, 0.001, 0.003, 0.01, 0.03] {
            let sum = clusters.iter().map(|own| own.triangles(error)).sum();
            writeln!(report, "| {} mm | {} |", error * 1000.0, millions(sum))?;
        }
    }
    fs::write(options.dir.join("report.md"), &report)?;
    println!("{report}\nSaved in {}", options.dir.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh;
    use std::collections::HashMap;

    #[test]
    fn every_shader_can_be_read() {
        for parts in [&[CULL][..], &[GEOMETRY], &[GEOMETRY, MATERIAL]] {
            let shared = include_str!("virtualized_geometry/shared.wgsl");
            let source = gfx::full_source(&format!("{shared}{}", parts.concat()));
            if let Err(error) = wgpu::naga::front::wgsl::parse_str(&source) {
                panic!("{}", error.emit_to_string(&source));
            }
        }
    }

    /// Every edge of a closed mesh has a triangle on both sides. A crack would leave it with one.
    #[test]
    fn a_mix_of_exact_and_coarse_clusters_has_no_cracks() {
        let mesh = mesh::sphere(96);
        let clusters = Clusters::new(&mesh);
        assert_eq!(clusters.triangles(0.0), mesh.indices.len() / 3);
        // Coarser towards one side, as for a camera on the other.
        let coarse = |ball: [f32; 4], error: f32, slope: f32| {
            let distance = (ball[0] + 1.5 - ball[3]).max(0.01);
            error > slope * distance
        };
        for slope in [0.0002, 0.001, 0.004, 0.02] {
            let mut edges: HashMap<[[u32; 3]; 2], i32> = HashMap::new();
            let mut triangles = 0;
            for cluster in &clusters.clusters {
                if coarse(cluster.own_ball, cluster.own_error, slope)
                    || !coarse(cluster.parent_ball, cluster.parent_error, slope)
                {
                    continue;
                }
                let first = cluster.first as usize;
                let count = (cluster.counts & 0xffff) as usize;
                let numbers = &clusters.data[first..first + count];
                let packed = &clusters.data[first + count..][..cluster.triangles()];
                triangles += packed.len();
                for triangle in packed {
                    let [a, b, c, _] = triangle.to_le_bytes().map(|corner| {
                        let number = numbers.get(corner as usize).copied().unwrap_or(0);
                        // The same place can have several vertices, along the seam of the sphere.
                        mesh.vertices[number as usize]
                            .position
                            .map(|x| (x + 0.0).to_bits())
                    });
                    for (from, to) in [(a, b), (b, c), (c, a)] {
                        // The triangles at the poles have no size.
                        if from < to {
                            *edges.entry([from, to]).or_default() += 1;
                        } else if to < from {
                            *edges.entry([to, from]).or_default() -= 1;
                        }
                    }
                }
            }
            assert!(
                triangles > 0 && triangles < mesh.indices.len() / 3,
                "{triangles}"
            );
            assert!(edges.values().all(|sum| *sum == 0), "cracks at {slope}");
        }
    }
}
