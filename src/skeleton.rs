//! Skeletons and the animations that move them, as they come with a model: which bones there are,
//! where an animation puts them at a moment, and how several animations are mixed.
//!
//! What plays is a function of time alone, so the same moment always looks the same. Only where feet stand
//! and how a body lies come from the last steps of the game.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, RwLock},
};

use glam::{Mat4, Quat, Vec3};

use crate::{
    faces::{Face, Mimic, Said, SharedVoice},
    limbs::{Footing, Legs},
};

/// Where a bone is, relative to the one that it hangs on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Place {
    #[cfg(test)]
    pub const NONE: Self = Self {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.position)
    }

    fn mixed(&self, other: &Self, part: f32) -> Self {
        Self {
            position: self.position.lerp(other.position, part),
            rotation: shorter(self.rotation, other.rotation, part),
            scale: self.scale.lerp(other.scale, part),
        }
    }
}

/// Turns the shorter way around.
fn shorter(from: Quat, to: Quat, part: f32) -> Quat {
    let to = if from.dot(to) < 0.0 { -to } else { to };
    let mixed = from * (1.0 - part) + to * part;
    if mixed.length_squared() > 1e-12 {
        mixed.normalize()
    } else {
        from
    }
}

/// A rotation of a file as one that can be used: of length 1, and none if it is nonsense.
pub fn upright(rotation: Quat) -> Quat {
    let length = rotation.length();
    if length.is_finite() && length > 1e-9 {
        rotation / length
    } else {
        Quat::IDENTITY
    }
}

/// Where all bones are.
pub type Pose = Vec<Place>;

#[derive(Clone, Debug)]
pub struct Bone {
    pub name: String,
    /// The bone that it hangs on, which is always earlier in the list.
    pub parent: Option<usize>,
    /// Where it is when nothing plays.
    pub rest: Place,
}

/// A bone that vertices follow, and what turns a vertex as it is stored into the space of the bone.
#[derive(Clone, Copy, Debug)]
pub struct Joint {
    pub bone: usize,
    pub inverse: Mat4,
}

/// The skeleton of a piece of a model.
#[derive(Clone, Debug)]
pub struct Rig {
    pub bones: Vec<Bone>,
    pub joints: Vec<Joint>,
    /// From the space of the file to that of the piece.
    pub base: Mat4,
    /// Vertices follow several bones each, as those of characters do. Otherwise whole parts move, such
    /// as the doors of a car.
    pub bends: bool,
    /// The shapes of its meshes, such as a smile.
    pub face: Face,
}

/// A vertex of a mesh that follows bones, before they move it. The layout is that of skin.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable, PartialEq, Debug)]
pub struct SkinVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// Places in `Rig::joints`.
    pub joints: [u16; 4],
    /// How much it follows each. They add up to 65535.
    pub weights: [u16; 4],
}

impl SkinVertex {
    /// With the four bones that count most.
    pub fn new(position: Vec3, normal: Vec3, follows: impl Iterator<Item = (u16, f32)>) -> Self {
        let mut follows: Vec<_> = follows
            .filter(|(_, weight)| weight.is_finite() && *weight > 0.0)
            .collect();
        follows.sort_by(|a, b| b.1.total_cmp(&a.1));
        follows.truncate(4);
        let sum: f32 = follows.iter().map(|(_, weight)| weight).sum();
        let mut vertex = Self {
            position: position.to_array(),
            normal: normal.to_array(),
            joints: [0; 4],
            weights: [0; 4],
        };
        for (slot, (joint, weight)) in follows.into_iter().enumerate() {
            vertex.joints[slot] = joint;
            vertex.weights[slot] = (weight / sum * 65535.0).round() as u16;
        }
        // What rounding took or added goes to the strongest, so that nothing shrinks.
        let rest: i32 = vertex.weights[1..].iter().map(|&w| i32::from(w)).sum();
        vertex.weights[0] = (65535 - rest).max(0) as u16;
        vertex
    }

    /// Where the bones move it, and the direction it faces then.
    pub fn moved(&self, joints: &[Mat4]) -> (Vec3, Vec3) {
        let mut matrix = Mat4::ZERO;
        for (joint, weight) in self.joints.into_iter().zip(self.weights) {
            if weight > 0 {
                matrix += joints[joint as usize] * (f32::from(weight) / 65535.0);
            }
        }
        let [x, y, z] = [matrix.x_axis, matrix.y_axis, matrix.z_axis].map(|axis| axis.truncate());
        let normal = Vec3::from(self.normal);
        // What keeps it at a right angle to the surface even if a bone is stretched.
        let turned = y.cross(z) * normal.x + z.cross(x) * normal.y + x.cross(y) * normal.z;
        let turned = turned * x.cross(y).dot(z).signum();
        (
            matrix.transform_point3(self.position.into()),
            turned.normalize_or(Vec3::Y),
        )
    }
}

impl Rig {
    /// Where every bone is when nothing plays.
    pub fn rest(&self) -> Pose {
        self.bones.iter().map(|bone| bone.rest).collect()
    }

    /// Where each bone is in the space of the piece.
    pub fn places(&self, pose: &[Place]) -> Vec<Mat4> {
        let mut places: Vec<Mat4> = Vec::with_capacity(self.bones.len());
        for (bone, place) in self.bones.iter().zip(pose) {
            let parent = bone.parent.map_or(self.base, |parent| places[parent]);
            places.push(parent * place.matrix());
        }
        places
    }

    /// What moves a vertex that follows each of the joints.
    pub fn joints(&self, pose: &[Place]) -> Vec<Mat4> {
        let places = self.places(pose);
        let joints = self.joints.iter();
        joints
            .map(|joint| places[joint.bone] * joint.inverse)
            .collect()
    }

    /// A bone by its name. If none has exactly this one, programs may only have spelled it differently.
    pub fn find(&self, name: &str) -> Option<usize> {
        let exact = self.bones.iter().position(|bone| bone.name == name);
        exact.or_else(|| {
            let name = plain(name);
            let mut found = self.bones.iter();
            found.position(|bone| !name.is_empty() && plain(&bone.name) == name)
        })
    }

    /// From its lowest to its highest bone when nothing plays.
    fn height(&self) -> f32 {
        let heights = self.places(&self.rest()).into_iter().map(|at| at.w_axis.y);
        let ends = heights.fold([f32::INFINITY, f32::NEG_INFINITY], |[low, high], at| {
            [low.min(at), high.max(at)]
        });
        (ends[1] - ends[0]).max(0.0)
    }

    /// For each bone, if it is this one or hangs on it.
    fn below(&self, first: usize) -> Arc<[bool]> {
        let mut below = vec![false; self.bones.len()];
        for (index, bone) in self.bones.iter().enumerate() {
            below[index] = index == first || bone.parent.is_some_and(|parent| below[parent]);
        }
        below.into()
    }
}

/// The name of a bone without what differs between files of the same character: a prefix such as
/// `mixamorig:`, capitals, and what stands between words.
fn plain(name: &str) -> String {
    let name = name.rsplit(':').next().unwrap_or(name).to_lowercase();
    let name: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
    match name.strip_prefix("mixamorig") {
        Some(rest) => rest.trim_start_matches(|c: char| c.is_ascii_digit()).into(),
        None => name,
    }
}

