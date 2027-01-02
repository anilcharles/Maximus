//! Cloth and hair of characters, which swing, fall and blow in the wind while the rest follows its bones.
//!
//! A part of the mesh becomes a net of points that are held together by distances. Every step is cut into many
//! small ones, as in "Small Steps in Physics Simulation" (Macklin et al., 2019), with the constraints of
//! "XPBD" (Macklin et al., 2016). Each point also has a longest way from where the net is held, after "Long
//! Range Attachments" (Kim et al., 2012), or a cloak would stretch like rubber. Hair is pulled back to how it
//! was modelled, as in "Real-time Hair Simulation with Efficient Hair Style Preservation" (Han and Harada, 2012).
//!
//! The points then move the mesh as if they were bones: see skinning.rs.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap},
    f32::consts::TAU,
    ops::RangeInclusive,
    sync::{Arc, Weak},
};

use glam::{Mat3, Mat4, Quat, Vec2, Vec3};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    mesh::Mesh,
    skeleton::{Rig, SkinVertex},
};

/// Small steps in a second.
const STEPS: f32 = 480.0;
/// After how many of them the air finds out again how everything faces and moves.
const FACING: usize = 4;
/// After how many it finds out again what comes near the body, which is once in a picture at 60 a second.
const TOUCHING: usize = 8;
/// The longest time between two pictures that is followed. What is slower lags behind.
const LONGEST: f32 = 0.1;
/// Time that goes by before a picture at any other moment, so that the cloth hangs as it would by then.
const LEAD: f32 = 1.0;
/// From the first distance on it swings less, and from the second on it only follows the bones, in meters.
const FAR: [f32; 2] = [40.0, 50.0];
const GRAVITY: f32 = 9.81;
/// How strongly moving air takes along a sheet that faces it, for each meter. About a heavy cloak.
const AIR: f32 = 0.3;

pub const HELD: RangeInclusive<f32> = 0.0..=1.0;
pub const PARTS: RangeInclusive<f32> = 0.0..=1.0;
pub const WINDS: RangeInclusive<f32> = 0.0..=4.0;
/// In meters.
pub const GAPS: RangeInclusive<f32> = 0.0..=0.2;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize, JsonSchema)]
pub enum Kind {
    /// One sheet, which is held at its top.
    #[default]
    Cloth,
    /// Many loose strips. Each is held at its own top, and goes back to how it was modelled.
    Hair,
}

impl Kind {
    pub const ALL: [Self; 2] = [Self::Cloth, Self::Hair];

    pub fn name(self) -> &'static str {
        match self {
            Self::Cloth => "Cloth",
            Self::Hair => "Hair",
        }
    }

    /// What a part most likely is, going by its name. None if it doesn't look loose.
    pub fn of_name(name: &str) -> Option<Self> {
        let mut name = name.to_lowercase();
        // These have such a word in them, but aren't one.
        for other in ["chair", "scape", "brown"] {
            name = name.replace(other, " ");
        }
        let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
        // Hair that is too short to swing.
        if has(&["eyebrow", "eyelash", "brow", "lash"]) {
            None
        } else if has(&["hair", "ponytail", "braid", "beard", "fringe"]) {
            Some(Self::Hair)
        } else if has(&["cloak", "cape", "skirt", "scarf", "tabard"]) {
            Some(Self::Cloth)
        } else {
            None
        }
    }

    /// How most things of this kind move.
    pub fn usual(self, part: &str) -> Loose {
        let (held, stiffness, keeps_shape, damping) = match self {
            Self::Cloth => (0.1, 0.3, 0.0, 0.3),
            Self::Hair => (0.15, 0.5, 0.35, 0.5),
        };
        Loose {
            part: part.to_owned(),
            kind: self,
            held,
            stiffness,
            keeps_shape,
            damping,
            wind: 1.0,
            gap: 0.01,
        }
    }
}

/// A part of a character that swings, as the scene file has it.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Loose {
    /// The name of the part, which is that of its material in the file of the model.
    pub part: String,
    pub kind: Kind,
    /// How much of its height follows the bones, from the top: 0 is only its edge.
    pub held: f32,
    /// How much it resists being bent.
    pub stiffness: f32,
    /// How much it is pulled back to how it was modelled.
    pub keeps_shape: f32,
    /// How quickly it comes to rest.
    pub damping: f32,
    /// How much the air takes it along, where 1 is usual.
    pub wind: f32,
    /// How far it stays away from the body, in meters.
    pub gap: f32,
}

impl Default for Loose {
    fn default() -> Self {
        Kind::Cloth.usual("")
    }
}

impl Loose {
    pub fn check(&self) -> Result<(), String> {
        let parts = [self.stiffness, self.keeps_shape, self.damping];
        let fits = parts.iter().all(|value| PARTS.contains(value))
            && HELD.contains(&self.held)
            && WINDS.contains(&self.wind)
            && GAPS.contains(&self.gap);
        fits.then_some(()).ok_or_else(|| {
            format!(
                "has an impossible number for its loose part {:?}",
                self.part
            )
        })
    }

    /// Whether the same net fits for both.
    pub fn has_net_of(&self, other: &Self) -> bool {
        (self.kind, self.held) == (other.kind, other.held)
    }
}

/// The air around characters, and where they are seen from.
#[derive(Clone, Copy, Default, Debug)]
pub struct Breeze {
    /// Along x and z, in meters a second.
    pub wind: Vec2,
    pub eye: Vec3,
}

impl Breeze {
    /// The wind at a place, with the gusts that `swayed` in common.wgsl has for trees.
    fn at(&self, place: Vec3, time: f32) -> Vec3 {
        let speed = self.wind.length();
        if speed <= 0.0 {
            return Vec3::ZERO;
        }
        let along = self.wind / speed;
        let gust = Vec2::new(place.x, place.z).dot(along) * 0.13 - time * speed * 0.13;
        let push = 0.55 + 0.3 * gust.sin() + 0.15 * (gust * 2.7 + place.z * 0.21).sin();
        // Small whirls, which let a hem flutter.
        let at = place * 2.3 - Vec3::new(self.wind.x, 0.0, self.wind.y) * (time * 1.1);
        let whirl = Vec3::new(
            (at.y * 1.7 + at.z + time * 2.3).sin(),
            0.6 * (at.x + at.z * 1.3 + time * 3.1).sin(),
            (at.y * 1.3 + at.x + time * 2.9).sin(),
        );
        (Vec3::new(along.x, 0.0, along.y) * push + whirl * 0.25) * speed
    }
}

/// The most points that one part gets. Finer meshes move with the nearest ones.
fn most_points(kind: Kind) -> usize {
    match kind {
        Kind::Cloth => 1400,
        Kind::Hair => 1600,
    }
}

/// Which points a point's direction is found from: pairs of others around it.
type Fan = Vec<[u32; 2]>;

/// A rounded stick inside of the body, which nothing gets into. It moves with a joint.
#[derive(Clone, Copy, Debug)]
struct Stick {
    joint: usize,
    ends: [Vec3; 2],
    radius: f32,
}

/// Two points that want to be this far apart.
struct Link {
    ends: [u32; 2],
    length: f32,
}

