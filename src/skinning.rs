//! Bends the meshes of characters on the graphics card: every vertex goes where the bones that it
//! follows are. The result lies between the vertices of all other meshes, so drawing, shadows and rays
//! need to know nothing about bones.

use std::{collections::HashMap, sync::Arc};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec4};
use wgpu::BufferUsages as Usage;

use crate::{
    gfx,
    mesh::Mesh,
    scene::Scene,
    scene_data::{MeshRange, rows},
    skeleton::SkinVertex,
};

/// How many vertices each group does.
const GROUP: u32 = 64;

/// Must match `Job` in skin.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Job {
    count: u32,
    source: u32,
    joints: u32,
    joints_before: u32,
    target: u32,
    padding: [u32; 3],
}

/// One character of the scene.
struct Posed {
    meshes: Vec<usize>,
    /// Its place in the list of joints, and how many it has. Those of the previous frame follow.
    first: usize,
    count: usize,
    /// When it was last drawn, and where its joints were.
    last: Option<(f32, Vec<Mat4>)>,
    jobs: Vec<(wgpu::BindGroup, u32)>,
}

pub struct Skinning {
    device: wgpu::Device,
    pipeline: wgpu::ComputePipeline,
    joints: wgpu::Buffer,
    /// What `joints` has.
    copy: Vec<[Vec4; 3]>,
    posed: Vec<Posed>,
}

impl Skinning {
    /// Nothing if the scene has no characters. `meshes` and `vertices` are where its meshes are.
    pub fn new(
        device: &wgpu::Device,
        scene: &Scene,
        vertices: &wgpu::Buffer,
        meshes: &[MeshRange],
    ) -> Option<Self> {
        if scene.characters.is_empty() {
            return None;
        }
        let module = gfx::shader(device, "skin", include_str!("shaders/skin.wgsl"));
        let pipeline = gfx::compute_pipeline(device, "skin", &module, "main");
        // Characters that look alike share what their vertices are before the bones move them.
        let mut sources: Vec<SkinVertex> = Vec::new();
        let mut known: HashMap<*const Mesh, u32> = HashMap::new();
        for &mesh in scene.characters.iter().flat_map(|one| &one.meshes) {
            let mesh = &scene.meshes[mesh];
            known.entry(Arc::as_ptr(mesh)).or_insert_with(|| {
                sources.extend_from_slice(&mesh.skin);
                (sources.len() - mesh.skin.len()) as u32
            });
        }
        let joints = scene.characters.iter().map(|one| one.rig.joints.len() * 2);
        let copy = vec![[Vec4::ZERO; 3]; joints.sum()];
        let sources = gfx::buffer(device, "skins", &sources, Usage::STORAGE);
        let joints = gfx::buffer(device, "joints", &copy, Usage::STORAGE | Usage::COPY_DST);
        let mut first = 0;
        let posed = scene.characters.iter().map(|one| {
            let count = one.rig.joints.len();
            let jobs = one.meshes.iter().map(|&mesh| {
                let range = &meshes[mesh].vertices;
                let job = Job {
                    count: range.len() as u32,
                    source: known[&Arc::as_ptr(&scene.meshes[mesh])],
                    joints: first as u32,
                    joints_before: (first + count) as u32,
                    target: range.start,
                    padding: [0; 3],
                };
                let job_buffer = gfx::buffer(device, "skin job", &[job], Usage::UNIFORM);
                let bindings = gfx::bind(
                    device,
                    &pipeline.get_bind_group_layout(0),
                    &[
                        (0, job_buffer.as_entire_binding()),
                        (1, sources.as_entire_binding()),
                        (2, joints.as_entire_binding()),
                        (3, vertices.as_entire_binding()),
                    ],
                );
                (bindings, job.count.div_ceil(GROUP))
            });
            let posed = Posed {
                meshes: one.meshes.clone(),
                first,
                count,
                last: None,
                jobs: jobs.collect(),
            };
            first += count * 2;
            posed
        });
        let posed = posed.collect();
        Some(Self {
            device: device.clone(),
            pipeline,
            joints,
            copy,
            posed,
        })
    }

    /// Call after an edit: how a character was moving before it means nothing now.
    pub fn forget(&mut self) {
        for posed in &mut self.posed {
            posed.last = None;
        }
    }

    /// Bends all characters to where they are at `time`, and counts up `MeshRange::pose` of those that
    /// look different now. Those that stand still cost nothing.
    pub fn update(
        &mut self,
        queue: &wgpu::Queue,
        scene: &Scene,
        meshes: &mut [MeshRange],
        time: f32,
        previous_time: f32,
    ) {
        let mut changed = Vec::new();
        for (index, (posed, one)) in self.posed.iter_mut().zip(&scene.characters).enumerate() {
            let now = one.joints_at(time);
            let before = match posed.last.take() {
                Some((known, joints)) if known == previous_time => joints,
                _ if time == previous_time => now.clone(),
                _ => one.joints_at(previous_time),
            };
            let (middle, end) = (posed.first + posed.count, posed.first + posed.count * 2);
            let mut differs = [false; 2];
            let parts = [(posed.first..middle, &now), (middle..end, &before)];
            for (differs, (range, joints)) in differs.iter_mut().zip(parts) {
                for (known, joint) in self.copy[range].iter_mut().zip(joints) {
                    let joint = rows(*joint);
                    *differs |= *known != joint;
                    *known = joint;
                }
            }
            if differs[0] {
                for &mesh in &posed.meshes {
                    meshes[mesh].pose += 1;
                }
            }
            if differs != [false; 2] {
                changed.push(index);
            }
            posed.last = Some((time, now));
        }
        let (Some(&first), Some(&last)) = (changed.first(), changed.last()) else {
            return;
        };
        let (start, last) = (self.posed[first].first, &self.posed[last]);
        let part = &self.copy[start..last.first + last.count * 2];
        let offset = (start * size_of::<[Vec4; 3]>()) as u64;
        queue.write_buffer(&self.joints, offset, bytemuck::cast_slice(part));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            for index in changed {
                for (bindings, groups) in &self.posed[index].jobs {
                    pass.set_bind_group(0, bindings, &[]);
                    pass.dispatch_workgroups(*groups, 1, 1);
                }
            }
        }
        queue.submit([encoder.finish()]);
    }
}
