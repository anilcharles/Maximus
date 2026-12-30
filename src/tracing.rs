//! The scene as rays see it in an ordinary compute shader.
//!
//! Each mesh has a tree of its triangles, which never changes. Another tree holds the objects.
//! When something moves, only the boxes of that second tree change.

use bevy_tasks::{ComputeTaskPool, TaskPool};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use wgpu::BufferUsages as Usage;

use crate::{
    bvh::{Bounds, Node, Tree},
    gfx,
    mesh::Mesh,
    model::Image,
    scene::{Material, Scene},
    simulation::{Instance, Snapshot},
};

/// Rays may see a mesh this much simpler: its largest error, as a part of its size.
const SIMPLER: f32 = 0.03;
/// Stands for a mesh that rays pass through.
const NO_TREE: u32 = u32::MAX;

/// Must match `Instance` in trace.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, PartialEq)]
struct InstanceData {
    /// From the world to the mesh, as rows.
    to_mesh: [Vec4; 3],
    color: [f32; 3],
    /// Where the tree of its mesh starts.
    tree: u32,
}

/// Must match `Triangle` in trace.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Triangle {
    /// w: 1 if its back looks like its front, or else 0.
    corner: Vec4,
    /// From the corner to the other two.
    sides: [Vec4; 2],
}

/// Where the tree of a mesh starts, and the box around it.
#[derive(Clone, Copy)]
struct MeshTree {
    root: u32,
    bounds: Bounds,
}

pub struct TracedScene {
    pub mesh_nodes: wgpu::Buffer,
    pub triangles: wgpu::Buffer,
    pub nodes: wgpu::Buffer,
    pub instances: wgpu::Buffer,
    meshes: Vec<MeshTree>,
    /// The color of each image, averaged over all of it.
    image_colors: Vec<Vec3>,
    tree: Tree,
    boxes: Vec<Bounds>,
    seen: Option<(u64, u64, u64)>,
}

impl TracedScene {
    pub fn new(device: &wgpu::Device, scene: &Scene) -> Self {
        let pool = ComputeTaskPool::get_or_init(TaskPool::default);
        let trees = pool.scope(|scope| {
            for mesh in &scene.meshes {
                scope.spawn(async move { mesh_tree(mesh) });
            }
        });
        let mut meshes = Vec::new();
        let (mut nodes, mut triangles) = (Vec::new(), Vec::new());
        let most = device.limits().max_storage_buffer_binding_size as usize;
        for (tree, own) in &trees {
            // Better no bounced light from a mesh than a buffer that is too large to use. There
            // can't be more nodes than two for each triangle.
            let too_large = (triangles.len() + own.len()) * size_of::<Triangle>().max(64) > most;
            if too_large {
                log::warn!("a mesh is too large for bounced light, which ignores it");
            }
            let nothing = (Tree::new(&[]), Vec::new());
            let (tree, own) = if too_large {
                (&nothing.0, &nothing.1)
            } else {
                (tree, own)
            };
            let (first_node, first_triangle) = (nodes.len() as u32, triangles.len() as u32);
            meshes.push(MeshTree {
                root: if own.is_empty() { NO_TREE } else { first_node },
                bounds: tree.nodes[0].bounds(),
            });
            nodes.extend(tree.nodes.iter().map(|node| Node {
                first: node.first
                    + if node.count > 0 {
                        first_triangle
                    } else {
                        first_node
                    },
                ..*node
            }));
            triangles.extend(tree.order.iter().map(|&index| own[index as usize]));
        }
        let changing = Usage::STORAGE | Usage::COPY_DST;
        Self {
            mesh_nodes: gfx::buffer(device, "mesh nodes", &nodes, Usage::STORAGE),
            triangles: gfx::buffer(device, "triangles", &triangles, Usage::STORAGE),
            nodes: gfx::buffer::<Node>(device, "nodes", &[], changing),
            instances: gfx::buffer::<InstanceData>(device, "instances", &[], changing),
            meshes,
            image_colors: scene
                .images
                .iter()
                .map(|image| average_color(image))
                .collect(),
            tree: Tree::new(&[]),
            boxes: Vec::new(),
            seen: None,
        }
    }

    /// The box around all objects.
    pub fn bounds(&self) -> Bounds {
        self.tree.nodes[0].bounds()
    }