/// What doesn't change while it moves: the points of a part, and what holds them together. Lengths are in
/// the space of the model, where the bones are when nothing plays.
pub struct Net {
    /// The mesh that it is made from.
    mesh: Weak<Mesh>,
    /// The rest of the character, which it bumps into.
    body: Vec<Weak<Mesh>>,
    /// The vertices of the mesh, which follow the points as if those were joints.
    pub skin: Vec<SkinVertex>,
    /// Where the points are in the space of the object when nothing plays.
    rests: Vec<Vec3>,
    /// Where the points are before bones move them, and which those are.
    points: Vec<SkinVertex>,
    /// Those that are held go where the bones take them.
    held: Vec<bool>,
    /// How far down each is, from 0 where it is held to 1.
    down: Vec<f32>,
    links: Vec<Link>,
    bends: Vec<Link>,
    /// The nearest point that is held, and how far the way there is along the surface.
    tethers: Vec<(u32, f32)>,
    fans: Vec<Fan>,
    near: Vec<Vec<u32>>,
    sticks: Vec<Stick>,
    /// How far the middle of each stick is allowed to come, for each point: never further than it was
    /// modelled, or a tight collar would be pushed off. `points` in a row for each stick.
    room: Vec<f32>,
}

/// Everything that is joined, with the number of its group for each.
fn groups(count: usize, pairs: impl Iterator<Item = [usize; 2]>) -> Vec<usize> {
    fn root(parents: &mut [usize], mut at: usize) -> usize {
        while parents[at] != at {
            parents[at] = parents[parents[at]];
            at = parents[at];
        }
        at
    }
    let mut parents: Vec<usize> = (0..count).collect();
    for [a, b] in pairs {
        let (a, b) = (root(&mut parents, a), root(&mut parents, b));
        parents[a.max(b)] = a.min(b);
    }
    (0..count).map(|at| root(&mut parents, at)).collect()
}

/// Puts what is closer than `radius` together. Answers with the cluster of each, and the first of each.
fn clusters(
    places: &[Vec3],
    group: &dyn Fn(usize) -> usize,
    radius: f32,
) -> (Vec<u32>, Vec<usize>) {
    let cell = |place: Vec3| (place / radius.max(1e-9)).floor().as_ivec3();
    let mut firsts: Vec<usize> = Vec::new();
    let mut grid: HashMap<(glam::IVec3, usize), Vec<u32>> = HashMap::new();
    let mut of = Vec::with_capacity(places.len());
    for (index, &place) in places.iter().enumerate() {
        let (middle, group) = (cell(place), group(index));
        let mut best = (radius, None);
        for step in 0..27 {
            let side = glam::IVec3::new(step % 3, step / 3 % 3, step / 9) - 1;
            for &known in grid.get(&(middle + side, group)).into_iter().flatten() {
                let away = places[firsts[known as usize]].distance(place);
                if away <= best.0 {
                    best = (away, Some(known));
                }
            }
        }
        of.push(best.1.unwrap_or_else(|| {
            firsts.push(index);
            let new = firsts.len() as u32 - 1;
            grid.entry((middle, group)).or_default().push(new);
            new
        }));
    }
    (of, firsts)
}

/// The sticks in a body, one for each joint that enough of it follows.
fn sticks(body: &[&Arc<Mesh>], rig: &Rig) -> Vec<Stick> {
    // Where each joint turns.
    let turns: Vec<Vec3> = (rig.joints.iter())
        .map(|joint| joint.inverse.inverse().w_axis.truncate())
        .collect();
    let mut near: Vec<Vec<Vec3>> = vec![Vec::new(); turns.len()];
    for vertex in body.iter().flat_map(|mesh| &mesh.skin) {
        if vertex.weights[0] > 29000 {
            near[vertex.joints[0] as usize].push(vertex.position.into());
        }
    }
    let sticks = near.iter().enumerate().filter_map(|(joint, places)| {
        if places.len() < 8 {
            return None;
        }
        let middle = places.iter().sum::<Vec3>() / places.len() as f32;
        // The longest way through them, by turning a guess towards it again and again.
        let mut spread = Mat3::ZERO;
        for place in places {
            let d = *place - middle;
            spread += Mat3::from_cols(d * d.x, d * d.y, d * d.z);
        }
        let mut axis = Vec3::new(0.3, 0.9, 0.2);
        for _ in 0..32 {
            axis = (spread * axis).normalize_or(Vec3::Y);
        }
        let mut away: Vec<f32> = places
            .iter()
            .map(|place| (*place - middle).reject_from(axis).length())
            .collect();
        away.sort_by(f32::total_cmp);
        let radius = away[away.len() * 4 / 5];
        let along = places.iter().map(|place| (*place - middle).dot(axis));
        let (low, high) = along.fold((f32::MAX, f32::MIN), |(low, high), at| {
            (low.min(at), high.max(at))
        });
        let (low, high) = (low + radius, high - radius);
        let ends = match low < high {
            true => [low, high],
            false => [(low + high) / 2.0; 2],
        };
        // It gets to where the next one begins, so that a bent elbow or knee is round.
        let own = rig.joints[joint].bone;
        let next =
            rig.joints.iter().zip(&turns).filter(|(other, _)| {
                other.bone == own || rig.bones[other.bone].parent == Some(own)
            });
        let next = next
            .map(|(_, turn)| *turn - middle)
            .filter(|turn| turn.reject_from(axis).length() < radius)
            .map(|turn| turn.dot(axis))
            // Not to what is far away, such as the ground between the feet.
            .filter(|at| (ends[0] - radius * 1.5..ends[1] + radius * 1.5).contains(at));
        let [low, high] = next.fold(ends, |[low, high], at| [low.min(at), high.max(at)]);
        let ends = [low, high].map(|at| middle + axis * at);
        (radius > 1e-5).then_some(Stick {
            joint,
            ends,
            radius,
        })
    });
    sticks.collect()
}

fn nearest_on([a, b]: [Vec3; 2], place: Vec3) -> (Vec3, f32) {
    let along = b - a;
    let part = ((place - a).dot(along) / along.length_squared().max(1e-12)).clamp(0.0, 1.0);
    (a + along * part, part)
}