/// Gives every name a number if it is there already, so that each is of one thing only.
pub fn unlike(names: impl Iterator<Item = String>, unnamed: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    names
        .map(|name| {
            let name = if name.is_empty() {
                unnamed.to_owned()
            } else {
                name
            };
            let mut own = name.clone();
            let mut number = 2;
            while !seen.insert(own.clone()) {
                own = format!("{name}.{number}");
                number += 1;
            }
            own
        })
        .collect()
}

/// Values at certain times, in seconds.
#[derive(Clone, Default, Debug)]
pub struct Keys<T> {
    pub times: Vec<f32>,
    /// One for each time.
    pub values: Vec<T>,
    /// Each value stays until the next one, instead of moving there evenly.
    pub steps: bool,
}

impl<T: Copy> Keys<T> {
    fn at(&self, time: f32, mix: impl Fn(T, T, f32) -> T) -> Option<T> {
        let next = self.times.partition_point(|&key| key <= time);
        let last = self.values.len().checked_sub(1)?;
        if next == 0 || next > last {
            return Some(self.values[next.min(last)]);
        }
        let before = next - 1;
        if self.steps {
            return Some(self.values[before]);
        }
        let step = self.times[next] - self.times[before];
        let part = (time - self.times[before]) / step.max(1e-9);
        Some(mix(self.values[before], self.values[next], part))
    }

    /// Nothing if the file has nonsense there.
    pub fn new(times: Vec<f32>, values: Vec<T>, steps: bool) -> Option<Self> {
        let fits = !times.is_empty()
            && times.len() == values.len()
            && times.iter().all(|time| time.is_finite())
            && times.is_sorted();
        fits.then_some(Self {
            times,
            values,
            steps,
        })
    }
}

/// How an animation moves one bone.
#[derive(Clone, Debug)]
pub struct BoneTrack {
    pub bone: String,
    /// Where the bone is in the file of the animation when nothing plays.
    pub rest: Place,
    /// How what the bone hangs on is turned then, with y up.
    pub hangs: Quat,
    pub positions: Keys<Vec3>,
    pub rotations: Keys<Quat>,
    pub scales: Keys<Vec3>,
}

/// One animation of a file, such as a walk.
#[derive(Clone, Debug)]
pub struct Animation {
    pub name: String,
    /// In seconds.
    pub length: f32,
    pub tracks: Vec<BoneTrack>,
    /// How strong the shapes of a face are, by their names.
    pub shapes: Vec<(String, Keys<f32>)>,
}

impl Animation {
    /// Starts at the first of its keys and ends at the last. Nothing if it moves nothing.
    pub fn new(
        name: String,
        mut tracks: Vec<BoneTrack>,
        mut shapes: Vec<(String, Keys<f32>)>,
    ) -> Option<Self> {
        let ends_of = |times: &Vec<f32>| times.first().copied().zip(times.last().copied());
        let times = |track: &BoneTrack| {
            let all = [
                &track.positions.times,
                &track.rotations.times,
                &track.scales.times,
            ];
            let ends = all.map(ends_of);
            let ends = ends.into_iter().flatten();
            ends.reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
        };
        let ends = tracks.iter().filter_map(times);
        let ends = ends.chain(shapes.iter().filter_map(|(_, keys)| ends_of(&keys.times)));
        let (start, end) = ends.reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))?;
        for track in &mut tracks {
            let positions = track.positions.times.iter_mut();
            let others = track.rotations.times.iter_mut();
            let others = others.chain(&mut track.scales.times);
            positions.chain(others).for_each(|time| *time -= start);
        }
        for (_, keys) in &mut shapes {
            keys.times.iter_mut().for_each(|time| *time -= start);
        }
        Some(Self {
            name,
            length: end - start,
            tracks,
            shapes,
        })
    }

    /// About how much memory its keys take.
    pub fn bytes(&self) -> u64 {
        let bytes = |track: &BoneTrack| {
            16 * (track.positions.times.len() + track.scales.times.len())
                + 20 * track.rotations.times.len()
        };
        let shapes = self.shapes.iter().map(|(_, keys)| 8 * keys.times.len());
        (self.tracks.iter().map(bytes).sum::<usize>() + shapes.sum::<usize>()) as u64
    }
}

/// How a track fits a bone, whose axes can be others than in the file of the track.
#[derive(Clone, Copy, Debug)]
struct Turn {
    left: Quat,
    right: Quat,
    /// The bone only carries the body, and isn't part of it.
    carries: bool,
}

/// An animation for a certain skeleton, which can be from another file than the animation.
#[derive(Debug)]
pub struct Clip {
    /// No other animation of the same character has it.
    pub name: String,
    pub animation: Arc<Animation>,
    /// The bone that each track moves.
    bones: Vec<Option<usize>>,
    /// The shape of the face that each of its others changes.
    shapes: Vec<Option<usize>>,
    /// What turns the rotations of each track into those of the bone, from the left and the right.
    turns: Vec<Turn>,
    /// The bone that carries the character away, and how far over the ground from start to end.
    travel: Option<(usize, Vec3)>,
    /// The same way in the space of the piece.
    way: Vec3,
}

impl Clip {
    /// Nothing if the skeleton has none of its bones. If `in_place`, it doesn't move the character away
    /// over the ground.
    pub fn new(animation: &Arc<Animation>, rig: &Rig, in_place: bool) -> Option<Self> {
        let exact: HashMap<_, _> = rig.bones.iter().enumerate().map(own_name).collect();
        let mut alike = HashMap::new();
        for (index, bone) in rig.bones.iter().enumerate() {
            alike.entry(plain(&bone.name)).or_insert(index);
        }
        let bone = |track: &BoneTrack| {
            let own = exact.get(track.bone.as_str());
            own.or_else(|| alike.get(&plain(&track.bone))).copied()
        };
        let bones: Vec<_> = animation.tracks.iter().map(bone).collect();
        let shapes = animation.shapes.iter();
        let shapes: Vec<_> = shapes.map(|(name, _)| rig.face.find(name)).collect();
        if bones.iter().chain(&shapes).all(Option::is_none) {
            return None;
        }
        let mut clip = Self {
            name: animation.name.clone(),
            animation: animation.clone(),
            turns: turns(animation, rig, &bones),
            bones,
            shapes,
            travel: None,
            way: Vec3::ZERO,
        };
        if in_place && let Some((bone, own, way)) = clip.find_travel(rig) {
            clip.travel = Some((bone, own));
            // In some animations, somebody who stands comes back a hair beside where they were.
            if way.length() > rig.height() * 0.02 {
                clip.way = way;
            }
        }
        Some(clip)
    }

    fn find_travel(&self, rig: &Rig) -> Option<(usize, Vec3, Vec3)> {
        let [start, end] = [0.0, self.animation.length].map(|time| {
            let mut pose = rig.rest();
            self.apply(time, rig, &mut pose);
            pose
        });
        // The bone nearest to the root. The others follow it.
        let bone = (0..rig.bones.len()).find(|&bone| {
            let way = end[bone].position - start[bone].position;
            way.length_squared() > 1e-10
        })?;
        let parent = rig.bones[bone].parent;
        let parent = parent.map_or(rig.base, |parent| rig.places(&start)[parent]);
        let way = parent.transform_vector3(end[bone].position - start[bone].position);
        let way = way.with_y(0.0);
        let own = parent.inverse().transform_vector3(way);
        own.is_finite().then_some((bone, own, way))
    }

