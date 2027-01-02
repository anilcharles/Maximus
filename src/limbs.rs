//! The parts of a body: legs that stand on what is under them, and limbs that fall when nothing holds them
//! up. They are found by how bones hang on each other, how large the parts are and what programs usually
//! call them, so that nobody has to set up anything.

use glam::{Mat4, Quat, Vec3};

use crate::skeleton::{Place, Pose, Rig, SkinVertex};

/// Steeper ground turns a foot no further.
const MOST_TURNED: f32 = 0.7;
/// How far up and down a foot goes to find the ground, as a part of the leg.
const REACH: f32 = 0.5;
/// How quickly feet follow, per second. Without that they would jump up a stair.
const FOLLOWS: f32 = 15.0;
/// More limbs cost more, and nobody sees them.
const MOST_LIMBS: usize = 20;
/// A part this small against the whole body, such as a finger, belongs to what it hangs on.
const SMALL: f32 = 0.11;
/// That many vertices are enough to know how large a limb is.
const VERTICES: usize = 20_000;

/// The bones of a leg, and where the foot is when it stands, in the space of the piece.
#[derive(Clone, Debug)]
pub struct Leg {
    thigh: usize,
    shin: usize,
    foot: usize,
    /// How high the bone of the foot is then.
    ankle: f32,
    length: f32,
}

/// All legs of a skeleton, and the bone that carries them.
#[derive(Clone, Debug)]
pub struct Legs {
    hips: usize,
    legs: Vec<Leg>,
    /// Where its toes point to, level.
    ahead: Vec3,
}

/// How a body stands on uneven ground, in the space of the piece: how far its hips are moved, and how far
/// each foot is moved and turned.
#[derive(Clone, PartialEq, Debug)]
pub struct Footing {
    hips: Vec3,
    feet: Vec<(Vec3, Quat)>,
}

fn is_named(name: &str, words: &[&str]) -> bool {
    words.iter().any(|word| name.contains(word))
}