impl Net {
    /// Nothing if the mesh has no bones. `body` is the rest of the character.
    pub fn new(mesh: &Arc<Mesh>, loose: &Loose, body: &[&Arc<Mesh>], rig: &Rig) -> Option<Self> {
        if mesh.skin.is_empty() {
            return None;
        }
        let rest = rig.joints(&rig.rest());
        let places: Vec<Vec3> = mesh.skin.iter().map(|one| one.moved(&rest).0).collect();
        let (low, high) = (places.iter()).fold((Vec3::MAX, Vec3::MIN), |(low, high), place| {
            (low.min(*place), high.max(*place))
        });
        let size = (high - low).length().max(1e-6);
        // Vertices at the same place have different directions or places on an image.
        let (same, firsts) = clusters(&places, &|_| 0, size * 1e-5);
        let own: Vec<Vec3> = firsts.iter().map(|&first| places[first]).collect();
        let triangles: Vec<[usize; 3]> = (mesh.indices.as_chunks::<3>().0.iter())
            .map(|corners| corners.map(|corner| same[corner as usize] as usize))
            .collect();
        let sides = || {
            let sides = triangles.iter();
            sides.flat_map(|&[a, b, c]| [[a, b], [b, c], [c, a]])
        };
        let strips = groups(own.len(), sides());
        let count = strips.iter().collect::<BTreeSet<_>>().len();
        let most = most_points(loose.kind);
        // A strip needs a few points to bend.
        let apart = loose.kind == Kind::Hair && count * 4 <= most;
        let group = |index: usize| if apart { strips[index] } else { 0 };
        let mut lengths: Vec<f32> = sides().map(|[a, b]| own[a].distance(own[b])).collect();
        lengths.sort_by(f32::total_cmp);
        let usual = lengths.get(lengths.len() / 2).copied().unwrap_or(0.0);
        // Both sides of a thick cloak move as one.
        let mut radius = (usual * 0.5).max(size * 1e-4);
        let (mut of, mut middles) = clusters(&own, &group, radius);
        while middles.len() > most {
            radius *= 1.15;
            (of, middles) = clusters(&own, &group, radius);
        }
        let count = middles.len();

        // What is held is measured on every strip of hair, and on the whole of a cloth.
        let mut ends: HashMap<usize, [f32; 2]> = HashMap::new();
        let strip = |index: usize| match loose.kind {
            Kind::Hair => strips[index],
            Kind::Cloth => 0,
        };
        for (index, place) in own.iter().enumerate() {
            let ends = ends.entry(strip(index)).or_insert([f32::MAX, f32::MIN]);
            *ends = [ends[0].min(place.y), ends[1].max(place.y)];
        }
        let mut members: Vec<Vec<usize>> = vec![Vec::new(); count];
        for (vertex, &at) in same.iter().enumerate() {
            members[of[at as usize] as usize].push(vertex);
        }
        let mut down = vec![1.0_f32; count];
        for (index, place) in own.iter().enumerate() {
            let [low, high] = ends[&strip(index)];
            let part = (high - place.y) / (high - low).max(1e-6);
            let down = &mut down[of[index] as usize];
            *down = down.min(part);
        }
        let mut held: Vec<bool> = down
            .iter()
            .map(|down| *down <= loose.held.max(0.002))
            .collect();

        let average = |members: &Vec<usize>| {
            let mut follows = BTreeMap::new();
            let (mut position, mut normal) = (Vec3::ZERO, Vec3::ZERO);
            for &vertex in members {
                let vertex = &mesh.skin[vertex];
                position += Vec3::from(vertex.position);
                normal += Vec3::from(vertex.normal);
                for (joint, weight) in vertex.joints.into_iter().zip(vertex.weights) {
                    *follows.entry(joint).or_insert(0.0) += f32::from(weight);
                }
            }
            SkinVertex::new(
                position / members.len() as f32,
                normal.normalize_or(Vec3::Y),
                follows.into_iter(),
            )
        };
        let points: Vec<SkinVertex> = members.iter().map(average).collect();
        let rests: Vec<Vec3> = points.iter().map(|point| point.moved(&rest).0).collect();

        // The triangles and sides that are left between the points, each once.
        let mut faces = BTreeMap::new();
        let mut near = vec![BTreeSet::new(); count];
        for corners in &triangles {
            let corners = corners.map(|corner| of[corner]);
            for [a, b] in [[0, 1], [1, 2], [2, 0]].map(|side| side.map(|at| corners[at])) {
                if a != b {
                    near[a as usize].insert(b);
                    near[b as usize].insert(a);
                }
            }
            let mut sorted = corners;
            sorted.sort_unstable();
            if sorted[0] != sorted[1] && sorted[1] != sorted[2] {
                faces.entry(sorted).or_insert(corners);
            }
        }
        // Trims and buckles that hang on nothing go with what is closest to them.
        let joined = groups(
            count,
            (near.iter().enumerate())
                .flat_map(|(a, others)| others.iter().map(move |&b| [a, b as usize])),
        );
        let is_held: BTreeSet<usize> = (0..count)
            .filter(|&at| held[at])
            .map(|at| joined[at])
            .collect();
        for at in 0..count {
            if joined[at] != at || is_held.contains(&at) {
                continue;
            }
            let own: Vec<usize> = (0..count).filter(|&other| joined[other] == at).collect();
            for &one in own.iter().step_by(own.len().div_ceil(4)) {
                let others = (0..count).filter(|&other| is_held.contains(&joined[other]));
                let away = |other: &usize| rests[*other].distance_squared(rests[one]);
                match others.min_by(|a, b| away(a).total_cmp(&away(b))) {
                    Some(other) => {
                        near[one].insert(other as u32);
                        near[other].insert(one as u32);
                    }
                    None => held[one] = true,
                }
            }
        }

        // The way along the surface to where it is held, by the shortest sides first.
        let mut tethers: Vec<(u32, f32)> = (0..count as u32).map(|at| (at, f32::MAX)).collect();
        let mut waiting = BinaryHeap::new();
        for at in (0..count).filter(|&at| held[at]) {
            tethers[at].1 = 0.0;
            waiting.push(Reverse((0_u32, at as u32)));
        }
        while let Some(Reverse((way, at))) = waiting.pop() {
            let (from, known) = tethers[at as usize];
            // Numbers above 0 are in the same order as their bits.
            if f32::from_bits(way) > known {
                continue;
            }
            for &other in &near[at as usize] {
                let way = known + rests[at as usize].distance(rests[other as usize]);
                if way < tethers[other as usize].1 {
                    tethers[other as usize] = (from, way);
                    waiting.push(Reverse((way.to_bits(), other)));
                }
            }
        }

        let link = |a: u32, b: u32| Link {
            ends: [a, b],
            length: rests[a as usize].distance(rests[b as usize]),
        };
        let mut links = Vec::new();
        let mut bends = BTreeMap::new();
        for a in 0..count as u32 {
            let around = &near[a as usize];
            links.extend(around.iter().filter(|&&b| b > a).map(|&b| link(a, b)));
            // Two that are on opposite sides of a point are closer when it is bent there.
            let way = |b: u32| (rests[b as usize] - rests[a as usize]).normalize_or_zero();
            for &b in around {
                let across = around
                    .iter()
                    .filter(|&&c| c != b && !near[b as usize].contains(&c));
                let across = across.map(|&c| (way(b).dot(way(c)), c));
                if let Some((turn, c)) = across.min_by(|a, b| a.0.total_cmp(&b.0))
                    && turn < -0.7
                {
                    bends.entry([b.min(c), b.max(c)]).or_insert(link(b, c));
                }
            }
        }
        // From where it is held to its end, so that a step gets all the way down.
        let far = |link: &Link| {
            let ends = link.ends.map(|at| tethers[at as usize].1);
            ends[0].max(ends[1])
        };
        links.retain(|link| !link.ends.iter().all(|&at| held[at as usize]));
        links.sort_by(|a, b| far(a).total_cmp(&far(b)));
        let bends = bends.into_values();
        let bends = bends.filter(|link| !link.ends.iter().all(|&at| held[at as usize]));
        let bends = bends.collect();

        let mut fans: Vec<Fan> = vec![Vec::new(); count];
        for corners in faces.values() {
            for turn in 0..3 {
                let [a, b, c] = [0, 1, 2].map(|at| corners[(at + turn) % 3]);
                fans[a as usize].push([b, c]);
            }
        }
        for (at, fan) in fans.iter_mut().enumerate() {
            let faces = |[a, b]: [u32; 2]| {
                (rests[a as usize] - rests[at]).cross(rests[b as usize] - rests[at])
            };
            let largest = (fan.iter().map(|&pair| faces(pair)))
                .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()));
            for pair in fan.iter_mut() {
                // Both sides of a thick cloak are one now, and say the opposite.
                if faces(*pair).dot(largest.unwrap_or_default()) < 0.0 {
                    pair.swap(0, 1);
                }
            }
        }

        // A vertex that isn't a point of its own is between the closest ones.
        let skin = mesh.skin.iter().zip(&same).enumerate();
        let skin = skin.map(|(vertex, (own, &at))| {
            let at = of[at as usize];
            let mut follows = vec![(at as u16, 1.0)];
            if places[vertex].distance(rests[at as usize]) > size * 1e-4 || radius > usual {
                let around = std::iter::once(&at).chain(&near[at as usize]);
                let close = around.map(|&point| {
                    let away = places[vertex].distance(rests[point as usize]) / (2.5 * radius);
                    (point as u16, (1.0 - away).max(0.0).powi(2))
                });
                let close: Vec<_> = close.collect();
                if close.iter().any(|(_, weight)| *weight > 0.0) {
                    follows = close;
                }
            }
            SkinVertex::new(own.position.into(), own.normal.into(), follows.into_iter())
        });
        let skin = skin.collect();

        let sticks = sticks(body, rig);
        let room = sticks.iter().flat_map(|stick| {
            let ends = stick
                .ends
                .map(|end| rest[stick.joint].transform_point3(end));
            let rests = rests.iter();
            rests.map(move |place| nearest_on(ends, *place).0.distance(*place))
        });
        let room = room.collect();
        Some(Self {
            mesh: Arc::downgrade(mesh),
            body: body.iter().map(|mesh| Arc::downgrade(mesh)).collect(),
            skin,
            held,
            down,
            links,
            bends,
            tethers,
            fans,
            near: near
                .into_iter()
                .map(|others| others.into_iter().collect())
                .collect(),
            sticks,
            room,
            points,
            rests,
        })
    }

    pub fn is_of(&self, mesh: &Arc<Mesh>) -> bool {
        self.mesh.as_ptr() == Arc::as_ptr(mesh)
    }

    pub fn is_around(&self, body: &[&Arc<Mesh>]) -> bool {
        let same = |(known, mesh): (&Weak<Mesh>, &&Arc<Mesh>)| known.as_ptr() == Arc::as_ptr(mesh);
        self.body.len() == body.len() && self.body.iter().zip(body).all(same)
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    /// What the bones do to each point.
    fn follow(&self, joints: &[Mat4]) -> Vec<Mat4> {
        let blend = |point: &SkinVertex| {
            let pairs = point.joints.into_iter().zip(point.weights);
            pairs.fold(Mat4::ZERO, |sum, (joint, weight)| {
                sum + joints[joint as usize] * (f32::from(weight) / 65535.0)
            })
        };
        self.points.iter().map(blend).collect()
    }

    /// The way that the surface lies at a point: out of it and along it.
    fn lies(&self, at: usize, places: &[Vec3]) -> (Vec3, Vec3) {
        let place = places[at];
        let out = self.fans[at]
            .iter()
            .map(|&[a, b]| (places[a as usize] - place).cross(places[b as usize] - place));
        let along = self.near[at].iter().map(|&other| {
            // Further down counts as forward, and the rest as back.
            let way = self.tethers[other as usize].1 - self.tethers[at].1;
            (places[other as usize] - place) * if way >= 0.0 { 1.0 } else { -1.0 }
        });
        (out.sum(), along.sum())
    }

    /// How a point is turned away from where the bones would have it.
    fn turn(&self, at: usize, now: &[Vec3], follows: &[Vec3]) -> Quat {
        let (out, along) = self.lies(at, now);
        let (own_out, own_along) = self.lies(at, follows);
        let axes = |out: Vec3, along: Vec3| {
            let out = out.try_normalize()?;
            let along = along.reject_from(out).try_normalize()?;
            Some(Mat3::from_cols(along, out, along.cross(out)))
        };
        let turn = match (axes(out, along), axes(own_out, own_along)) {
            (Some(now), Some(own)) => Quat::from_mat3(&(now * own.transpose())),
            _ => match (along.try_normalize(), own_along.try_normalize()) {
                (Some(now), Some(own)) => Quat::from_rotation_arc(own, now),
                _ => Quat::IDENTITY,
            },
        };
        turn.normalize()
    }
}