    pub fn length(&self) -> f32 {
        self.animation.length
    }

    /// How strong it makes the shapes of the face. Those that it doesn't have stay as they are.
    fn apply_face(&self, time: f32, strengths: &mut [f32]) {
        for ((_, keys), shape) in self.animation.shapes.iter().zip(&self.shapes) {
            if let Some(shape) = *shape
                && let Some(strength) = keys.at(time, |a, b, part| a + (b - a) * part)
            {
                strengths[shape] = strength;
            }
        }
    }

    /// Moves the bones that it has to where they are at a time from its start.
    pub fn apply(&self, time: f32, rig: &Rig, pose: &mut [Place]) {
        let tracks = self.animation.tracks.iter().zip(&self.turns);
        for ((track, turn), bone) in tracks.zip(&self.bones) {
            let Some(bone) = *bone else {
                continue;
            };
            let rest = &rig.bones[bone].rest;
            let place = &mut pose[bone];
            if let Some(position) = track.positions.at(time, |a, b, part| a.lerp(b, part)) {
                let (own, other) = (rest.position.length(), track.rest.position.length());
                place.position = if other <= 1e-6 && !turn.carries {
                    // Its file doesn't say where it is at rest.
                    turn.left * position
                } else {
                    // Another character can be larger, or its file can count in other units.
                    let is_known = own.min(other) > 1e-6;
                    let ratio = if is_known { own / other } else { 1.0 };
                    rest.position + turn.left * (position - track.rest.position) * ratio
                };
            }
            if let Some(rotation) = track.rotations.at(time, Quat::slerp) {
                place.rotation = (turn.left * rotation * turn.right).normalize();
            }
            if let Some(scale) = track.scales.at(time, |a, b, part| a.lerp(b, part)) {
                // A file that counts in other units can have them in a scale.
                let other = track.rest.scale;
                let is_known = other.abs().min_element() > 1e-6;
                place.scale = if is_known {
                    rest.scale * (scale / other)
                } else {
                    scale
                };
            }
        }
        if let Some((bone, way)) = self.travel {
            pose[bone].position -= way * (time / self.length().max(1e-6)).clamp(0.0, 1.0);
        }
    }
}

/// Programs turn what a skeleton hangs on in different ways: Blender writes it lying down into an FBX file,
/// and upright into a glTF file. This makes up for it, so that an animation from one file fits a character
/// from another. See `Clip::turns`.
fn turns(animation: &Animation, rig: &Rig, bones: &[Option<usize>]) -> Vec<Turn> {
    let (_, base, _) = rig.base.to_scale_rotation_translation();
    // How each bone is turned at rest, and how what it hangs on is.
    let mut rest: Vec<Quat> = Vec::with_capacity(rig.bones.len());
    let mut hangs = Vec::with_capacity(rig.bones.len());
    // Whether it is part of the body, and not only something that carries it.
    let mut is_body = vec![false; rig.bones.len()];
    for joint in &rig.joints {
        is_body[joint.bone] = true;
    }
    let mut is_moved = vec![false; rig.bones.len()];
    for &bone in bones.iter().flatten() {
        is_moved[bone] = true;
    }
    // Whether a part of the body that it hangs on is moved. The axes are right from there on.
    let mut is_below = vec![false; rig.bones.len()];
    for (index, bone) in rig.bones.iter().enumerate() {
        let on = bone.parent.map_or(base, |parent| rest[parent]);
        hangs.push(on);
        rest.push((on * bone.rest.rotation).normalize());
        if let Some(parent) = bone.parent {
            is_body[index] |= is_body[parent];
            is_below[index] = is_below[parent] || is_body[parent] && is_moved[parent];
        }
    }
    let none = Turn {
        left: Quat::IDENTITY,
        right: Quat::IDENTITY,
        carries: false,
    };
    let turn = |(track, bone): (&BoneTrack, &Option<usize>)| match *bone {
        Some(bone) if !is_below[bone] => {
            let left = hangs[bone].inverse() * track.hangs;
            let right = if is_body[bone] {
                Quat::IDENTITY
            } else {
                // It only turns as far as it does in its own file.
                (left * track.rest.rotation).inverse() * rig.bones[bone].rest.rotation
            };
            Turn {
                left,
                right,
                carries: !is_body[bone],
            }
        }
        _ => none,
    };
    animation.tracks.iter().zip(bones).map(turn).collect()
}

fn own_name((index, bone): (usize, &Bone)) -> (&str, usize) {
    (&bone.name, index)
}

/// An animation of a mix, and the value that it is for.
type MixPart = (Arc<Clip>, f32);

/// What a layer shows.
#[derive(Clone, Debug)]
enum Source {
    One(Arc<Clip>),
    /// Several that fit together, such as a walk and a run, each for a value such as a speed. All are
    /// at the same part of their length, so that the feet stay together.
    Mix {
        clips: Vec<MixPart>,
        value: f32,
    },
}

impl Source {
    /// The two that count, and how much the second one does.
    fn pair(&self) -> (&Arc<Clip>, &Arc<Clip>, f32) {
        match self {
            Self::One(clip) => (clip, clip, 0.0),
            Self::Mix { clips, value } => {
                let next = clips.partition_point(|(_, at)| at <= value);
                let (low, high) = (next.saturating_sub(1), next.min(clips.len() - 1));
                let (from, to) = (clips[low].1, clips[high].1);
                let part = (value - from) / (to - from).max(1e-6);
                (&clips[low].0, &clips[high].0, part.clamp(0.0, 1.0))
            }
        }
    }

    fn length(&self) -> f32 {
        let (a, b, part) = self.pair();
        (a.length() * (1.0 - part) + b.length() * part).max(1e-3)
    }

    fn is_like(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::One(a), Self::One(b)) => Arc::ptr_eq(a, b),
            (Self::Mix { clips: a, .. }, Self::Mix { clips: b, .. }) => {
                let same = |((a, at), (b, bt)): (&MixPart, &MixPart)| Arc::ptr_eq(a, b) && at == bt;
                a.len() == b.len() && a.iter().zip(b).all(same)
            }
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
struct Layer {
    source: Source,
    /// The part of its length that was over at the time `since`.
    part: f32,
    since: f32,
    speed: f32,
    repeats: bool,
    /// When it started to show, and how long it takes until only it shows.
    begins: f32,
    fade: f32,
    /// The bones that it moves. Without this, all.
    bones: Option<Arc<[bool]>>,
}

impl Layer {
    /// The part of its length that is over, which passes 1 if it repeats.
    fn whole_part(&self, time: f32) -> f32 {
        // The scene can show a moment from just before a script started it.
        self.part + (time.max(self.begins) - self.since) * self.speed / self.source.length()
    }