fn letters(name: &str) -> String {
    let name = name.to_lowercase();
    name.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Going by the names that bones have in Mixamo, Blender and Unreal.
pub fn is_foot(name: &str) -> bool {
    let name = name.to_lowercase();
    let parts: Vec<_> = name.split(|letter: char| !letter.is_alphabetic()).collect();
    is_named(&name, &["foot", "hoof", "paw"])
        && !is_named(
            &name,
            &["toe", "ball", "roll", "pole", "target", "ctrl", "control"],
        )
        && !parts.contains(&"ik")
        && !parts.contains(&"end")
}

fn is_thigh(name: &str) -> bool {
    is_named(&letters(name), &["thigh", "upleg", "upperleg", "legupper"])
}

fn is_shin(name: &str) -> bool {
    let plain = letters(name);
    is_named(&plain, &["shin", "calf", "knee", "leg"]) && !is_thigh(name)
}

/// The turn of a matrix without its size.
fn turn_of(place: Mat4) -> Quat {
    let turn = place.to_scale_rotation_translation().1.normalize();
    if turn.is_finite() {
        turn
    } else {
        Quat::IDENTITY
    }
}

fn smooth(part: f32) -> f32 {
    let part = part.clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

impl Legs {
    /// Nothing for what has no two legs.
    pub fn new(rig: &Rig) -> Option<Self> {
        let places = rig.places(&rig.rest());
        let at = |bone: usize| places[bone].w_axis.truncate();
        let parents = |bone: usize| {
            std::iter::successors(rig.bones[bone].parent, |bone| rig.bones[*bone].parent)
        };
        let mut legs: Vec<Leg> = Vec::new();
        let mut ahead = Vec3::ZERO;
        for (foot, bone) in rig.bones.iter().enumerate() {
            // The lower one of two that are both called so is a part of the first.
            if !is_foot(&bone.name) || parents(foot).any(|bone| is_foot(&rig.bones[bone].name)) {
                continue;
            }
            // A bone can be cut in two. The upper end is where it bends.
            let upper_end = |from: usize, is: fn(&str) -> bool| {
                let mut above = parents(from).skip_while(|bone| !is(&rig.bones[*bone].name));
                let first = above.next()?;
                let same = above.take_while(|bone| is(&rig.bones[*bone].name));
                Some(same.last().unwrap_or(first))
            };
            let shin = upper_end(foot, is_shin).or(rig.bones[foot].parent);
            let Some(shin) = shin else { continue };
            let thigh = upper_end(shin, is_thigh).or(rig.bones[shin].parent);
            let Some(thigh) = thigh else { continue };
            let length = at(thigh).distance(at(shin)) + at(shin).distance(at(foot));
            let is_bent = at(thigh).distance(at(shin)) < length * 0.1
                || at(shin).distance(at(foot)) < length * 0.1;
            if is_bent || !(length.is_finite() && length > 1e-4) {
                continue;
            }
            let toes = (rig.bones.iter().enumerate()).filter(|(_, bone)| bone.parent == Some(foot));
            let toes = toes.map(|(toe, _)| (at(toe) - at(foot)).with_y(0.0));
            ahead += toes.fold(Vec3::ZERO, |a, b| {
                if a.length_squared() > b.length_squared() {
                    a
                } else {
                    b
                }
            });
            legs.push(Leg {
                thigh,
                shin,
                foot,
                ankle: at(foot).y,
                length,
            });
        }
        // The lowest bone that all of them hang on.
        let first = legs.first()?.thigh;
        let carries =
            |bone: &usize| (legs.iter()).all(|leg| parents(leg.thigh).any(|above| above == *bone));
        let hips = parents(first).find(carries)?;
        (2..=8).contains(&legs.len()).then(|| Self {
            hips,
            legs,
            // Files have their characters look this way.
            ahead: ahead.try_normalize().unwrap_or(Vec3::Z),
        })
    }

    fn still(&self) -> Footing {
        Footing {
            hips: Vec3::ZERO,
            feet: vec![(Vec3::ZERO, Quat::IDENTITY); self.legs.len()],
        }
    }

    /// How far down hips and feet can go, in the space of the piece.
    pub fn reach(&self) -> f32 {
        let lengths = self.legs.iter().map(|leg| leg.length);
        lengths.fold(0.0, f32::max) * REACH
    }

    /// How it stands a step later. `floor` is how high the ground is that the object stands on, and
    /// `ground` finds what is below a place down to some distance: how high that is, and which way it looks.
    #[allow(clippy::too_many_arguments)]
    pub fn stand(
        &self,
        rig: &Rig,
        pose: &[Place],
        before: Option<&Footing>,
        object: Mat4,
        floor: f32,
        is_on_floor: bool,
        seconds: f32,
        ground: impl Fn(Vec3, f32) -> Option<(f32, Vec3)>,
    ) -> Footing {
        let still = self.still();
        let before = before.unwrap_or(&still);
        let places = rig.places(pose);
        let (size, turn, _) = object.to_scale_rotation_translation();
        let back = object.inverse();
        let up = |height: f32| back.transform_vector3(Vec3::Y * height);
        let part = 1.0 - (-FOLLOWS * seconds).exp();
        let near = |from: Vec3, to: Vec3, scale: f32| match from.distance(to) < scale * 1e-4 {
            true => to,
            false => from.lerp(to, part),
        };
        let mut lowest = 0.0_f32;
        let mut feet = Vec::with_capacity(self.legs.len());
        for (leg, (lift, turned)) in self.legs.iter().zip(&before.feet) {
            let at = places[leg.foot].w_axis.truncate();
            let reach = leg.length * size.y.abs() * REACH;
            let from = object.transform_point3(at).with_y(floor + reach);
            let found = is_on_floor.then(|| ground(from, reach * 2.0)).flatten();
            let (mut height, mut slope) = (0.0, Quat::IDENTITY);
            if let Some((there, normal)) = found {
                height = (there - floor).clamp(-reach, reach);
                // One that is in the air doesn't know the ground yet.
                let lifted = (at.y - leg.ankle) / leg.length;
                let stands = 1.0 - smooth((lifted - 0.04) / 0.2);
                let normal = turn.inverse() * normal;
                if normal.y > 0.2 {
                    let whole = Quat::from_rotation_arc(Vec3::Y, normal.normalize());
                    let angle = 2.0 * whole.w.clamp(-1.0, 1.0).acos();
                    let most = (MOST_TURNED / angle.max(1e-6)).min(1.0);
                    slope = Quat::IDENTITY.slerp(whole, most * stands);
                }
            }
            lowest = lowest.min(height);
            let slope = match turned.dot(slope).abs() > 1.0 - 1e-7 {
                true => slope,
                false => turned.slerp(slope, part).normalize(),
            };
            feet.push((near(*lift, up(height), leg.length), slope));
        }
        Footing {
            hips: near(before.hips, up(lowest), self.legs[0].length),
            feet,
        }
    }

    /// Bends the legs so that the feet are where the ground is.
    pub fn apply(&self, rig: &Rig, footing: &Footing, pose: &mut Pose) {
        if *footing == self.still() {
            return;
        }
        let places = rig.places(pose);
        let parent = |bone: usize| rig.bones[bone].parent.map_or(rig.base, |on| places[on]);
        let moved = parent(self.hips).inverse().transform_vector3(footing.hips);
        if moved.is_finite() {
            pose[self.hips].position += moved;
        }
        for (leg, (lift, turn)) in self.legs.iter().zip(&footing.feet) {
            let [hip, knee, ankle] =
                [leg.thigh, leg.shin, leg.foot].map(|bone| places[bone].w_axis.truncate());
            let (upper, lower) = (knee - hip, ankle - knee);
            let (long, short) = (upper.length(), lower.length());
            let way = ankle + *lift - (hip + footing.hips);
            // A leg that is stretched already stays so, and no other one gets quite straight.
            let most = (ankle - hip).length().max((long + short) * 0.999);
            let far = way
                .length()
                .clamp((long - short).abs() * 1.001 + 1e-6, most.max(2e-6));
            let (Some(way), Some(old)) = (way.try_normalize(), (ankle - hip).try_normalize())
            else {
                continue;
            };
            // The knee keeps its side. A straight leg bends to where the toes point.
            let across = Quat::from_rotation_arc(old, way) * upper.reject_from_normalized(old);
            let side = match across.length() > long * 0.02 {
                true => across,
                false => self.ahead,
            };
            let Some(side) = side.reject_from_normalized(way).try_normalize() else {
                continue;
            };
            let along = (long * long - short * short + far * far) / (2.0 * far);
            let out = (long * long - along * along).max(0.0).sqrt();
            let new_upper = way * along + side * out;
            let new_lower = way * far - new_upper;
            let arc = |from: Vec3, to: Vec3| {
                Quat::from_rotation_arc(from.normalize_or(Vec3::Y), to.normalize_or(Vec3::Y))
            };
            let (first, second) = (arc(upper, new_upper), arc(lower, new_lower));
            // Every bone is turned in the space of the one that it hangs on, which is turned too.
            let own = |bone: usize| turn_of(places[bone]);
            let on = |bone: usize| turn_of(parent(bone));
            let turned = [
                (leg.thigh, Quat::IDENTITY, first),
                (leg.shin, first, second),
                (leg.foot, second, *turn),
            ];
            for (bone, above, turn) in turned {
                let rotation = (above * on(bone)).inverse() * turn * own(bone);
                if rotation.is_finite() {
                    pose[bone].rotation = rotation.normalize();
                }
            }
        }
    }
}

impl Footing {
    pub fn mixed(&self, other: &Self, part: f32) -> Self {
        let feet = self.feet.iter().zip(&other.feet);
        Self {
            hips: self.hips.lerp(other.hips, part),
            feet: feet
                .map(|(a, b)| (a.0.lerp(b.0, part), a.1.slerp(b.1, part)))
                .collect(),
        }
    }
}

/// How a limb hangs on another one, as far as it can turn there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hinge {
    /// Around one line only, and only to one side, such as a knee.
    One { most: f32 },
    /// To all sides, and around itself.
    All { swing: f32, twist: f32 },
}

/// A part of a body that falls as one piece.
#[derive(Clone, Debug)]
pub struct Limb {
    pub bone: usize,
    /// The limb that it hangs on, which is always earlier in the list.
    pub on: Option<usize>,
    /// Where the round part of it is, from one end to the other, and how thick. As seen from the bone, but as
    /// large as in the space of the piece.
    pub ends: [Vec3; 2],
    pub radius: f32,
    /// How much of the whole body it is.
    pub share: f32,
    pub hinge: Hinge,
    /// How the joint is turned, as seen from the limb that it hangs on and from itself, when nothing plays.
    /// It bends around the x axis of this.
    pub joint: [Quat; 2],
}

/// Everything that falls when a body does.
#[derive(Clone, Debug, Default)]
pub struct Limbs(pub Vec<Limb>);

impl Limbs {
    /// Empty for what can't fall like a body.
    pub fn new<'a>(
        rig: &Rig,
        legs: Option<&Legs>,
        skins: impl Iterator<Item = &'a SkinVertex> + Clone,
    ) -> Self {
        let rest = rig.rest();
        let (places, joints) = (rig.places(&rest), rig.joints(&rest));
        let mut points: Vec<Vec<Vec3>> = vec![Vec::new(); rig.bones.len()];
        let step = skins.clone().count().div_ceil(VERTICES).max(1);
        for vertex in skins.step_by(step) {
            let strongest = (0..4).max_by_key(|&slot| vertex.weights[slot]);
            let joint = vertex.joints[strongest.unwrap_or(0)] as usize;
            let at = vertex.moved(&joints).0;
            if let Some(joint) = rig.joints.get(joint).filter(|_| at.is_finite()) {
                points[joint.bone].push(at);
            }
        }
        let size = size_of(points.iter().flatten());
        if !(size.is_finite() && size > 1e-4) {
            return Self::default();
        }
        let mut small = SMALL * size;
        let found = loop {
            let found = whole_limbs(rig, points.clone(), small);
            if found.iter().filter(|points| !points.is_empty()).count() <= MOST_LIMBS {
                break found;
            }
            small *= 1.25;
        };
        let mut limbs: Vec<Limb> = Vec::new();
        for (bone, points) in found.iter().enumerate() {
            if points.is_empty() {
                continue;
            }
            let mut above =
                std::iter::successors(rig.bones[bone].parent, |bone| rig.bones[*bone].parent);
            let on = above.find_map(|bone| limbs.iter().position(|limb| limb.bone == bone));
            if on.is_none() && !limbs.is_empty() {
                // Something loose beside the body would fall alone.
                continue;
            }
            limbs.push(limb(
                rig, legs, &places, &found, bone, on, points, &limbs, size,
            ));
        }
        let whole: f32 = limbs.iter().map(|limb| limb.share).sum();
        for limb in &mut limbs {
            // A thin arm still has some weight, because light things on heavy ones shake.
            limb.share = (limb.share / whole.max(1e-12)).max(0.02);
        }
        if limbs.len() < 3 {
            limbs.clear();
        }
        Self(limbs)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Where all bones are when the limbs are at `places`, as seen from the object. `pose` is what was
    /// there before.
    pub fn pose(&self, rig: &Rig, object: Mat4, places: &[(Vec3, Quat)], pose: &[Place]) -> Pose {
        let back = object.inverse();
        let turned = turn_of(object).inverse();
        let mut pose = pose.to_vec();
        let mut all: Vec<Mat4> = Vec::with_capacity(pose.len());
        let mut limbs = self.0.iter().zip(places).peekable();
        for (bone, place) in pose.iter_mut().enumerate() {
            let on = rig.bones[bone].parent.map_or(rig.base, |on| all[on]);
            if let Some((limb, (at, turn))) = limbs.next_if(|(limb, _)| limb.bone == bone) {
                let rotation = turn_of(on).inverse() * turned * *turn;
                if rotation.is_finite() {
                    place.rotation = rotation.normalize();
                }
                // The others can't come off.
                let position = on.inverse().transform_point3(back.transform_point3(*at));
                if limb.on.is_none() && position.is_finite() {
                    place.position = position;
                }
            }
            all.push(on * place.matrix());
        }
        pose
    }
}

/// From one corner to the other of a box around points.
fn size_of<'a>(points: impl Iterator<Item = &'a Vec3>) -> f32 {
    let ends = points.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), &at| {
        (low.min(at), high.max(at))
    });
    if ends.0.is_finite() {
        ends.0.distance(ends.1)
    } else {
        0.0
    }
}