/// How a net hangs now. Places are in the world, relative to `origin`, because numbers far from the middle of
/// the world are too coarse for small steps.
pub struct Hanging {
    origin: Vec3,
    time: f32,
    places: Vec<Vec3>,
    speeds: Vec<Vec3>,
    /// Where the bones have the points, the sticks and the object.
    follows: Vec<Vec3>,
    sticks: Vec<([Vec3; 2], f32)>,
    object: Mat4,
}

/// A point that can touch a stick in this picture, and how close it may come.
struct Touch {
    point: u32,
    stick: u32,
    room: f32,
}

/// A character at a moment: what moves it, and its joints.
pub struct Stance {
    pub time: f32,
    pub object: Mat4,
    pub joints: Vec<Mat4>,
}

impl Hanging {
    /// Exactly as it was modelled.
    fn new(net: &Net, stance: &Stance) -> Self {
        let origin = stance.object.w_axis.truncate().round();
        let follows = Self::followed(net, stance, origin);
        Self {
            origin,
            time: stance.time,
            places: follows.clone(),
            speeds: vec![Vec3::ZERO; net.len()],
            follows,
            sticks: Self::sticks(net, stance, origin),
            object: stance.object,
        }
    }

    fn placed(object: Mat4, origin: Vec3) -> Mat4 {
        let mut placed = object;
        placed.w_axis = (object.w_axis.truncate() - origin).extend(1.0);
        placed
    }

    fn followed(net: &Net, stance: &Stance, origin: Vec3) -> Vec<Vec3> {
        let object = Self::placed(stance.object, origin);
        let points = net.points.iter().zip(net.follow(&stance.joints));
        points
            .map(|(point, moves)| {
                object.transform_point3(moves.transform_point3(point.position.into()))
            })
            .collect()
    }

    fn sticks(net: &Net, stance: &Stance, origin: Vec3) -> Vec<([Vec3; 2], f32)> {
        let object = Self::placed(stance.object, origin);
        let sticks = net.sticks.iter().map(|stick| {
            let moves = object * stance.joints[stick.joint];
            let size = moves.determinant().abs().cbrt();
            let ends = stick.ends.map(|end| moves.transform_point3(end));
            (ends, stick.radius * size)
        });
        sticks.collect()
    }

    /// Lets it swing until `stance`.
    fn step(&mut self, net: &Net, loose: &Loose, stance: &Stance, air: &Breeze) {
        let passed = (stance.time - self.time).clamp(0.0, LONGEST);
        self.time = stance.time;
        let origin = stance.object.w_axis.truncate().round();
        if origin.distance(self.origin) > 16.0 {
            let by = self.origin - origin;
            self.origin = origin;
            let places = self.places.iter_mut().chain(&mut self.follows);
            let ends = self.sticks.iter_mut().flat_map(|(ends, _)| ends);
            places.chain(ends).for_each(|place| *place += by);
        }
        // Whoever is put somewhere else takes it along.
        let way = (stance.object.w_axis - self.object.w_axis).truncate();
        if way.length() > 0.5 + 40.0 * passed {
            let by = Self::placed(stance.object, self.origin)
                * Self::placed(self.object, self.origin).inverse();
            for place in self.places.iter_mut().chain(&mut self.follows) {
                *place = by.transform_point3(*place);
            }
            for (ends, _) in &mut self.sticks {
                *ends = ends.map(|end| by.transform_point3(end));
            }
            for speed in &mut self.speeds {
                *speed = by.transform_vector3(*speed);
            }
        }
        self.object = stance.object;
        let follows = Self::followed(net, stance, self.origin);
        let sticks = Self::sticks(net, stance, self.origin);
        if passed > 0.0 {
            self.swing(
                net,
                loose,
                air,
                [&follows, &self.follows.clone()],
                &sticks,
                passed,
            );
        }
        self.follows = follows;
        self.sticks = sticks;
        let is_broken = self.places.iter().any(|place| !place.is_finite());
        if is_broken {
            self.places.clone_from(&self.follows);
            self.speeds.fill(Vec3::ZERO);
        }
    }