    fn part_at(&self, time: f32) -> f32 {
        let part = self.whole_part(time);
        if self.repeats {
            part.rem_euclid(1.0)
        } else {
            part.clamp(0.0, 1.0)
        }
    }

    /// Changes something without a jump.
    fn change(&mut self, time: f32, change: impl FnOnce(&mut Self)) {
        self.part = self.part_at(time);
        self.since = time;
        change(self);
    }

    fn has_ended(&self, time: f32) -> bool {
        let part = self.whole_part(time);
        !self.repeats && (self.speed > 0.0 && part >= 1.0 || self.speed < 0.0 && part <= 0.0)
    }

    /// How much it counts against what is below it.
    fn strength(&self, time: f32, returns: bool) -> f32 {
        let smooth = |part: f32| part * part * (3.0 - 2.0 * part);
        let fade = |seconds: f32| {
            if self.fade > 0.0 {
                smooth((seconds / self.fade).clamp(0.0, 1.0))
            } else if seconds >= 0.0 {
                1.0
            } else {
                0.0
            }
        };
        let mut strength = fade(time - self.begins);
        if returns {
            let left = (1.0 - self.part_at(time)) * self.source.length();
            strength *= fade(left / self.speed.max(1e-6));
            if self.has_ended(time) {
                strength = 0.0;
            }
        }
        strength
    }

    /// How far it goes over the ground in a second, in the space of the piece.
    fn travel(&self, time: f32) -> Vec3 {
        if self.has_ended(time) {
            return Vec3::ZERO;
        }
        let (a, b, mix) = self.source.pair();
        a.way.lerp(b.way, mix) * self.speed / self.source.length()
    }

    fn apply(&self, time: f32, rig: &Rig, strength: f32, pose: &mut Pose) {
        if strength <= 0.0 {
            return;
        }
        let part = self.part_at(time);
        let (a, b, mix) = self.source.pair();
        // Bones that an animation doesn't have are at rest, not where the one before left them.
        let mut own = rig.rest();
        a.apply(part * a.length(), rig, &mut own);
        if mix > 0.0 {
            let mut other = rig.rest();
            b.apply(part * b.length(), rig, &mut other);
            for (place, other) in own.iter_mut().zip(&other) {
                *place = place.mixed(other, mix);
            }
        }
        for (index, (place, own)) in pose.iter_mut().zip(&own).enumerate() {
            if self.bones.as_ref().is_none_or(|bones| bones[index]) {
                *place = place.mixed(own, strength);
            }
        }
    }
}

impl Layer {
    /// The same for the face. On top of others, what it doesn't have stays as they have it.
    fn apply_face(&self, time: f32, rig: &Rig, strength: f32, is_on_top: bool, face: &mut [f32]) {
        // An arm that waves doesn't change the face, but a head that nods can.
        let has_head = self.bones.as_ref().is_none_or(|bones| {
            let moved = rig.bones.iter().zip(bones.iter()).filter(|(_, on)| **on);
            moved.map(|(bone, _)| &bone.name).any(|name| {
                let name = name.as_bytes().windows(4);
                name.into_iter()
                    .any(|part| part.eq_ignore_ascii_case(b"head"))
            })
        });
        if strength <= 0.0 || !has_head {
            return;
        }
        let part = self.part_at(time);
        let (a, b, mix) = self.source.pair();
        let start = || match is_on_top {
            true => face.to_vec(),
            false => rig.face.usual.clone(),
        };
        let (mut own, mut other) = (start(), start());
        a.apply_face(part * a.length(), &mut own);
        if mix > 0.0 {
            b.apply_face(part * b.length(), &mut other);
            for (own, other) in own.iter_mut().zip(&other) {
                *own += (other - *own) * mix;
            }
        }
        for (known, own) in face.iter_mut().zip(&own) {
            *known += (own - *known) * strength;
        }
    }
}

/// More than these can't be told apart while they fade.
const MOST_LAYERS: usize = 6;

/// Something that the game decides in each step, and how it was in the last ones, for pictures from
/// between them and for how things moved since the picture before.
#[derive(Clone, Debug)]
struct Steps<T> {
    known: VecDeque<(f32, T)>,
    /// Since when it is as it is now.
    since: f32,
}

impl<T: Clone + PartialEq> Steps<T> {
    /// How many steps are remembered. Path tracing can skip some pictures.
    const MOST: usize = 16;

    fn new(time: f32, value: T) -> Self {
        Self {
            known: VecDeque::from([(time, value)]),
            since: time,
        }
    }

    /// Times have to come in order.
    fn add(&mut self, time: f32, value: T) {
        if *self.last() != value {
            self.since = time;
        }
        self.known.push_back((time, value));
        if self.known.len() > Self::MOST {
            self.known.pop_front();
        }
    }

    fn last(&self) -> &T {
        &self.known[self.known.len() - 1].1
    }

    fn at(&self, time: f32, mix: impl Fn(&T, &T, f32) -> T) -> T {
        let next = self.known.partition_point(|(known, _)| *known <= time);
        let Some((to, after)) = self.known.get(next) else {
            return self.last().clone();
        };
        let Some((from, before)) = next.checked_sub(1).map(|last| &self.known[last]) else {
            return after.clone();
        };
        mix(before, after, (time - from) / (to - from).max(1e-6))
    }
}

/// Where a body lies that nothing holds up.
#[derive(Clone, Debug)]
struct Lying {
    poses: Steps<Pose>,
    /// Since when it gets up again.
    up: Option<f32>,
}

/// How long it takes to get up, in seconds.
const GETS_UP: f32 = 0.6;

impl Lying {
    /// How much it counts against the animations.
    fn strength(&self, time: f32) -> f32 {
        let part = self.up.map_or(0.0, |up| (time - up) / GETS_UP);
        let part = part.clamp(0.0, 1.0);
        1.0 - part * part * (3.0 - 2.0 * part)
    }

    fn pose(&self, time: f32) -> Pose {
        let mixed = |a: &Pose, b: &Pose, part: f32| {
            let places = a.iter().zip(b);
            places.map(|(a, b)| a.mixed(b, part)).collect()
        };
        self.poses.at(time, mixed)
    }
}

/// What a character plays: one animation or a mix, those before it that still fade out, and those that
/// play once on top.
#[derive(Clone, Default, Debug)]
pub struct Playing {
    base: Vec<Layer>,
    on_top: Vec<Layer>,
    /// What somebody chose. Otherwise they play as they were made.
    speed: Option<f32>,
    /// How its feet stand on uneven ground.
    feet: Option<(Arc<Legs>, Steps<Footing>)>,
    lying: Option<Lying>,
    /// What its face does by itself, or because a script says so.
    mimic: Mimic,
}

/// How an animation plays.
#[derive(Clone, Copy, Debug)]
pub struct Manner {
    pub speed: f32,
    pub repeats: bool,
    /// Seconds until only it shows.
    pub fade: f32,
}

impl Playing {
    fn start(&mut self, time: f32, source: Source, manner: Manner) {
        self.forget(time);
        if let Some(layer) = self.base.last_mut()
            && layer.source.is_like(&source)
            && layer.repeats == manner.repeats
        {
            // It goes on, so a script can say every moment what should play.
            let changed = match (&layer.source, &source) {
                (Source::Mix { value, .. }, Source::Mix { value: new, .. }) => value != new,
                _ => false,
            };
            if changed || layer.speed != manner.speed {
                layer.change(time, |layer| {
                    (layer.source, layer.speed) = (source, manner.speed);
                });
            }
            return;
        }
        let part = if manner.speed < 0.0 && !manner.repeats {
            1.0
        } else {
            0.0
        };
        self.base.push(Layer {
            source,
            part,
            since: time,
            speed: manner.speed,
            repeats: manner.repeats,
            begins: time,
            // There is nothing to fade from.
            fade: if self.base.is_empty() {
                0.0
            } else {
                manner.fade.max(0.0)
            },
            bones: None,
        });
        if self.base.len() > MOST_LAYERS {
            self.base.remove(0);
        }
    }