/// Gives the points of what is small to what it hangs on.
fn whole_limbs(rig: &Rig, mut points: Vec<Vec<Vec3>>, small: f32) -> Vec<Vec<Vec3>> {
    for bone in (0..points.len()).rev() {
        if points[bone].len() < 4 || size_of(points[bone].iter()) < small {
            let own = std::mem::take(&mut points[bone]);
            if let Some(on) = rig.bones[bone].parent {
                points[on].extend(own);
            }
        }
    }
    points
}

/// The value that a part of all values is below.
fn part_of(values: &mut [f32], part: f32) -> f32 {
    values.sort_unstable_by(f32::total_cmp);
    values[((values.len() - 1) as f32 * part) as usize]
}

#[allow(clippy::too_many_arguments)]
fn limb(
    rig: &Rig,
    legs: Option<&Legs>,
    places: &[Mat4],
    found: &[Vec<Vec3>],
    bone: usize,
    on: Option<usize>,
    points: &[Vec3],
    limbs: &[Limb],
    size: f32,
) -> Limb {
    let origin = places[bone].w_axis.truncate();
    let turn = turn_of(places[bone]);
    // From this joint to the next one, or to the middle of what hangs there.
    let below: Vec<usize> = (bone + 1..found.len())
        .filter(|&other| !found[other].is_empty())
        .filter(|&other| {
            let mut above =
                std::iter::successors(rig.bones[other].parent, |bone| rig.bones[*bone].parent);
            above.find(|above| !found[*above].is_empty()) == Some(bone)
        })
        .collect();
    let middle = points.iter().sum::<Vec3>() / points.len() as f32;
    let next = match below[..] {
        [one] => places[one].w_axis.truncate(),
        _ => middle,
    };
    let along = (next - origin).try_normalize().unwrap_or(Vec3::Y);
    let thick = |axis: Vec3| {
        let mut ends: Vec<_> = points.iter().map(|at| (at - middle).dot(axis)).collect();
        let (low, high) = (part_of(&mut ends, 0.03), part_of(&mut ends, 0.97));
        let mut out: Vec<_> = (points.iter())
            .map(|at| (at - middle).reject_from_normalized(axis).length())
            .collect();
        (low, high, part_of(&mut out, 0.6))
    };
    // Hips and chests are wider than they are long.
    let is_leaf = below.len() == 1 || below.is_empty();
    let sides = [along, turn * Vec3::X, turn * Vec3::Y, turn * Vec3::Z];
    let sides = &sides[..if is_leaf { 1 } else { 4 }];
    let long = |axis: &&Vec3| {
        let (low, high, _) = thick(**axis);
        high - low
    };
    let axis = *(sides.iter())
        .max_by(|a, b| long(a).total_cmp(&long(b)))
        .expect("there is one");
    let (low, high, out) = thick(axis);
    let radius = out.min((high - low) / 2.0).max(size * 0.012);
    let (low, high) = (
        (low + radius).min((low + high) / 2.0),
        (high - radius).max((low + high) / 2.0),
    );
    let ends = [low, high].map(|at| turn.inverse() * (middle + axis * at - origin));
    let share = radius * radius * (high - low + radius * 4.0 / 3.0);

    let name = letters(&rig.bones[bone].name);
    let ahead = legs.map_or(Vec3::Z, |legs| legs.ahead);
    let is_knee = legs.is_some_and(|legs| legs.legs.iter().any(|leg| leg.shin == bone));
    let is_elbow = is_named(&name, &["forearm", "lowerarm", "elbow", "armlower"]);
    // Knees bend to the back and elbows to the front.
    let bends = if is_knee { -ahead } else { ahead };
    let line = along.cross(bends).try_normalize();
    let (hinge, line) = match line {
        Some(line) if is_knee || is_elbow => (Hinge::One { most: 2.4 }, line),
        _ => {
            let is = |words: &[&str]| is_named(&name, words);
            let (swing, twist) =
                if legs.is_some_and(|legs| legs.legs.iter().any(|leg| leg.foot == bone)) {
                    (0.5, 0.2)
                } else if is_thigh(&rig.bones[bone].name) {
                    (1.0, 0.4)
                } else if is(&["shoulder", "clavicle", "collar"]) {
                    (0.3, 0.2)
                } else if is(&["arm"]) {
                    (1.6, 0.8)
                } else if is(&["head", "neck"]) {
                    (0.6, 0.6)
                } else if is(&["spine", "chest", "torso", "hips", "pelvis", "waist"]) {
                    (0.35, 0.25)
                } else {
                    (0.7, 0.4)
                };
            (Hinge::All { swing, twist }, along)
        }
    };
    let joint = Quat::from_rotation_arc(Vec3::X, line);
    let parent = on.map_or(Quat::IDENTITY, |on| turn_of(places[limbs[on].bone]));
    Limb {
        bone,
        on,
        ends,
        radius,
        share,
        hinge,
        joint: [parent.inverse() * joint, turn.inverse() * joint],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skeleton::Bone;
    use glam::vec3;

    /// Two legs that hang on hips, each bone at its height, with these names.
    fn rig(names: [&str; 4], sides: [&str; 2]) -> Rig {
        let bone = |name: String, parent, position| Bone {
            name,
            parent,
            rest: Place {
                position,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            },
        };
        let mut bones = vec![bone("root".into(), None, Vec3::ZERO)];
        bones.push(bone("pelvis".into(), Some(0), Vec3::Y));
        for (side, x) in sides.into_iter().zip([0.1, -0.1]) {
            let steps = [
                vec3(x, -0.1, 0.0),
                vec3(0.0, -0.4, 0.0),
                vec3(0.0, -0.4, 0.0),
                vec3(0.0, -0.05, 0.15),
            ];
            for (place, (name, step)) in names.iter().zip(steps).enumerate() {
                let on = if place == 0 { 1 } else { bones.len() - 1 };
                bones.push(bone(name.replace('*', side), Some(on), step));
            }
        }
        Rig {
            bones,
            joints: Vec::new(),
            base: Mat4::IDENTITY,
            bends: true,
            face: Default::default(),
        }
    }

    #[test]
    fn legs_are_found_however_programs_call_them() {
        let all = [
            (["*UpLeg", "*Leg", "*Foot", "*ToeBase"], ["Left", "Right"]),
            (["thigh_*", "calf_*", "foot_*", "ball_*"], ["l", "r"]),
            (["thigh.*", "shin.*", "foot.*", "toe.*"], ["L", "R"]),
            (
                [
                    "Bip01 * Thigh",
                    "Bip01 * Calf",
                    "Bip01 * Foot",
                    "Bip01 * Toe0",
                ],
                ["L", "R"],
            ),
        ];
        for (names, sides) in all {
            let legs = Legs::new(&rig(names, sides)).expect(names[0]);
            assert_eq!(legs.hips, 1);
            let found = legs.legs.iter().map(|leg| [leg.thigh, leg.shin, leg.foot]);
            assert_eq!(
                found.collect::<Vec<_>>(),
                [[2, 3, 4], [6, 7, 8]],
                "{names:?}"
            );
            assert!(legs.ahead.abs_diff_eq(Vec3::Z, 1e-5));
        }
        assert!(Legs::new(&rig(["a*", "b*", "c*", "d*"], ["1", "2"])).is_none());
    }

    #[test]
    fn a_foot_goes_where_it_should_and_lies_on_the_slope() {
        let rig = rig(["*UpLeg", "*Leg", "*Foot", "*Toe"], ["Left", "Right"]);
        let legs = Legs::new(&rig).unwrap();
        let tilt = Quat::from_rotation_x(0.3);
        let footing = Footing {
            hips: vec3(0.0, -0.1, 0.0),
            feet: vec![
                (vec3(0.0, 0.2, 0.0), tilt),
                (vec3(0.0, -0.1, 0.0), Quat::IDENTITY),
            ],
        };
        let mut pose = rig.rest();
        legs.apply(&rig, &footing, &mut pose);
        let places = rig.places(&pose);
        let at = |bone: usize| places[bone].w_axis.truncate();
        assert!(at(4).abs_diff_eq(vec3(0.1, 0.3, 0.0), 2e-3), "{}", at(4));
        assert!(at(8).abs_diff_eq(vec3(-0.1, 0.0, 0.0), 2e-3), "{}", at(8));
        assert!(turn_of(places[4]).abs_diff_eq(tilt, 1e-4));
        // The knee goes ahead.
        assert!(at(3).z > 0.1);
        // On level ground nothing changes at all.
        let mut same = rig.rest();
        legs.apply(&rig, &legs.still(), &mut same);
        assert!(same == rig.rest());
    }
}
