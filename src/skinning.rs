//! Bends the meshes of characters on the graphics card: every vertex goes where the bones that it
//! follows are. The result lies between the vertices of all other meshes, so drawing, shadows and rays
//! need to know nothing about bones.
//!
//! Parts that swing follow points instead of bones, which cloth.rs moves. To the graphics card, both are
//! the same.

use std::{collections::HashMap, sync::Arc};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use wgpu::BufferUsages as Usage;

use crate::{
    cloth::{Breeze, Loose, Net, Stance, Swinging},
    faces, gfx,
    mesh::Mesh,
    scene::{Character, Scene},
    scene_data::{MeshRange, rows},
    skeleton::{Rig, SharedPlaying, SkinVertex},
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
    /// Where its shapes start, or `NONE`.
    shapes: u32,
    /// How strong those are, in the list of joints, now and before.
    strengths: u32,
    strengths_before: u32,
}

const NONE: u32 = u32::MAX;

/// How many strengths have room in a joint.
const STRENGTHS: usize = 12;

/// One character of the scene.
struct Posed {
    meshes: Vec<usize>,
    /// Its place in the list of joints, and how many it has, with what its face does as the last of them.
    /// Those of the previous frame follow.
    first: usize,
    count: usize,
    /// When it was last drawn, and where its joints were.
    last: Option<(f32, Vec<Mat4>)>,
    jobs: Vec<(wgpu::BindGroup, u32)>,
    /// Those of its meshes that swing. Their joints come after those of the bones.
    swinging: Vec<Swinging>,
    /// What tells which character it is when the scene was made again.
    playing: SharedPlaying,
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
    /// Nothing if the scene has no characters. `meshes` and `vertices` are where its meshes are. What
    /// swings goes on from how it hangs in `last`, if it is there too.
    pub fn new(
        device: &wgpu::Device,
        scene: &Scene,
        vertices: &wgpu::Buffer,
        meshes: &[MeshRange],
        last: Option<Self>,
    ) -> Option<Self> {
        if scene.characters.is_empty() {
            return None;
        }
        let module = gfx::shader(device, "skin", include_str!("shaders/skin.wgsl"));
        let pipeline = gfx::compute_pipeline(device, "skin", &module, "main");
        // Characters that look alike share what their vertices are before the bones move them.
        let mut sources: Vec<SkinVertex> = Vec::new();
        let mut known: HashMap<*const Mesh, u32> = HashMap::new();
        let swinging = swinging(scene, last);
        let bound = scene.characters.iter().flat_map(|one| {
            let is_loose = |mesh: &usize| one.loose.iter().any(|(loose, _)| loose == mesh);
            one.meshes.iter().filter(move |mesh| !is_loose(mesh))
        });
        for &mesh in bound {
            let mesh = &scene.meshes[mesh];
            known.entry(Arc::as_ptr(mesh)).or_insert_with(|| {
                sources.extend_from_slice(&mesh.skin);
                (sources.len() - mesh.skin.len()) as u32
            });
        }
        // The same for the shapes of their faces.
        let mut shapes: Vec<u32> = vec![0];
        let mut faces: HashMap<(*const Mesh, *const Rig), u32> = HashMap::new();
        for one in &scene.characters {
            for mesh in one.meshes.iter().map(|&mesh| &scene.meshes[mesh]) {
                if !mesh.shapes.is_empty() {
                    let key = (Arc::as_ptr(mesh), Arc::as_ptr(&one.rig));
                    faces.entry(key).or_insert_with(|| {
                        let first = shapes.len();
                        shapes.extend(faces::packed(mesh, &one.rig.face, first));
                        first as u32
                    });
                }
            }
        }
        // Characters that share a net share its vertices too.
        let mut nets: HashMap<*const Net, u32> = HashMap::new();
        for (_, one) in swinging.iter().flatten() {
            nets.entry(Arc::as_ptr(&one.net)).or_insert_with(|| {
                sources.extend_from_slice(&one.net.skin);
                (sources.len() - one.net.skin.len()) as u32
            });
        }
        let joints = scene
            .characters
            .iter()
            .zip(&swinging)
            .map(|(one, swinging)| {
                let points = swinging.iter().map(|(_, one)| one.net.len());
                let strengths = one.rig.face.shapes.len().div_ceil(STRENGTHS);
                (one.rig.joints.len() + points.sum::<usize>() + strengths) * 2
            });
        let copy = vec![[Vec4::ZERO; 3]; joints.sum()];
        let sources = gfx::buffer(device, "skins", &sources, Usage::STORAGE);
        let shapes = gfx::buffer(device, "shapes of faces", &shapes, Usage::STORAGE);
        let joints = gfx::buffer(device, "joints", &copy, Usage::STORAGE | Usage::COPY_DST);
        let mut first = 0;
        let posed = scene
            .characters
            .iter()
            .zip(swinging)
            .map(|(one, swinging)| {
                let mut count = one.rig.joints.len();
                // Where the joints of each loose mesh start, and its vertices.
                let mut places = HashMap::new();
                for (mesh, one) in &swinging {
                    places.insert(*mesh, (count, nets[&Arc::as_ptr(&one.net)]));
                    count += one.net.len();
                }
                let strengths = count;
                count += one.rig.face.shapes.len().div_ceil(STRENGTHS);
                let jobs = one.meshes.iter().map(|&mesh| {
                    let (first_joint, source) = match places.get(&mesh) {
                        Some(&place) => place,
                        None => (0, known[&Arc::as_ptr(&scene.meshes[mesh])]),
                    };
                    let range = &meshes[mesh].vertices;
                    let job = Job {
                        count: range.len() as u32,
                        source,
                        joints: (first + first_joint) as u32,
                        joints_before: (first + count + first_joint) as u32,
                        target: range.start,
                        shapes: match places.contains_key(&mesh) {
                            // What swings has points of its own.
                            true => NONE,
                            false => {
                                let key = (Arc::as_ptr(&scene.meshes[mesh]), Arc::as_ptr(&one.rig));
                                faces.get(&key).copied().unwrap_or(NONE)
                            }
                        },
                        strengths: (first + strengths) as u32,
                        strengths_before: (first + count + strengths) as u32,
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
                            (4, shapes.as_entire_binding()),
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
                    swinging: swinging.into_iter().map(|(_, one)| one).collect(),
                    playing: one.playing.clone(),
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

    /// Whether the same parts of the same characters swing, in the same way.
    pub fn fits(&self, scene: &Scene) -> bool {
        self.posed.len() == scene.characters.len()
            && (self.posed.iter().zip(&scene.characters)).all(|(posed, one)| {
                let known = posed.swinging.iter().map(|one| &one.loose);
                known.eq(one.loose.iter().map(|(_, loose)| loose))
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
        air: &Breeze,
    ) {
        let mut changed = Vec::new();
        for (index, (posed, one)) in self.posed.iter_mut().zip(&scene.characters).enumerate() {
            let now = posed.joints_at(scene, one, time, air);
            let before = match posed.last.take() {
                Some((known, joints)) if known == previous_time => joints,
                _ if time == previous_time => now.clone(),
                _ => {
                    let mut joints = one.joints_at(previous_time);
                    // What swings wasn't followed back then.
                    let face = strengths(&one.face_at(previous_time));
                    joints.extend(&now[joints.len()..now.len() - face.len()]);
                    joints.extend(face);
                    joints
                }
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

impl Posed {
    /// What moves all vertices: first the bones, then the points of what swings, then the face.
    fn joints_at(&mut self, scene: &Scene, one: &Character, time: f32, air: &Breeze) -> Vec<Mat4> {
        let mut joints = self.bones_at(scene, one, time, air);
        joints.extend(strengths(&one.face_at(time)));
        joints
    }

    fn bones_at(&mut self, scene: &Scene, one: &Character, time: f32, air: &Breeze) -> Vec<Mat4> {
        let mut joints = one.joints_at(time);
        if self.swinging.is_empty() {
            return joints;
        }
        let object = scene
            .objects
            .iter()
            .find(|object| one.meshes.contains(&object.mesh));
        let stance = |time| Stance {
            time,
            object: object.map_or(Mat4::IDENTITY, |object| object.transform_at(time)),
            joints: one.joints_at(time),
        };
        // Each takes up to two milliseconds or so, and none needs another.
        let (first, others) = self.swinging.split_first_mut().expect("there is one");
        std::thread::scope(|scope| {
            let others = others.iter_mut();
            let others: Vec<_> = others
                .map(|swinging| scope.spawn(|| swinging.update(&stance, time, air)))
                .collect();
            joints.extend(first.update(&stance, time, air));
            for other in others {
                joints.extend(other.join().expect("it doesn't fail"));
            }
        });
        joints
    }
}

/// The strengths of shapes in the place of joints, in the order in which skin.wgsl has their rows.
fn strengths(face: &[f32]) -> Vec<Mat4> {
    let packed = face.chunks(STRENGTHS).map(|part| {
        let at = |index: usize| part.get(index).copied().unwrap_or(0.0);
        let column = |index: usize| Vec3::new(at(index), at(index + 4), at(index + 8)).extend(0.0);
        Mat4::from_cols(column(0), column(1), column(2), column(3))
    });
    packed.collect()
}

/// The loose meshes of each character, with nets that are only made where `last` has none that fits.
fn swinging(scene: &Scene, last: Option<Skinning>) -> Vec<Vec<(usize, Swinging)>> {
    let mut old: Vec<Posed> = last.map_or(Vec::new(), |last| last.posed);
    type Known = (*const Mesh, Loose, Arc<Net>);
    let mut nets: Vec<Known> = Vec::new();
    let mut all = Vec::new();
    for (index, one) in scene.characters.iter().enumerate() {
        // While a game plays, scripts can add and remove others before it. In the editor everything is new
        // after an edit, but in the same order.
        let same = old
            .iter()
            .position(|old| Arc::ptr_eq(&old.playing, &one.playing))
            .or((index < old.len()).then_some(index));
        let mut found = Vec::new();
        for (mesh, loose) in &one.loose {
            let source = &scene.meshes[*mesh];
            let mut before = same.and_then(|at| {
                let mut all = old[at].swinging.iter_mut();
                all.find(|one| one.loose.part == loose.part && one.net.is_of(source))
            });
            let is_body = |mesh: &&usize| !one.loose.iter().any(|(loose, _)| loose == *mesh);
            let body = one.meshes.iter().filter(is_body);
            let body: Vec<&Arc<Mesh>> = body.map(|&mesh| &scene.meshes[mesh]).collect();
            let fits = |known: &&Known| {
                known.0 == Arc::as_ptr(source)
                    && known.1.has_net_of(loose)
                    && known.2.is_around(&body)
            };
            let known = nets.iter().find(fits).map(|known| known.2.clone());
            let known = known.or_else(|| {
                let before = before
                    .as_ref()
                    .filter(|one| one.loose.has_net_of(loose) && one.net.is_around(&body));
                before.map(|one| one.net.clone())
            });
            let net = known.or_else(|| Net::new(source, loose, &body, &one.rig).map(Arc::new));
            let Some(net) = net else {
                continue;
            };
            nets.push((Arc::as_ptr(source), loose.clone(), net.clone()));
            let mut new = Swinging::new(net, loose.clone());
            if let Some(before) = &mut before {
                new.take(before);
            }
            found.push((*mesh, new));
        }
        all.push(found);
    }
    all
}