    /// Lets one animation take over. If it plays already, it goes on.
    pub fn play(&mut self, time: f32, clip: &Arc<Clip>, manner: Manner) {
        self.start(time, Source::One(clip.clone()), manner);
    }

    /// Lets a mix take over. Each animation is for a value, and those on both sides of `value` show.
    pub fn mix(&mut self, time: f32, mut clips: Vec<MixPart>, value: f32, manner: Manner) {
        clips.retain(|(_, at)| at.is_finite());
        clips.sort_by(|a, b| a.1.total_cmp(&b.1));
        if !clips.is_empty() && value.is_finite() {
            self.start(time, Source::Mix { clips, value }, manner);
        }
    }

    /// Plays an animation once on top of what plays, which shows again afterwards. With `from`, only that
    /// bone and those that hang on it move.
    pub fn once(
        &mut self,
        time: f32,
        clip: &Arc<Clip>,
        rig: &Rig,
        from: Option<usize>,
        manner: Manner,
    ) {
        self.forget(time);
        self.on_top.push(Layer {
            source: Source::One(clip.clone()),
            part: 0.0,
            since: time,
            speed: manner.speed.abs().max(1e-3),
            repeats: false,
            begins: time,
            // It has to be gone again at its end.
            fade: manner.fade.clamp(0.0, clip.length() / 2.0),
            bones: from.map(|bone| rig.below(bone)),
        });
        if self.on_top.len() > MOST_LAYERS {
            self.on_top.remove(0);
        }
    }

    /// Goes on from a later place in the animation, in seconds.
    pub fn skip(&mut self, seconds: f32) {
        if let Some(layer) = self.base.last_mut() {
            let way = if layer.speed < 0.0 { -seconds } else { seconds };
            layer.part += way / layer.source.length();
        }
    }

    /// How fast what was played last goes, and what is played next.
    pub fn speed(&self) -> f32 {
        self.speed.unwrap_or(1.0)
    }

    /// Changes how fast the animations play, now and later, not those on top.
    pub fn set_speed(&mut self, time: f32, speed: f32) {
        self.speed = Some(speed);
        if let Some(layer) = self.base.last_mut()
            && layer.speed != speed
        {
            layer.change(time, |layer| layer.speed = speed);
        }
    }

    /// Takes away what can't be seen any more.
    fn forget(&mut self, time: f32) {
        let covers = |layer: &Layer| layer.strength(time, false) >= 1.0;
        if let Some(last) = self.base.iter().rposition(covers) {
            self.base.drain(..last);
        }
        self.on_top.retain(|layer| !layer.has_ended(time));
    }

    /// How it looks at a time, with everything that the ground does to it.
    pub fn pose(&self, time: f32, rig: &Rig) -> Pose {
        let lies = self.lying.as_ref().map_or(0.0, |own| own.strength(time));
        if let Some(lying) = self.lying.as_ref().filter(|_| lies >= 1.0) {
            return lying.pose(time);
        }
        let mut pose = self.animated(time, rig);
        if let Some((legs, steps)) = &self.feet {
            legs.apply(rig, &steps.at(time, Footing::mixed), &mut pose);
        }
        if let Some(lying) = self.lying.as_ref().filter(|_| lies > 0.0) {
            for (place, lies_at) in pose.iter_mut().zip(lying.pose(time)) {
                *place = place.mixed(&lies_at, lies);
            }
        }
        pose
    }

    /// How its feet stood after the last step.
    pub fn footing(&self) -> Option<&Footing> {
        self.feet.as_ref().map(|(_, steps)| steps.last())
    }

    /// From now on, its feet stand like this. Without that, as its animations have them.
    pub fn stand(&mut self, time: f32, legs: &Arc<Legs>, footing: Option<Footing>) {
        match (&mut self.feet, footing) {
            (Some((_, steps)), Some(footing)) => steps.add(time, footing),
            (feet, Some(footing)) => *feet = Some((legs.clone(), Steps::new(time, footing))),
            (feet, None) => *feet = None,
        }
    }

    /// From now on, it lies like this, whatever plays.
    pub fn lie(&mut self, time: f32, pose: Pose) {
        match &mut self.lying {
            Some(lying) if lying.up.is_none() => lying.poses.add(time, pose),
            lying => {
                *lying = Some(Lying {
                    poses: Steps::new(time, pose),
                    up: None,
                });
            }
        }
    }

    pub fn get_up(&mut self, time: f32) {
        if let Some(lying) = &mut self.lying {
            lying.up.get_or_insert(time);
        }
    }

    /// How it lay after the last step.
    pub fn last_lying(&self) -> Option<&Pose> {
        self.lying.as_ref().map(|lying| lying.poses.last())
    }

    /// How far its animations go over the ground in a second, in the space of the piece. Nothing if none of
    /// them goes anywhere.
    pub fn travel(&self, time: f32) -> Option<Vec3> {
        let mut way = Vec3::ZERO;
        let base = self.base.iter().enumerate();
        // There is nothing below the first.
        let base = base.map(|(index, layer)| match index {
            0 => (layer, 1.0),
            _ => (layer, layer.strength(time, false)),
        });
        let on_top = self.on_top.iter().filter(|layer| layer.bones.is_none());
        let on_top = on_top.map(|layer| (layer, layer.strength(time, true)));
        for (layer, strength) in base.chain(on_top) {
            way = way.lerp(layer.travel(time), strength);
        }
        (way != Vec3::ZERO).then_some(way)
    }

    /// How strong each shape of its face is at a time.
    pub fn face(&self, time: f32, rig: &Rig) -> Vec<f32> {
        let mut face = rig.face.usual.clone();
        if face.is_empty() {
            return face;
        }
        // Its body lies as it fell, and the face rests too.
        let is_awake = self.lying.as_ref().is_none_or(|lying| lying.up.is_some());
        if !is_awake {
            self.mimic.apply(time, &rig.face, false, &mut face);
            return face;
        }
        for (index, layer) in self.base.iter().enumerate() {
            let strength = match index {
                0 => 1.0,
                _ => layer.strength(time, false),
            };
            layer.apply_face(time, rig, strength, false, &mut face);
        }
        for layer in &self.on_top {
            layer.apply_face(time, rig, layer.strength(time, true), true, &mut face);
        }
        self.mimic.apply(time, &rig.face, true, &mut face);
        face
    }