    /// Follows the world. Returns true if `nodes` or `instances` are new buffers.
    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        snapshot: &Snapshot,
    ) -> bool {
        let now = (snapshot.id, snapshot.layout_step, snapshot.step);
        let seen = self.seen.replace(now);
        let same_layout = seen.is_some_and(|(id, layout, _)| (id, layout) == (now.0, now.1));
        let since = seen.map_or(0, |(_, _, step)| step);
        let same_materials = same_layout && snapshot.materials_step <= since;
        if same_materials && snapshot.changed.iter().all(|step| *step <= since) {
            return false;
        }
        let objects = &snapshot.objects;
        if same_layout {
            for (index, _) in
                (snapshot.changed.iter().enumerate()).filter(|(_, step)| **step > since)
            {
                self.boxes[index] = self.bounds_of(&objects[index]);
            }
            self.tree.refit(&self.boxes);
        } else {
            self.boxes = objects
                .iter()
                .map(|object| self.bounds_of(object))
                .collect();
            self.tree = Tree::new(&self.boxes);
        }
        // In the order of the leaves, so that the shader needs no list of numbers.
        let instances: Vec<_> = (self.tree.order.iter())
            .map(|&index| self.instance(&objects[index as usize], &snapshot.materials))
            .collect();
        let new_nodes = gfx::send(device, queue, &mut self.nodes, "nodes", &self.tree.nodes);
        gfx::send(device, queue, &mut self.instances, "instances", &instances) || new_nodes
    }

    fn bounds_of(&self, object: &Instance) -> Bounds {
        let known = self.meshes[object.mesh];
        if known.root == NO_TREE {
            // Rays go through it, but it still needs a place in the tree.
            return Bounds::around([object.model.w_axis.truncate()]);
        }
        let Bounds { low, high } = known.bounds;
        Bounds::around((0..8).map(|corner| {
            let choose = |axis: usize| {
                if corner >> axis & 1 == 0 {
                    low[axis]
                } else {
                    high[axis]
                }
            };
            let corner = Vec3::new(choose(0), choose(1), choose(2));
            object.model.transform_point3(corner)
        }))
    }

    fn instance(&self, object: &Instance, materials: &[Material]) -> InstanceData {
        let material = &materials[object.material];
        let image = (material.images.color).and_then(|image| self.image_colors.get(image));
        let inverse: Mat4 = object.model.inverse();
        InstanceData {
            to_mesh: [inverse.row(0), inverse.row(1), inverse.row(2)],
            color: (material.color * image.copied().unwrap_or(Vec3::ONE)).to_array(),
            // What glows is only seen. The lamp inside it gives the light.
            tree: if material.emission > 0.0 {
                NO_TREE
            } else {
                self.meshes[object.mesh].root
            },
        }
    }
}

/// The triangles of a mesh, as simple as they can be, and their tree.
fn mesh_tree(mesh: &Mesh) -> (Tree, Vec<Triangle>) {
    // A ray can't look at the holes of leaves, and would find them solid.
    if mesh.cutout {
        return (Tree::new(&[]), Vec::new());
    }
    let (_, radius) = mesh.bounds();
    let simple = mesh
        .lods
        .iter()
        .rev()
        .find(|lod| lod.error <= radius * SIMPLER);
    let indices = simple.map_or(&mesh.indices, |lod| &lod.indices);
    let corners = |triangle: &[u32; 3]| {
        triangle.map(|index| Vec3::from(mesh.vertices[index as usize].position))
    };
    let triangles = indices.as_chunks::<3>().0;
    let boxes: Vec<_> = (triangles.iter())
        .map(|triangle| Bounds::around(corners(triangle)))
        .collect();
    let two_sided = if mesh.two_sided { 1.0 } else { 0.0 };
    let triangles = triangles.iter().map(|triangle| {
        let [a, b, c] = corners(triangle);
        Triangle {
            corner: a.extend(two_sided),
            sides: [b - a, c - a].map(|side| side.extend(0.0)),
        }
    });
    (Tree::new(&boxes), triangles.collect())
}

/// Its smallest version is a single pixel.
fn average_color(image: &Image) -> Vec3 {
    let pixel = image.levels.last().map_or(&[255; 4][..], |level| level);
    let linear = |part: u8| (f32::from(part) / 255.0).powf(2.2);
    Vec3::new(linear(pixel[0]), linear(pixel[1]), linear(pixel[2]))
}
