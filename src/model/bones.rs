//! Finding the skeletons in a file: which of its objects move together, and what the vertices of their
//! meshes follow.

use std::{
    collections::HashMap,
    ops::{Add, Mul},
    path::Path,
    sync::Arc,
};

use glam::Mat4;

use crate::skeleton::{self, Animation, Bone, Joint, Place, Rig};

pub fn unlike(names: impl Iterator<Item = String>) -> Vec<String> {
    skeleton::unlike(names, "Bone")
}

/// What the vertices of a mesh follow, as places in `Rig::joints`.
pub enum Follows {
    One(u16),
    /// The file says for each vertex which of these.
    Several {
        first: u16,
        count: usize,
    },
}

type Reader<'a, 's, F> = gltf::mesh::Reader<'a, 's, F>;

impl Follows {
    /// The joints of each vertex and how much it follows them.
    pub fn of_vertices<'a, 's, F>(
        &self,
        reader: &Reader<'a, 's, F>,
        vertices: usize,
    ) -> Vec<Vec<(u16, f32)>>
    where
        F: Clone + Fn(gltf::Buffer<'a>) -> Option<&'s [u8]>,
    {
        let (first, count) = match *self {
            Self::One(joint) => return vec![vec![(joint, 1.0)]; vertices],
            Self::Several { first, count } => (first, count),
        };
        let mut follows = vec![Vec::new(); vertices];
        // Each set has four more bones for every vertex.
        for set in 0.. {
            let (Some(joints), Some(weights)) = (reader.read_joints(set), reader.read_weights(set))
            else {
                break;
            };
            let pairs = joints.into_u16().zip(weights.into_f32());
            for (follows, (joints, weights)) in follows.iter_mut().zip(pairs) {
                let known = joints.into_iter().zip(weights);
                let known =
                    known.filter(|(joint, weight)| (*joint as usize) < count && *weight > 0.0);
                follows.extend(known.map(|(joint, weight)| (first + joint, weight)));
            }
        }
        for follows in &mut follows {
            if follows.is_empty() {
                follows.push((first, 1.0));
            }
        }
        follows
    }
}

/// Adds something to follow to a rig and returns its place.
pub fn joint(rig: &mut Rig, bone: usize, inverse: Mat4) -> Result<u16, String> {
    let place = u16::try_from(rig.joints.len()).map_err(|_| "it has too many bones")?;
    rig.joints.push(Joint { bone, inverse });
    Ok(place)
}

struct Node {
    parent: Option<usize>,
    root: usize,
    name: String,
    rest: Place,
}

/// The members of a skeleton among the objects at the top level, and its bones.
pub type Group = (Vec<usize>, Vec<Bone>);

/// A piece of a model that is to be made.
pub struct Planned {
    /// Its place among the objects at the top level.
    pub root: usize,
    /// Another piece shows its mesh too.
    pub is_part: bool,
    pub group: Option<Group>,
}

/// Which objects at the top level of a file have something that moves, and which of them belong together,
/// because the bones of one move the mesh of another.
pub struct Skeletons {
    nodes: Vec<Option<Node>>,
    /// In the order that they were added, each after the one that it hangs on.
    order: Vec<usize>,
    /// For each root, one that it belongs to, which can be itself.
    leads: Vec<usize>,
    meshes: Vec<bool>,
    moving: Vec<bool>,
    skinned: Vec<bool>,
    /// By the object at the top level that shows all.
    groups: HashMap<usize, Group>,
    /// The others with a mesh of such a group.
    others: Vec<usize>,
}

impl Skeletons {
    pub fn new(nodes: usize) -> Self {
        Self {
            nodes: (0..nodes).map(|_| None).collect(),
            order: Vec::new(),
            leads: (0..nodes).collect(),
            meshes: vec![false; nodes],
            moving: vec![false; nodes],
            skinned: vec![false; nodes],
            groups: HashMap::new(),
            others: Vec::new(),
        }
    }

    /// Adds an object. The one that it hangs on has to be there already.
    pub fn add(&mut self, node: usize, parent: Option<usize>, name: &str, rest: Place) {
        let root = parent.and_then(|parent| self.nodes[parent].as_ref());
        let root = root.map_or(node, |parent| parent.root);
        self.nodes[node] = Some(Node {
            parent,
            root,
            name: name.to_owned(),
            rest,
        });
        self.order.push(node);
    }

    pub fn has_mesh(&mut self, node: usize) {
        self.meshes[node] = true;
    }

    fn root(&self, node: usize) -> Option<usize> {
        self.nodes[node].as_ref().map(|node| node.root)
    }

    fn lead(&self, mut root: usize) -> usize {
        while self.leads[root] != root {
            root = self.leads[root];
        }
        root
    }

    /// The mesh of an object follows this bone.
    pub fn join(&mut self, node: usize, bone: usize) {
        if let (Some(node), Some(bone)) = (self.root(node), self.root(bone)) {
            let (a, b) = (self.lead(node), self.lead(bone));
            self.leads[b] = a;
            self.skinned[node] = true;
        }
    }