    /// Lets a shape of its face go to a strength, in addition to what its animations do.
    pub fn set_face(&mut self, time: f32, shape: usize, strength: f32, fade: f32) {
        self.mimic.set(time, shape, strength, fade);
    }

    /// Lets it blink from now on. Each `seed` does it at other times.
    pub fn blink(&mut self, seed: u64) {
        self.mimic.blink(seed);
    }

    /// Lets its mouth follow a voice.
    pub fn speak(&mut self, time: f32, voice: SharedVoice, speed: f32, repeats: bool) {
        self.mimic.speak(time, voice, speed, repeats);
    }

    /// The voice that its mouth follows plays in another way from now on.
    pub fn change_speech(&mut self, time: f32, said: Said) {
        self.mimic.change_speech(time, said);
    }

    /// How it looks as its animations alone have it.
    pub fn animated(&self, time: f32, rig: &Rig) -> Pose {
        let mut pose = rig.rest();
        for (index, layer) in self.base.iter().enumerate() {
            // There is nothing below the first.
            let strength = match index {
                0 => 1.0,
                _ => layer.strength(time, false),
            };
            layer.apply(time, rig, strength, &mut pose);
        }
        for layer in &self.on_top {
            layer.apply(time, rig, layer.strength(time, true), &mut pose);
        }
        pose
    }

    /// The name of what plays: what was started once on top, or what plays below it.
    pub fn current(&self, time: f32) -> Option<&str> {
        let on_top = self.on_top.iter().rev();
        let mut on_top = on_top.filter(|layer| !layer.has_ended(time));
        let layer = on_top.next().or(self.base.last())?;
        let (a, b, part) = layer.source.pair();
        Some(if part > 0.5 { &b.name } else { &a.name })
    }

    /// If all that repeats nothing has come to its end.
    pub fn has_ended(&self, time: f32) -> bool {
        self.on_top.iter().all(|layer| layer.has_ended(time))
            && self.base.last().is_none_or(|layer| layer.has_ended(time))
    }

    /// If something else was started or still faded in after a time.
    pub fn changed_after(&self, time: f32) -> bool {
        let mut layers = self.base.iter().chain(&self.on_top);
        layers.any(|layer| layer.since.max(layer.begins + layer.fade) > time)
            || (self.feet.as_ref()).is_some_and(|(_, steps)| steps.since > time)
            || self.mimic.changed_after(time)
            || self.lying.as_ref().is_some_and(|lying| {
                lying.poses.since > time || lying.up.is_some_and(|up| up + GETS_UP > time)
            })
    }

    /// If it looks different at another time.
    pub fn moves(&self) -> bool {
        if self.lying.as_ref().is_some_and(|lying| lying.up.is_none()) {
            return false;
        }
        let moves = |layer: &Layer| layer.speed != 0.0 && layer.source.length() > 1e-3;
        self.mimic.moves() || self.base.iter().chain(&self.on_top).any(moves)
    }
}

/// What a character plays, which the game changes while the scene shows it.
pub type SharedPlaying = Arc<RwLock<Playing>>;

/// A ball around the vertices that follow each joint, in the space that they are stored in.
pub fn reach<'a>(
    vertices: impl Iterator<Item = &'a SkinVertex>,
    joints: usize,
) -> Vec<Option<(Vec3, f32)>> {
    let mut corners = vec![[Vec3::INFINITY, Vec3::NEG_INFINITY]; joints];
    let follows = |vertex: &SkinVertex| {
        let position = Vec3::from(vertex.position);
        let used = vertex.joints.into_iter().zip(vertex.weights);
        used.filter(|(_, weight)| *weight > 0)
            .map(move |(joint, _)| (joint as usize, position))
    };
    for (joint, position) in vertices.flat_map(follows) {
        let [low, high] = corners[joint];
        corners[joint] = [low.min(position), high.max(position)];
    }
    let ball = |[low, high]: [Vec3; 2]| ((low + high) / 2.0, low.distance(high) / 2.0);
    let known = |corners: [Vec3; 2]| corners[0].is_finite().then(|| ball(corners));
    corners.into_iter().map(known).collect()
}

/// How many moments of an animation are looked at to find out how far it reaches.
const MOMENTS: usize = 24;