    fn touches(
        &self,
        net: &Net,
        loose: &Loose,
        sticks: &[([Vec3; 2], f32)],
        size: f32,
        soon: f32,
    ) -> Vec<Touch> {
        let mut touches = Vec::new();
        let fastest = self
            .speeds
            .iter()
            .fold(0.0_f32, |most, speed| most.max(speed.length_squared()));
        for (number, ((ends, radius), (before, _))) in sticks.iter().zip(&self.sticks).enumerate() {
            let moved = ends[0].distance(before[0]).max(ends[1].distance(before[1]));
            let ahead = |speed: f32| 0.05 + speed * soon * 1.5;
            let reach = radius + loose.gap + moved;
            let middle = (ends[0] + ends[1]) / 2.0;
            let far = (reach + ahead(fastest.sqrt()) + ends[0].distance(ends[1]) / 2.0).powi(2);
            for (point, place) in self.places.iter().enumerate() {
                if net.held[point] || place.distance_squared(middle) > far {
                    continue;
                }
                let reach = reach + ahead(self.speeds[point].length());
                if nearest_on(*ends, *place).0.distance(*place) < reach {
                    let modelled = net.room[number * net.len() + point] * size;
                    touches.push(Touch {
                        point: point as u32,
                        stick: number as u32,
                        room: (radius + loose.gap).min(modelled),
                    });
                }
            }
        }
        touches
    }

    /// `follows` are where the bones have the points at the end and at the start.
    fn swing(
        &mut self,
        net: &Net,
        loose: &Loose,
        air: &Breeze,
        follows: [&[Vec3]; 2],
        sticks: &[([Vec3; 2], f32)],
        passed: f32,
    ) {
        let size = self.object.determinant().abs().cbrt();
        // How much larger the way between two points is than it was modelled. An object can be stretched in
        // one direction only.
        let scale = glam::Mat3::from_mat4(self.object);
        let axes = [scale.x_axis, scale.y_axis, scale.z_axis].map(Vec3::length);
        let is_even = axes.iter().all(|axis| (axis - size).abs() < size * 1e-3);
        let grown = |[a, b]: [usize; 2]| {
            let way = net.rests[b] - net.rests[a];
            match is_even || way == Vec3::ZERO {
                true => size,
                false => (scale * way).length() / way.length(),
            }
        };
        let lengths = |links: &[Link]| -> Vec<f32> {
            let one = |link: &Link| link.length * grown(link.ends.map(|at| at as usize));
            links.iter().map(one).collect()
        };
        let (links, bends) = (lengths(&net.links), lengths(&net.bends));
        let tethers: Vec<f32> = (net.tethers.iter().enumerate())
            .map(|(at, &(from, way))| way * grown([from as usize, at]) * 1.02)
            .collect();
        let steps = (passed * STEPS).ceil().max(1.0);
        let h = passed / steps;
        let mut touches = Vec::new();
        // Springs are given by how often they would swing in a second, so that no mesh is stiffer for being
        // finer.
        let spring = |often: f32| (TAU * often * h).powi(2);
        let give = 1.0 / spring(0.5 * 60.0_f32.powf(loose.stiffness));
        let back: Vec<f32> = (net.down.iter().zip(&net.held))
            .map(|(down, held)| {
                // What is next to where it is held doesn't bend sharply.
                let edge = (1.0 - (down - loose.held) / 0.12).clamp(0.0, 1.0);
                let own = loose.keeps_shape * (1.0 - 0.6 * down);
                let pull = spring(8.0 * edge * edge + 7.0 * own);
                if *held { 0.0 } else { pull / (1.0 + pull) }
            })
            .collect();
        let slower = (-h * (0.2 + 6.0 * loose.damping * loose.damping)).exp();
        let lowest = sticks
            .iter()
            .flat_map(|(ends, radius)| ends.map(|end| end.y - radius));
        // A robe can have no legs below it.
        let own = follows.iter().flat_map(|places| places.iter());
        let floor = lowest
            .chain(own.map(|place| place.y))
            .fold(f32::MAX, f32::min);
        let winds: Vec<Vec3> = (self.places.iter())
            .map(|place| air.at(*place + self.origin, self.time) * loose.wind)
            .collect();
        let mut pushes = vec![Vec3::ZERO; net.len()];
        let mut since = self.places.clone();
        let mut before = self.places.clone();
        let mut touched = Vec::new();
        for step in 1..=steps as usize {
            let part = step as f32 / steps;
            before.copy_from_slice(&self.places);
            if step % TOUCHING == 1 {
                // What is fast gets to the body before the next look.
                touches = self.touches(net, loose, sticks, size, h * TOUCHING as f32);
            }
            // From how it moved over several steps, because the small corrections of each would push it around.
            if step % FACING == 1 {
                for at in 0..net.len() {
                    let speed = match step {
                        1 => self.speeds[at],
                        _ => (self.places[at] - since[at]) / (h * FACING as f32),
                    };
                    let against = winds[at] - speed;
                    // Strips of hair let air through, so it takes them along from every side.
                    let push = match loose.kind {
                        Kind::Cloth => {
                            let out = net.lies(at, &self.places).0.normalize_or_zero();
                            out * against.dot(out)
                        }
                        _ => against * 0.5,
                    };
                    // Never faster than the air itself.
                    let most = 0.5 / (h * FACING as f32);
                    pushes[at] = push * (AIR * loose.wind * push.length()).min(most);
                }
                since.copy_from_slice(&self.places);
            }
            for at in 0..net.len() {
                let goal = follows[1][at].lerp(follows[0][at], part);
                if net.held[at] {
                    self.places[at] = goal;
                    continue;
                }
                let speed = &mut self.speeds[at];
                speed.y -= GRAVITY * h;
                *speed += pushes[at] * h;
                *speed *= slower;
                self.places[at] += *speed * h;
                self.places[at] = self.places[at].lerp(goal, back[at]);
            }
            for (link, length) in net.links.iter().zip(&links) {
                // Only part of the way at once. If each went all the way, they would shake each other, and
                // cloth that lies close to a body would never come to rest.
                self.hold(net, link, *length, 2.0);
            }
            for (link, length) in net.bends.iter().zip(&bends) {
                self.hold(net, link, *length, give);
            }
            for (at, &(from, _)) in net.tethers.iter().enumerate() {
                if net.held[at] {
                    continue;
                }
                let from = self.places[from as usize];
                let (away, most) = (self.places[at] - from, tethers[at]);
                if away.length_squared() > most * most {
                    self.places[at] = from + away.normalize() * most;
                }
            }
            for touch in &touches {
                let (ends, _) = sticks[touch.stick as usize];
                let (start, _) = self.sticks[touch.stick as usize];
                let now = [0, 1].map(|end| start[end].lerp(ends[end], part));
                let at = touch.point as usize;
                let (nearest, along) = nearest_on(now, self.places[at]);
                let away = self.places[at] - nearest;
                if away.length_squared() >= touch.room * touch.room {
                    continue;
                }
                let out = away.try_normalize().unwrap_or(Vec3::Y);
                self.places[at] = nearest + out * touch.room;
                // How fast the body goes there.
                let goes = (ends[0] - start[0]).lerp(ends[1] - start[1], along) / passed;
                touched.push((at, out, goes));
            }
            for at in 0..net.len() {
                if !net.held[at] {
                    // No lower than the feet.
                    self.places[at].y = self.places[at].y.max(floor);
                }
                self.speeds[at] = (self.places[at] - before[at]) / h;
            }
            // What is pushed out of the body lies on it then, instead of flying off, and the body takes it along.
            for (at, out, goes) in touched.drain(..) {
                let speed = self.speeds[at] - goes;
                let away = speed.dot(out).min(0.0);
                let along = speed.reject_from(out) * (1.0 - 40.0 * h).max(0.0);
                self.speeds[at] = goes + out * away + along;
            }
        }
    }