    /// An animation can move this object, or shapes its mesh.
    pub fn moves(&mut self, node: usize) {
        self.moving[node] = true;
    }

    /// Finds the groups. `roots` are the objects at the top level in the order of the file.
    pub fn finish(&mut self, roots: &[usize], is_coarser: &[bool]) {
        // What has a mesh somewhere below it, and what moves such a thing.
        let mut holds = self.meshes.clone();
        for &node in self.order.iter().rev() {
            let parent = self.nodes[node].as_ref().and_then(|node| node.parent);
            if let Some(parent) = parent.filter(|_| holds[node]) {
                holds[parent] = true;
            }
        }
        let mut rigged = vec![false; self.nodes.len()];
        for &node in &self.order {
            let root = self.root(node).expect("it was added");
            if self.moving[node] && holds[node] || self.skinned[node] {
                rigged[self.lead(root)] = true;
            }
        }
        let mut first = HashMap::new();
        for (index, &root) in roots.iter().enumerate() {
            let lead = self.lead(root);
            if !rigged[lead] || is_coarser[index] || !holds[root] {
                continue;
            }
            let shows = *first.entry(lead).or_insert(index);
            if shows == index {
                let bones = self.bones(lead);
                self.groups.insert(index, (Vec::new(), bones));
            }
            let (members, _) = self.groups.get_mut(&shows).expect("it was added");
            members.push(index);
            if shows != index {
                self.others.push(index);
            }
        }
    }

    fn bones(&self, lead: usize) -> Vec<Bone> {
        let mut places = HashMap::new();
        let mut bones = Vec::new();
        for &index in &self.order {
            let node = self.nodes[index].as_ref().expect("it was added");
            if self.lead(node.root) == lead {
                places.insert(index, bones.len());
                bones.push(Bone {
                    name: node.name.clone(),
                    parent: node.parent.map(|parent| places[&parent]),
                    rest: node.rest,
                });
            }
        }
        bones
    }

    /// What to make of `count` objects at the top level, in this order. Scenes know the pieces of a file
    /// by their places. So what was several pieces before there were skeletons still is, without being
    /// imported, and the whole character comes after them.
    pub fn plan(mut self, count: usize) -> Vec<Planned> {
        let (mut plan, mut characters) = (Vec::new(), Vec::new());
        for root in 0..count {
            let group = self.groups.remove(&root);
            let (own, whole) = match group {
                Some((ref members, _)) if members.len() > 1 => (None, group),
                _ => (group, None),
            };
            plan.push(Planned {
                root,
                is_part: whole.is_some() || self.others.contains(&root),
                group: own,
            });
            characters.extend(whole.map(|group| Planned {
                root,
                is_part: false,
                group: Some(group),
            }));
        }
        plan.extend(characters);
        plan
    }
}

/// Gives each animation a name that says what it is, and that no other one has.
pub fn named(animations: Vec<Animation>, path: &Path) -> Vec<Arc<Animation>> {
    let file = path.file_stem().unwrap_or_default().to_string_lossy();
    // Blender puts the name of the skeleton in front.
    let own = |animation: &Animation| {
        let name = animation.name.rsplit('|').next().unwrap_or_default().trim();
        // What programs write if nobody gave it a name.
        let is_nothing = name.is_empty()
            || ["mixamo.com", "scene"].contains(&&*name.to_ascii_lowercase())
            || name.to_ascii_lowercase().starts_with("take 0");
        if is_nothing {
            file.to_string()
        } else {
            name.to_owned()
        }
    };
    let names = skeleton::unlike(animations.iter().map(own), "Animation");
    let named = animations.into_iter().zip(names);
    named
        .map(|(animation, name)| Arc::new(Animation { name, ..animation }))
        .collect()
}

/// Values at more times instead of the curves between a few, which have three values for each time: the
/// way it arrives, the value, and the way it leaves. From the glTF specification.
pub fn without_curves<T>(times: &[f32], values: &[T]) -> Option<(Vec<f32>, Vec<T>)>
where
    T: Copy + Add<Output = T> + Mul<f32, Output = T>,
{
    const RATE: f32 = 30.0;
    if times.is_empty() || values.len() != times.len() * 3 {
        return None;
    }
    let (mut new_times, mut new_values) = (vec![times[0]], vec![values[1]]);
    for (index, pair) in times.windows(2).enumerate() {
        let length = pair[1] - pair[0];
        if !(0.0..1e5).contains(&length) {
            return None;
        }
        let [_, from, leaves, arrives, to, _] = [0, 1, 2, 3, 4, 5].map(|i| values[index * 3 + i]);
        let steps = (length * RATE).ceil().max(1.0) as usize;
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let (t2, t3) = (t * t, t * t * t);
            let value = from * (2.0 * t3 - 3.0 * t2 + 1.0)
                + leaves * (length * (t3 - 2.0 * t2 + t))
                + to * (3.0 * t2 - 2.0 * t3)
                + arrives * (length * (t3 - t2));
            new_times.push(pair[0] + length * t);
            new_values.push(value);
        }
    }
    Some((new_times, new_values))
}