/// A ball around a mesh, wherever its animations move it.
pub fn bounds(rig: &Rig, clips: &[Arc<Clip>], reach: &[Option<(Vec3, f32)>]) -> (Vec3, f32) {
    let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    let mut look = |pose: &Pose| {
        for (joint, ball) in rig.joints(pose).into_iter().zip(reach) {
            if let Some((center, radius)) = ball {
                let axes = [joint.x_axis, joint.y_axis, joint.z_axis];
                let scale = axes.map(|axis| axis.truncate().length());
                let radius = Vec3::splat(radius * scale.into_iter().fold(0.0, f32::max));
                let center = joint.transform_point3(*center);
                (low, high) = (low.min(center - radius), high.max(center + radius));
            }
        }
    };
    look(&rig.rest());
    for clip in clips {
        for moment in 0..MOMENTS {
            let mut pose = rig.rest();
            let part = moment as f32 / (MOMENTS - 1) as f32;
            clip.apply(part * clip.length(), rig, &mut pose);
            look(&pose);
        }
    }
    if !low.is_finite() || !high.is_finite() {
        return (Vec3::ZERO, 0.0);
    }
    // Between two moments it can reach a little further.
    ((low + high) / 2.0, low.distance(high) / 2.0 * 1.05)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use glam::vec3;
    use std::f32::consts::FRAC_PI_2;

    const ALL: Manner = Manner {
        speed: 1.0,
        repeats: true,
        fade: 0.0,
    };

    fn at(position: Vec3) -> Place {
        Place {
            position,
            ..Place::NONE
        }
    }

    /// Two bones, one above the other.
    fn arm() -> Rig {
        let bone = |name: &str, parent, position| Bone {
            name: name.into(),
            parent,
            rest: at(position),
        };
        Rig {
            bones: vec![
                bone("mixamorig:Hips", None, Vec3::Y),
                bone("mixamorig:Spine", Some(0), Vec3::Y),
            ],
            joints: vec![
                Joint {
                    bone: 0,
                    inverse: Mat4::from_translation(-Vec3::Y),
                },
                Joint {
                    bone: 1,
                    inverse: Mat4::from_translation(-2.0 * Vec3::Y),
                },
            ],
            base: Mat4::IDENTITY,
            bends: true,
            face: Face::default(),
        }
    }

    fn animation(name: &str, length: f32, tracks: Vec<BoneTrack>) -> Arc<Animation> {
        Arc::new(Animation {
            name: name.into(),
            length,
            tracks,
            shapes: Vec::new(),
        })
    }

    fn moves(bone: &str, rest: Vec3, to: Vec3, length: f32) -> BoneTrack {
        BoneTrack {
            bone: bone.into(),
            rest: at(rest),
            hangs: Quat::IDENTITY,
            positions: Keys {
                times: vec![0.0, length],
                values: vec![rest, to],
                steps: false,
            },
            rotations: Keys::default(),
            scales: Keys::default(),
        }
    }

    fn turns(bone: &str, angle: f32) -> BoneTrack {
        BoneTrack {
            rotations: Keys {
                times: vec![0.0],
                values: vec![Quat::from_rotation_z(angle)],
                steps: false,
            },
            positions: Keys::default(),
            ..moves(bone, Vec3::Y, Vec3::Y, 1.0)
        }
    }

    fn clip(animation: &Arc<Animation>, rig: &Rig) -> Arc<Clip> {
        Arc::new(Clip::new(animation, rig, false).unwrap())
    }

    #[test]
    fn vertices_follow_their_bones() {
        let rig = arm();
        let vertex = SkinVertex::new(vec3(0.0, 3.0, 0.0), Vec3::X, [(1, 1.0)].into_iter());
        let (rest, normal) = vertex.moved(&rig.joints(&rig.rest()));
        assert!(rest.abs_diff_eq(vec3(0.0, 3.0, 0.0), 1e-5));
        assert!(normal.abs_diff_eq(Vec3::X, 1e-5));
        let bent = clip(
            &animation("bend", 1.0, vec![turns("Spine", FRAC_PI_2)]),
            &rig,
        );
        let mut playing = Playing::default();
        playing.play(0.0, &bent, ALL);
        let joints = rig.joints(&playing.pose(0.5, &rig));
        let (place, normal) = vertex.moved(&joints);
        assert!(place.abs_diff_eq(vec3(-1.0, 2.0, 0.0), 1e-5), "{place}");
        assert!(normal.abs_diff_eq(Vec3::Y, 1e-5), "{normal}");
        // Between both bones it goes half the way.
        let both = SkinVertex::new(
            vec3(0.0, 3.0, 0.0),
            Vec3::X,
            [(0, 0.2), (1, 0.2)].into_iter(),
        );
        assert_eq!(both.weights.map(u32::from).iter().sum::<u32>(), 65535);
        let (place, _) = both.moved(&joints);
        assert!(place.abs_diff_eq(vec3(-0.5, 2.5, 0.0), 1e-3), "{place}");
    }

    #[test]
    fn an_animation_of_a_smaller_character_fits_a_larger_one() {
        let rig = arm();
        // In a file that counts in centimeters, with other names.
        let hips = moves(
            "mixamorig1_Hips",
            Vec3::Y * 50.0,
            vec3(0.0, 25.0, 100.0),
            2.0,
        );
        let walk = animation("walk", 2.0, vec![hips]);
        let away = clip(&walk, &rig);
        let mut playing = Playing::default();
        playing.play(
            0.0,
            &away,
            Manner {
                repeats: false,
                ..ALL
            },
        );
        let end = playing.pose(2.0, &rig)[0].position;
        assert!(end.abs_diff_eq(vec3(0.0, 0.5, 2.0), 1e-5), "{end}");
        assert!(playing.has_ended(2.0) && !playing.has_ended(1.9));
        // In place, only the way over the ground is gone.
        let stays = Arc::new(Clip::new(&walk, &rig, true).unwrap());
        let mut playing = Playing::default();
        playing.play(
            0.0,
            &stays,
            Manner {
                repeats: false,
                ..ALL
            },
        );
        let end = playing.pose(2.0, &rig)[0].position;
        assert!(end.abs_diff_eq(vec3(0.0, 0.5, 0.0), 1e-5), "{end}");
        let other = animation("tail", 1.0, vec![turns("Tail", 1.0)]);
        assert!(Clip::new(&other, &rig, true).is_none());
    }

    #[test]
    fn one_animation_fades_into_the_next() {
        let rig = arm();
        let [low, high] =
            [0.0, 1.0].map(|angle| clip(&animation("turn", 1.0, vec![turns("Hips", angle)]), &rig));
        let angle = |playing: &Playing, time| {
            let rotation = playing.pose(time, &rig)[0].rotation;
            rotation.to_axis_angle().1
        };
        let mut playing = Playing::default();
        // Nothing to fade from.
        let manner = Manner { fade: 1.0, ..ALL };
        playing.play(0.0, &high, manner);
        assert!((angle(&playing, 0.0) - 1.0).abs() < 1e-3);
        playing.play(5.0, &low, manner);
        assert!((angle(&playing, 5.0) - 1.0).abs() < 1e-3);
        assert!((angle(&playing, 5.5) - 0.5).abs() < 0.02);
        // Asked for again, it goes on.
        playing.play(5.5, &low, manner);
        assert!(angle(&playing, 6.0).abs() < 1e-3);
        assert_eq!(playing.base.len(), 2);
        playing.play(9.0, &high, manner);
        assert_eq!(playing.base.len(), 2);
    }

    #[test]
    fn a_mix_keeps_its_step_when_the_speed_changes() {
        let rig = arm();
        let walk = moves("Hips", Vec3::Y, vec3(0.0, 3.0, 0.0), 2.0);
        let run = moves("Hips", Vec3::Y, vec3(0.0, 5.0, 0.0), 1.0);
        let walk = clip(&animation("walk", 2.0, vec![walk]), &rig);
        let run = clip(&animation("run", 1.0, vec![run]), &rig);
        let clips = || vec![(run.clone(), 6.0), (walk.clone(), 2.0)];
        let mut playing = Playing::default();
        playing.mix(0.0, clips(), 0.0, ALL);
        let height = |playing: &Playing, time| playing.pose(time, &rig)[0].position.y;
        // Half the walk.
        assert!((height(&playing, 1.0) - 2.0).abs() < 1e-4);
        assert_eq!(playing.current(1.0), Some("walk"));
        playing.mix(1.0, clips(), 9.0, ALL);
        // Half the run.
        assert!((height(&playing, 1.0) - 3.0).abs() < 1e-4);
        assert!((height(&playing, 1.25) - 4.0).abs() < 1e-4);
        assert_eq!(playing.current(1.0), Some("run"));
        playing.mix(1.25, clips(), 4.0, ALL);
        assert!((height(&playing, 1.25) - 3.25).abs() < 1e-3);
        assert_eq!(playing.base.len(), 1);
    }

    #[test]
    fn what_plays_once_ends_and_moves_only_its_part() {
        let rig = arm();
        let idle = clip(&animation("idle", 1.0, vec![turns("Hips", 0.0)]), &rig);
        let wave = vec![turns("Hips", 1.0), turns("Spine", 1.0)];
        let wave = clip(&animation("wave", 2.0, wave), &rig);
        let mut playing = Playing::default();
        playing.play(0.0, &idle, ALL);
        let manner = Manner { fade: 0.2, ..ALL };
        playing.once(1.0, &wave, &rig, rig.find("spine"), manner);
        assert_eq!(playing.current(1.5), Some("wave"));
        let angles = |time| {
            let pose = playing.pose(time, &rig);
            [0, 1].map(|bone: usize| pose[bone].rotation.to_axis_angle().1)
        };
        assert!(angles(1.0)[1].abs() < 1e-3);
        let [hips, spine] = angles(2.0);
        assert!(hips.abs() < 1e-3 && (spine - 1.0).abs() < 1e-3);
        assert!(angles(3.0)[1].abs() < 1e-3);
        assert_eq!(playing.current(3.0), Some("idle"));
    }

    #[test]
    fn what_is_asked_for_in_every_step_goes_on() {
        let rig = arm();
        let fall = moves("Hips", Vec3::Y, vec3(0.0, 3.0, 0.0), 0.5);
        let fall = clip(&animation("fall", 0.5, vec![fall]), &rig);
        let mut playing = Playing::default();
        let manner = Manner {
            repeats: false,
            fade: 0.2,
            ..ALL
        };
        for step in 0..120 {
            let time = step as f32 / 60.0;
            playing.play(time, &fall, manner);
            let height = playing.pose(time, &rig)[0].position.y;
            assert!((height - (1.0 + 4.0 * time).min(3.0)).abs() < 1e-3);
        }
        assert!(playing.has_ended(2.0) && !playing.changed_after(1.0));
        // A file that doesn't say where the hips are at rest.
        let away = BoneTrack {
            rest: at(Vec3::ZERO),
            ..moves("Hips", Vec3::Y, Vec3::Y * 2.0, 1.0)
        };
        let away = clip(&animation("away", 1.0, vec![away]), &rig);
        playing.play(3.0, &away, ALL);
        assert!((playing.pose(3.5, &rig)[0].position.y - 1.5).abs() < 1e-4);
        assert!(playing.changed_after(2.0));
    }

    #[test]
    fn a_character_stays_where_its_own_file_has_it() {
        let mut rig = arm();
        let moved =
            |bone: &mut Bone| bone.parent = Some(bone.parent.map_or(0, |parent| parent + 1));
        rig.bones.iter_mut().for_each(moved);
        let armature = Bone {
            name: "Armature".into(),
            parent: None,
            rest: at(Vec3::X * 2.0),
        };
        rig.bones.insert(0, armature);
        rig.joints.iter_mut().for_each(|joint| joint.bone += 1);
        // The other file has it in the middle.
        let other = moves("Armature", Vec3::ZERO, Vec3::Z, 1.0);
        let mut pose = rig.rest();
        clip(&animation("walk", 1.0, vec![other]), &rig).apply(1.0, &rig, &mut pose);
        assert!(pose[0].position.abs_diff_eq(vec3(2.0, 0.0, 1.0), 1e-5));
    }

    /// Blender writes the same character lying down and in centimeters into an FBX file, and upright into
    /// a glTF file.
    #[test]
    fn animations_fit_however_the_skeleton_hangs() {
        fn one<T>(value: T) -> Keys<T> {
            Keys {
                times: vec![0.0],
                values: vec![value],
                steps: false,
            }
        }
        let lies = Quat::from_rotation_x(-FRAC_PI_2);
        let rig = |lies: Quat, size: f32| {
            let armature = Place {
                rotation: lies,
                scale: Vec3::splat(size),
                ..at(Vec3::ZERO)
            };
            let hips = Place {
                rotation: lies.inverse(),
                ..at(lies.inverse() * Vec3::Y / size)
            };
            let bone = |name: &str, parent, rest| Bone {
                name: name.into(),
                parent,
                rest,
            };
            let bones = vec![
                bone("Armature", None, armature),
                bone("Hips", Some(0), hips),
                bone("Spine", Some(1), at(Vec3::Y / size)),
            ];
            let joint = |bone| Joint {
                bone,
                inverse: Mat4::IDENTITY,
            };
            Rig {
                bones,
                joints: vec![joint(1), joint(2)],
                base: Mat4::IDENTITY,
                bends: true,
                face: Face::default(),
            }
        };
        let rigs = [rig(lies, 0.01), rig(Quat::IDENTITY, 1.0)];
        // Each bone turns, and the hips go up and to the front.
        let track = |rig: &Rig, bone: usize, turn: Quat, way: Vec3| {
            let Bone { name, parent, rest } = &rig.bones[bone];
            let hangs = match parent {
                Some(0) => rig.bones[0].rest.rotation,
                _ => Quat::IDENTITY,
            };
            let size = if bone == 0 {
                1.0
            } else {
                rig.bones[0].rest.scale.x
            };
            BoneTrack {
                bone: name.clone(),
                rest: *rest,
                hangs,
                positions: one(rest.position + hangs.inverse() * way / size),
                rotations: one(hangs.inverse() * turn * hangs * rest.rotation),
                scales: one(rest.scale),
            }
        };
        for with_armature in [false, true] {
            let [lying, upright] = [0, 1].map(|from: usize| {
                let rig = &rigs[from];
                let mut tracks = vec![
                    track(rig, 1, Quat::from_rotation_y(0.7), vec3(0.0, 0.2, 0.5)),
                    track(rig, 2, Quat::from_rotation_z(0.4), Vec3::ZERO),
                ];
                if with_armature {
                    tracks.push(track(rig, 0, Quat::from_rotation_y(0.3), Vec3::ZERO));
                }
                animation("turn", 1.0, tracks)
            });
            let places = |rig: &Rig, animation| {
                let mut pose = rig.rest();
                clip(animation, rig).apply(0.0, rig, &mut pose);
                let places = rig.places(&pose);
                let ends = places.iter().map(|place| {
                    let (size, turn, position) = place.to_scale_rotation_translation();
                    (size, turn, position)
                });
                ends.collect::<Vec<_>>()
            };
            for (own, other) in [(&lying, &upright), (&upright, &lying)] {
                let rig = if Arc::ptr_eq(own, &lying) {
                    &rigs[0]
                } else {
                    &rigs[1]
                };
                let pairs = places(rig, own).into_iter().zip(places(rig, other));
                for (own, other) in pairs {
                    assert!(own.0.abs_diff_eq(other.0, 1e-4), "{own:?} {other:?}");
                    assert!(own.1.angle_between(other.1) < 1e-3, "{own:?} {other:?}");
                    assert!(own.2.abs_diff_eq(other.2, 1e-4), "{own:?} {other:?}");
                }
            }
        }
    }

    #[test]
    fn a_ball_holds_what_animations_reach() {
        let rig = arm();
        let vertex = |y| SkinVertex::new(vec3(0.0, y, 0.0), Vec3::X, [(1, 1.0)].into_iter());
        let vertices = [vertex(2.0), vertex(4.0)];
        let reach = reach(vertices.iter(), 2);
        assert!(reach[0].is_none() && reach[1] == Some((Vec3::Y * 3.0, 1.0)));
        let away = moves("Hips", Vec3::Y, vec3(9.0, 1.0, 0.0), 1.0);
        let away = clip(&animation("away", 1.0, vec![away]), &rig);
        let (center, radius) = bounds(&rig, std::slice::from_ref(&away), &reach);
        for x in [0.0, 9.0] {
            assert!(center.distance(vec3(x, 4.0, 0.0)) <= radius);
        }
    }

    #[test]
    fn every_bone_has_a_name_of_its_own() {
        let names = ["a", "", "a", ""].map(String::from).into_iter();
        assert_eq!(unlike(names, "Bone"), ["a", "Bone", "a.2", "Bone.2"]);
        assert_eq!(plain("mixamorig12:LeftUpLeg"), plain("Left_Up_Leg"));
        assert_ne!(plain("Hand.L"), plain("Hand.R"));
    }
}