    /// Brings two points closer to how far apart they want to be. `give` is how easily they stay otherwise.
    fn hold(&mut self, net: &Net, link: &Link, wanted: f32, give: f32) {
        let [a, b] = link.ends.map(|at| at as usize);
        let [free_a, free_b] = [a, b].map(|at| if net.held[at] { 0.0 } else { 1.0 });
        let between = self.places[b] - self.places[a];
        let length = between.length();
        let sum = free_a + free_b + give;
        if length <= 1e-9 || sum <= 0.0 {
            return;
        }
        let by = between * ((length - wanted) / (length * sum));
        self.places[a] += by * free_a;
        self.places[b] -= by * free_b;
    }

    /// What moves the vertices that follow each point, in the space of the object. `part` is how much of its
    /// swinging is seen.
    fn joints(&self, net: &Net, stance: &Stance, part: f32) -> Vec<Mat4> {
        let moves = net.follow(&stance.joints);
        let back = Self::placed(stance.object, self.origin).inverse();
        let places: Vec<Vec3> = (self.places.iter().zip(&self.follows))
            .map(|(place, goal)| goal.lerp(*place, part))
            .collect();
        let object = Self::placed(stance.object, self.origin);
        let joints = moves.iter().enumerate().map(|(at, moves)| {
            if net.held[at] && self.fits(net, at, &places) {
                return *moves;
            }
            let turn = net.turn(at, &places, &self.follows);
            let moved = Mat4::from_quat(turn) * object * *moves;
            let point = Vec3::from(net.points[at].position);
            let by = places[at] - moved.transform_point3(point);
            back * Mat4::from_translation(by) * moved
        });
        joints.collect()
    }

    /// Whether nothing around a point is anywhere else than where the bones have it.
    fn fits(&self, net: &Net, at: usize, places: &[Vec3]) -> bool {
        let mut near = net.near[at].iter().map(|&other| other as usize);
        near.all(|other| places[other] == self.follows[other])
    }
}

/// A loose part of one character in the scene.
pub struct Swinging {
    pub net: Arc<Net>,
    pub loose: Loose,
    hanging: Option<Hanging>,
}

impl Swinging {
    pub fn new(net: Arc<Net>, loose: Loose) -> Self {
        Self {
            net,
            loose,
            hanging: None,
        }
    }

    /// Takes how another one hangs, if it is the same with other settings.
    pub fn take(&mut self, other: &mut Self) {
        if self.net.len() == other.net.len() && self.loose.kind == other.loose.kind {
            self.hanging = other.hanging.take();
        }
    }

    /// Lets it swing until `time` and answers with what moves its vertices then. `stance` says how the
    /// character stands at any time.
    pub fn update(
        &mut self,
        stance: &(dyn Fn(f32) -> Stance + Sync),
        time: f32,
        air: &Breeze,
    ) -> Vec<Mat4> {
        let now = stance(time);
        let distance = now.object.w_axis.truncate().distance(air.eye);
        let near = 1.0 - ((distance - FAR[0]) / (FAR[1] - FAR[0])).clamp(0.0, 1.0);
        if near <= 0.0 {
            // Another camera can be near it, so what is known stays.
            return Hanging::new(&self.net, &now).joints(&self.net, &now, 0.0);
        }
        let follows = |known: &Hanging| (time - known.time).abs() <= 0.5;
        let hanging = match self.hanging.take().filter(follows) {
            Some(mut known) => {
                // On the ruler, time can also go back. Then it swings on from how it was.
                known.time = known.time.min(time - (known.time - time));
                self.hanging.insert(known)
            }
            // Nobody sees how it starts there.
            None if near < 0.5 => self.hanging.insert(Hanging::new(&self.net, &now)),
            None => {
                // Any other moment: what came before it says how it hangs. Before the start, its owner stood
                // still.
                let before = |ago: f32| Stance {
                    time: time - ago,
                    ..stance((time - ago).max(0.0).min(time))
                };
                let hanging = self.hanging.insert(Hanging::new(&self.net, &before(LEAD)));
                let steps = (LEAD * 30.0).ceil() as usize;
                for step in 1..steps {
                    let ago = LEAD * (1.0 - step as f32 / steps as f32);
                    hanging.step(&self.net, &self.loose, &before(ago), air);
                }
                hanging
            }
        };
        // Less time than that says nothing of how fast something goes, so it adds up first.
        if time - hanging.time > 0.001 {
            hanging.step(&self.net, &self.loose, &now, air);
        } else {
            // Also while nothing moves, somebody can turn the whole character.
            hanging.carry(&self.net, &now);
        }
        hanging.joints(&self.net, &now, near)
    }
}

impl Hanging {
    /// Moves it with its object, without letting time pass.
    fn carry(&mut self, net: &Net, stance: &Stance) {
        if self.object != stance.object {
            let by = Self::placed(stance.object, self.origin)
                * Self::placed(self.object, self.origin).inverse();
            for place in &mut self.places {
                *place = by.transform_point3(*place);
            }
            for speed in &mut self.speeds {
                *speed = by.transform_vector3(*speed);
            }
            self.object = stance.object;
        }
        let follows = Self::followed(net, stance, self.origin);
        for (at, goal) in follows.iter().enumerate() {
            if net.held[at] {
                self.places[at] = *goal;
            }
        }
        self.follows = follows;
        self.sticks = Self::sticks(net, stance, self.origin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skeleton::{Bone, Joint, Place};

    const CALM: Breeze = Breeze {
        wind: Vec2::ZERO,
        eye: Vec3::ZERO,
    };

    fn rig() -> Rig {
        let bone = Bone {
            name: "Body".into(),
            parent: None,
            rest: Place::NONE,
        };
        let joint = Joint {
            bone: 0,
            inverse: Mat4::IDENTITY,
        };
        Rig {
            bones: vec![bone],
            joints: vec![joint],
            base: Mat4::IDENTITY,
            bends: true,
            face: Default::default(),
        }
    }

    /// Points in rows from the top down, which all follow the one bone.
    fn sheet(rows: usize, columns: usize, place: impl Fn(f32, f32) -> Vec3) -> Mesh {
        let mut mesh = Mesh::default();
        for row in 0..=rows {
            for column in 0..=columns {
                let at = place(column as f32 / columns as f32, row as f32 / rows as f32);
                mesh.skin
                    .push(SkinVertex::new(at, Vec3::Z, [(0, 1.0)].into_iter()));
                if row < rows && column < columns {
                    let a = (row * (columns + 1) + column) as u32;
                    let below = a + columns as u32 + 1;
                    mesh.indices
                        .extend([a, below, a + 1, a + 1, below, below + 1]);
                }
            }
        }
        mesh
    }

    /// Around the back of something as thick as a body, 1.3 m long. It faces -z.
    fn cloak(rows: usize, columns: usize, away: f32) -> Mesh {
        sheet(rows, columns, |across, down| {
            let angle = (across - 0.5) * 3.0;
            let out = away + 0.1 * down;
            Vec3::new(angle.sin() * out, 1.5 - 1.3 * down, angle.cos() * out)
        })
    }

    fn body() -> Mesh {
        sheet(20, 24, |around, down| {
            let (sin, cos) = (around * TAU).sin_cos();
            Vec3::new(sin * 0.2, 1.7 * (1.0 - down), cos * 0.2)
        })
    }

    fn swinging(mesh: &Arc<Mesh>, loose: &Loose) -> Swinging {
        let net = Net::new(mesh, loose, &[&Arc::new(body())], &rig()).unwrap();
        Swinging::new(Arc::new(net), loose.clone())
    }

    /// Where the vertices are after this many seconds, in the space of the object, as the graphics card
    /// gets them.
    fn after(
        one: &mut Swinging,
        seconds: f32,
        rate: f32,
        moves: impl Fn(f32) -> Mat4 + Sync,
        breeze: &Breeze,
    ) -> Vec<Vec3> {
        let stance = |time| Stance {
            time,
            object: moves(time),
            joints: vec![Mat4::IDENTITY],
        };
        let start = one.hanging.as_ref().map_or(0.0, |known| known.time);
        let mut joints = one.update(&stance, start, breeze);
        for step in 1..=(seconds * rate).round() as usize {
            joints = one.update(&stance, start + step as f32 / rate, breeze);
        }
        let skin = one.net.skin.iter();
        skin.map(|vertex| vertex.moved(&joints).0).collect()
    }

    fn inside(places: &[Vec3]) -> f32 {
        let depth = |place: &Vec3| 0.2 - Vec2::new(place.x, place.z).length();
        places.iter().map(depth).fold(f32::MIN, f32::max)
    }

    fn lowest(places: &[Vec3]) -> Vec3 {
        let low = places.iter().filter(|place| place.y < 0.45);
        let (count, sum) = low.fold((0.0, Vec3::ZERO), |(count, sum), at| {
            (count + 1.0, sum + *at)
        });
        sum / count
    }

    #[test]
    fn a_cloak_hangs_without_stretching_or_getting_into_the_body() {
        let mesh = Arc::new(cloak(26, 24, 0.24));
        let mut one = swinging(&mesh, &Kind::Cloth.usual("Cloak"));
        let start = after(&mut one, 0.0, 60.0, |_| Mat4::IDENTITY, &CALM);
        // It hangs already in the first picture, and what is held stays where it was.
        assert!(inside(&start) < 0.02);
        assert!(start.iter().zip(&mesh.skin).all(|(found, own)| {
            own.position[1] < 1.4 || found.abs_diff_eq(own.position.into(), 1e-5)
        }));
        let hangs = after(&mut one, 4.0, 60.0, |_| Mat4::IDENTITY, &CALM);
        let (low, high) = (hangs.iter()).fold((f32::MAX, f32::MIN), |(low, high), at| {
            (low.min(at.y), high.max(at.y))
        });
        println!("{low} to {high}, {} inside", inside(&hangs));
        assert!(low > 0.12 && low < 0.3 && high == 1.5);
        assert!(inside(&hangs) < 0.004);
        // It is at rest then.
        let speeds = &one.hanging.as_ref().unwrap().speeds;
        let mean = speeds.iter().map(|speed| speed.length()).sum::<f32>() / speeds.len() as f32;
        println!("{mean} m/s at rest");
        assert!(mean < 0.03);
    }

    #[test]
    fn it_trails_behind_whoever_walks_and_blows_in_the_wind() {
        let mesh = Arc::new(cloak(26, 24, 0.24));
        let loose = Kind::Cloth.usual("Cloak");
        let hem = |rate: f32, speed: f32, breeze: &Breeze| {
            let walk = |time: f32| Mat4::from_translation(Vec3::NEG_Z * speed * time);
            let places = after(&mut swinging(&mesh, &loose), 3.0, rate, walk, breeze);
            assert!(inside(&places) < 0.02, "{}", inside(&places));
            lowest(&places).z
        };
        let still = hem(60.0, 0.0, &CALM);
        let walks = hem(60.0, 1.6, &CALM);
        let runs = hem(60.0, 5.0, &CALM);
        println!("hem: {still} still, {walks} walking, {runs} running");
        assert!(walks > still + 0.05 && runs > walks + 0.2 && runs < 1.3);
        // Any number of pictures in a second shows about the same.
        for rate in [24.0, 144.0] {
            let other = hem(rate, 5.0, &CALM);
            println!("{rate} a second: {other}");
            assert!((other - runs).abs() < 0.06, "{other} {runs}");
        }
        let blown = Breeze {
            wind: Vec2::new(0.0, 8.0),
            ..CALM
        };
        // Gusts come and go.
        let mut one = swinging(&mesh, &loose);
        let moments = [1.0, 0.5, 0.5, 0.5, 0.5, 0.5].map(|seconds| {
            let places = after(&mut one, seconds, 60.0, |_| Mat4::IDENTITY, &blown);
            lowest(&places).z
        });
        println!("{moments:?} in the wind");
        assert!(moments.iter().sum::<f32>() / 6.0 > still + 0.06);
        // A storm presses it against the body, but not into it, also with few pictures.
        for (rate, wind) in [(60.0, 20.0), (10.0, 12.0), (10.0, 20.0)] {
            let storm = Breeze {
                wind: Vec2::new(0.0, -wind),
                ..CALM
            };
            let mut one = swinging(&mesh, &loose);
            for _ in 0..4 {
                let places = after(&mut one, 0.5, rate, |_| Mat4::IDENTITY, &storm);
                println!("{} inside in a storm", inside(&places));
                assert!(inside(&places) < 0.02);
            }
        }
    }

    #[test]
    fn it_fits_a_stretched_character_and_one_without_legs() {
        let mesh = Arc::new(cloak(26, 24, 0.24));
        let loose = Kind::Cloth.usual("Cloak");
        let tall = |_| Mat4::from_scale(Vec3::new(1.0, 2.0, 1.0));
        let low = |places: &[Vec3]| places.iter().fold(f32::MAX, |low, at| low.min(at.y));
        let hangs = after(&mut swinging(&mesh, &loose), 2.0, 60.0, tall, &CALM);
        assert!((low(&hangs) - 0.2).abs() < 0.05, "{}", low(&hangs));
        // Only its upper body is a mesh.
        let mut bust = body();
        bust.skin.retain(|vertex| vertex.position[1] > 0.8);
        let net = Net::new(&mesh, &loose, &[&Arc::new(bust)], &rig()).unwrap();
        let mut one = Swinging::new(Arc::new(net), loose);
        let hangs = after(&mut one, 2.0, 60.0, |_| Mat4::IDENTITY, &CALM);
        assert!(low(&hangs) < 0.25, "{}", low(&hangs));
        // Going back on the ruler, two pictures at almost the same time and a camera that is far away leave it
        // as it is.
        let stance = |time| Stance {
            time,
            object: Mat4::IDENTITY,
            joints: vec![Mat4::IDENTITY],
        };
        let far = Breeze {
            eye: Vec3::X * 500.0,
            ..CALM
        };
        let mut before = one.hanging.as_ref().unwrap().places.clone();
        for (time, breeze) in [(1.9, &CALM), (1.9001, &CALM), (1.91, &far), (1.92, &CALM)] {
            one.update(&stance, time, breeze);
            let now = one.hanging.as_ref().unwrap().places.clone();
            let moved = now.iter().zip(&before).map(|(a, b)| a.distance(*b));
            let most = moved.fold(0.0, f32::max);
            assert!(most < 0.02, "{most} at {time}");
            before = now;
        }
    }

    #[test]
    fn it_comes_along_when_its_owner_is_put_somewhere_else() {
        let mesh = Arc::new(cloak(26, 24, 0.24));
        let mut one = swinging(&mesh, &Kind::Cloth.usual("Cloak"));
        let far = Vec3::new(5000.0, 20.0, -3000.0);
        let jump = |time: f32| Mat4::from_translation(if time > 1.0 { far } else { Vec3::ZERO });
        let breeze = Breeze { eye: far, ..CALM };
        let hem = lowest(&after(&mut one, 1.05, 60.0, jump, &breeze));
        let mut still = swinging(&mesh, &Kind::Cloth.usual("Cloak"));
        let near = lowest(&after(&mut still, 3.0, 60.0, |_| Mat4::IDENTITY, &CALM));
        assert!(hem.distance(near) < 0.1, "{hem} {near}");
        // Far from the middle of the world it hangs as still as there.
        let there = |_| Mat4::from_translation(far);
        let mut other = swinging(&mesh, &Kind::Cloth.usual("Cloak"));
        let hem = lowest(&after(&mut other, 3.0, 60.0, there, &breeze));
        println!("{hem} {near}");
        assert!(hem.distance(near) < 0.02, "{hem} {near}");
    }

    #[test]
    fn a_thick_or_fine_cloak_has_few_points() {
        let mut thick = cloak(26, 24, 0.24);
        let count = thick.skin.len() as u32;
        let inner = cloak(26, 24, 0.235);
        thick.skin.extend(&inner.skin);
        let turned = inner.indices.as_chunks::<3>().0.iter();
        let turned: Vec<u32> = turned
            .flat_map(|&[a, b, c]| [a, c, b].map(|corner| corner + count))
            .collect();
        thick.indices.extend(turned);
        let loose = Kind::Cloth.usual("Cloak");
        let thick = Arc::new(thick);
        let mut one = swinging(&thick, &loose);
        assert!(one.net.len() <= count as usize, "{}", one.net.len());
        let hangs = after(&mut one, 2.0, 60.0, |_| Mat4::IDENTITY, &CALM);
        let (outer, inner) = hangs.split_at(count as usize);
        let apart = outer.iter().zip(inner).map(|(a, b)| a.distance(*b));
        let (least, most) = apart.fold((f32::MAX, 0.0_f32), |(low, high), away| {
            (low.min(away), high.max(away))
        });
        println!("{least} to {most} thick");
        assert!(least > 0.003 && most < 0.008);

        let fine = Arc::new(cloak(200, 150, 0.24));
        let mut one = swinging(&fine, &loose);
        assert!(one.net.len() <= most_points(Kind::Cloth) && one.net.len() > 500);
        let begun = std::time::Instant::now();
        let hangs = after(&mut one, 2.0, 60.0, |_| Mat4::IDENTITY, &CALM);
        let each = begun.elapsed().as_secs_f32() * 1000.0 / 120.0;
        println!("{} points, {each} ms for each picture", one.net.len());
        assert!(inside(&hangs) < 0.02, "{}", inside(&hangs));
        // No vertex is torn from those beside it.
        let long = |from: usize, to: usize| hangs[from].distance(hangs[to]);
        let longest = (0..hangs.len() - 1)
            .filter(|at| at % 151 != 150)
            .map(|at| long(at, at + 1));
        assert!(longest.fold(0.0, f32::max) < 0.02);
    }

    #[test]
    fn hair_keeps_its_style_and_every_strip_is_held() {
        // 40 strips around a head, which start at different heights.
        let mut mesh = Mesh::default();
        for strip in 0..40 {
            let angle = strip as f32 / 40.0 * TAU;
            let top = 1.7 - 0.1 * (strip % 3) as f32;
            let own = sheet(6, 1, |across, down| {
                let angle = angle + (across - 0.5) * 0.15;
                let out = 0.21 + 0.03 * down;
                Vec3::new(angle.sin() * out, top - 0.4 * down, angle.cos() * out)
            });
            let first = mesh.skin.len() as u32;
            mesh.skin.extend(&own.skin);
            mesh.indices.extend(own.indices.iter().map(|at| at + first));
        }
        let mesh = Arc::new(mesh);
        let loose = Kind::Hair.usual("Hair");
        let mut one = swinging(&mesh, &loose);
        let hangs = after(&mut one, 3.0, 60.0, |_| Mat4::IDENTITY, &CALM);
        let moved = hangs.iter().zip(&mesh.skin);
        let moved = moved.map(|(at, own)| at.distance(own.position.into()));
        let most = moved.fold(0.0, f32::max);
        println!("{most} moved by its weight, {} inside", inside(&hangs));
        assert!(most < 0.08 && inside(&hangs) < 0.01);
        for strip in hangs.chunks(14) {
            assert!(strip[0].y > 1.49);
        }
        let run = |time: f32| Mat4::from_translation(Vec3::NEG_Z * 5.0 * time);
        let mut other = swinging(&mesh, &loose);
        let runs = after(&mut other, 2.0, 60.0, run, &CALM);
        let back: f32 = runs.iter().zip(&hangs).map(|(a, b)| a.z - b.z).sum();
        let back = back / runs.len() as f32;
        println!("{back} back while running");
        assert!(back > 0.01 && back < 0.3);
    }

    #[test]
    fn far_away_and_without_time_it_follows_the_bones() {
        let mesh = Arc::new(cloak(10, 10, 0.24));
        let mut one = swinging(&mesh, &Kind::Cloth.usual("Cloak"));
        let breeze = Breeze {
            wind: Vec2::X * 20.0,
            eye: Vec3::X * 60.0,
        };
        let places = after(&mut one, 1.0, 30.0, |_| Mat4::IDENTITY, &breeze);
        for (found, own) in places.iter().zip(&mesh.skin) {
            assert!(found.abs_diff_eq(own.position.into(), 1e-5), "{found}");
        }
    }

    #[test]
    fn parts_are_known_by_their_names() {
        assert_eq!(Kind::of_name("Hero_Hair_01"), Some(Kind::Hair));
        assert_eq!(Kind::of_name("LongCloak"), Some(Kind::Cloth));
        assert_eq!(Kind::of_name("Eyelashes"), None);
        assert_eq!(Kind::of_name("Skin"), None);
        assert_eq!(Kind::of_name("Chair"), None);
        assert_eq!(Kind::of_name("Brown longhair"), Some(Kind::Hair));
        assert_eq!(Kind::of_name("landscape"), None);
    }
}
