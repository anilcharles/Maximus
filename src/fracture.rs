//! Cutting an object into the pieces that it breaks into, and finding what holds them together.
//!
//! The pieces are the cells around points that are spread through the object. Cracks are not straight: every
//! point of a cut moves by a noise that only depends on where it is, so the pieces on both sides still fit.
//! Cutting is done once, before the scene plays. What happens to the pieces is in destruction.rs.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    thread,
};

use glam::{Mat3, Quat, Vec2, Vec3, vec2, vec3};
use rapier3d::{
    parry::shape::ConvexPolyhedron,
    prelude::{SharedShape, Vector},
};
use serde::{Deserialize, Serialize};

use crate::{mesh::Mesh, random::Random};

/// What a breakable object is made of. It decides how strong it is, and how it breaks.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Substance {
    /// With steel bars inside, which hold on for a while after it broke.
    Concrete,
    Brick,
    Stone,
    Wood,
    Glass,
}

/// How a substance behaves, in newtons, joules, kilograms and meters.
pub struct Traits {
    /// How much it resists being stretched, and how much it takes when it is pulled, pushed sideways and
    /// pressed, for each square meter.
    pub stiff: f64,
    pub pull: f64,
    pub shear: f64,
    pub press: f64,
    /// The energy that breaks one square meter.
    pub tough: f32,
    pub density: f32,
    /// How large its pieces usually are.
    pub size: f32,
    /// How far cracks are from a straight line.
    pub rough: f32,
    /// The color inside.
    pub inside: [f32; 3],
}

impl Substance {
    pub const ALL: [Self; 5] = [
        Self::Concrete,
        Self::Brick,
        Self::Stone,
        Self::Wood,
        Self::Glass,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Concrete => "Concrete",
            Self::Brick => "Brick",
            Self::Stone => "Stone",
            Self::Wood => "Wood",
            Self::Glass => "Glass",
        }
    }

    /// How near an explosion has to be to break it, compared to concrete: windows burst far around one.
    pub fn withstands(self) -> f32 {
        match self {
            Self::Stone => 1.2,
            Self::Concrete => 1.0,
            Self::Brick => 0.8,
            Self::Wood => 0.75,
            Self::Glass => 0.4,
        }
    }

    pub fn traits(self) -> Traits {
        let (stiff, pull, shear, press, tough, density, size, rough, inside) = match self {
            Self::Concrete => (
                30e9,
                3.8e6,
                4.5e6,
                35e6,
                9e3,
                2400.0,
                0.9,
                0.05,
                [0.36, 0.35, 0.33],
            ),
            Self::Brick => (
                6e9,
                0.3e6,
                0.5e6,
                11e6,
                1.6e3,
                1800.0,
                0.6,
                0.05,
                [0.36, 0.13, 0.075],
            ),
            Self::Stone => (
                40e9,
                7e6,
                9e6,
                90e6,
                14e3,
                2600.0,
                0.7,
                0.06,
                [0.33, 0.32, 0.3],
            ),
            Self::Wood => (
                10e9,
                20e6,
                6e6,
                30e6,
                6e3,
                550.0,
                0.4,
                0.025,
                [0.45, 0.28, 0.14],
            ),
            Self::Glass => (
                70e9,
                8e6,
                8e6,
                100e6,
                60.0,
                2500.0,
                0.35,
                0.0,
                [0.55, 0.7, 0.65],
            ),
        };
        Traits {
            stiff,
            pull,
            shear,
            press,
            tough,
            density,
            size,
            rough,
            inside,
        }
    }
}

/// How an object breaks, as it is saved.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Breaks {
    pub substance: Substance,
    /// How large its pieces are, in meters. 0 is what is usual for the substance.
    #[serde(skip_serializing_if = "is_zero")]
    pub size: f32,
    /// How strong it is. 1 is like the real substance.
    pub strength: f32,
    /// How strong it holds on to other breakable objects beside it, compared with itself. It tears off there, so
    /// this decides how far a collapse spreads.
    pub joints: f32,
    /// The material that is seen where it broke. Without one, it has the color of the substance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inside: Option<u32>,
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

impl Default for Breaks {
    fn default() -> Self {
        Self {
            substance: Substance::Concrete,
            size: 0.0,
            strength: 1.0,
            joints: 0.3,
            inside: None,
        }
    }
}

impl Breaks {
    pub const SIZES: std::ops::RangeInclusive<f32> = 0.1..=10.0;
    pub const STRENGTHS: std::ops::RangeInclusive<f32> = 0.05..=20.0;
    pub const JOINTS: std::ops::RangeInclusive<f32> = 0.0..=1.0;

    /// How large its pieces are.
    pub fn piece_size(&self) -> f32 {
        match self.size > 0.0 {
            true => self.size,
            false => self.substance.traits().size,
        }
    }

    /// Changes what is different between two versions of another one.
    pub fn take_changes(&mut self, before: &Self, after: &Self) {
        macro_rules! take {
            ($($part:ident),*) => {$(
                if before.$part != after.$part {
                    self.$part = after.$part;
                }
            )*};
        }
        take!(substance, size, strength, joints, inside);
    }

    pub fn check(&self) -> Result<(), String> {
        let fits = (self.size == 0.0 || Self::SIZES.contains(&self.size))
            && Self::STRENGTHS.contains(&self.strength)
            && Self::JOINTS.contains(&self.joints);
        fits.then_some(())
            .ok_or_else(|| "has impossible numbers for how it breaks".into())
    }
}

/// Where two pieces of an object hold together, or two objects.
#[derive(Clone, Copy, Debug)]
pub struct Patch {
    pub area: f32,
    pub middle: Vec3,
    /// From the first one to the second.
    pub normal: Vec3,
    /// How the area is spread around its middle, for how much it resists bending.
    pub spread: Mat3,
}

/// One piece. All places are those in the object at its size, before it is turned and moved.
pub struct Fragment {
    pub middle: Vec3,
    /// In cubic meters.
    pub volume: f32,
    /// A bit smaller than it looks, so that neighbors don't push each other away.
    pub shape: SharedShape,
    /// What is seen of the object itself, by the number of the part of the model, and the inside.
    pub outside: Vec<(usize, Arc<Mesh>)>,
    pub inside: Option<Arc<Mesh>>,
    /// The polygons of its surface that were there before, and the planes around it. Both are for finding what
    /// touches it.
    faces: Vec<Vec<Vec3>>,
    planes: Vec<(Vec3, f32)>,
    pub corners: [Vec3; 2],
}

pub struct Cut {
    pub fragments: Vec<Fragment>,
    /// Which fragments hold together, and where.
    pub bonds: Vec<(usize, usize, Patch)>,
    /// How far its meshes are moved, so that images that repeat every meter stay where they were.
    pub shift: Vec3,
    /// False if the mesh has holes. Then what is inside can look wrong.
    pub is_closed: bool,
}

impl Cut {
    pub fn volume(&self) -> f32 {
        self.fragments.iter().map(|one| one.volume).sum()
    }
}

/// The most places for pieces in one object. Those in empty rooms count too.
const MOST_PIECES: usize = 1500;
/// How far objects can be apart that hold together, in meters.
pub const REACH: f32 = 0.04;
/// Patches smaller than this hold nothing.
const SMALLEST_PATCH: f32 = 0.002;
/// Points closer than this are the same.
const SAME: f32 = 1e-4;
/// How much smaller pieces are for others that hit them.
const SHRUNK: f32 = 0.97;

#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// A part of the object.
    Outside(usize),
    /// Cut along the plane between this cell and another one.
    Cut(usize),
}

#[derive(Clone, Copy)]
struct Corner {
    place: Vec3,
    normal: Vec3,
    uv: Vec2,
}

impl Corner {
    fn between(self, other: Self, part: f32) -> Self {
        Self {
            place: self.place.lerp(other.place, part),
            normal: self
                .normal
                .lerp(other.normal, part)
                .normalize_or(self.normal),
            uv: self.uv.lerp(other.uv, part),
        }
    }
}

#[derive(Clone)]
struct Face {
    corners: Vec<Corner>,
    from: Source,
}

impl Face {
    fn places(&self) -> Vec<Vec3> {
        self.corners.iter().map(|corner| corner.place).collect()
    }
}

/// Twice the area of a flat polygon, in the direction that it faces.
fn facing(points: &[Vec3]) -> Vec3 {
    let Some(&first) = points.first() else {
        return Vec3::ZERO;
    };
    let pairs = points.windows(2);
    pairs
        .map(|pair| (pair[0] - first).cross(pair[1] - first))
        .sum()
}

/// Keeps what is behind a plane and closes the hole.
fn clip(faces: Vec<Face>, normal: Vec3, far: f32, other: usize) -> Vec<Face> {
    let mut kept = Vec::with_capacity(faces.len());
    let mut rim: Vec<[Vec3; 2]> = Vec::new();
    for face in faces {
        let side = |corner: &Corner| {
            let away = normal.dot(corner.place) - far;
            if away.abs() < SAME / 10.0 { 0.0 } else { away }
        };
        let sides: Vec<f32> = face.corners.iter().map(side).collect();
        if sides.iter().all(|side| *side == 0.0) {
            continue;
        }
        if sides.iter().all(|side| *side < 0.0) {
            kept.push(face);
            continue;
        }
        if sides.iter().all(|side| *side >= 0.0) {
            continue;
        }
        let mut corners = Vec::with_capacity(face.corners.len() + 1);
        let mut on = Vec::new();
        for (index, (&corner, &away)) in face.corners.iter().zip(&sides).enumerate() {
            let next = (index + 1) % sides.len();
            if away <= 0.0 {
                corners.push(corner);
            }
            if away == 0.0 {
                on.push(corner.place);
            }
            if away * sides[next] < 0.0 {
                let cut = corner.between(face.corners[next], away / (away - sides[next]));
                corners.push(cut);
                on.push(cut.place);
            }
        }
        // Polygons have no dents, so the plane goes in and out once.
        if let [a, b] = on[..] {
            rim.push([a, b]);
        }
        if corners.len() > 2 {
            kept.push(Face { corners, ..face });
        }
    }
    let from = Source::Cut(other);
    let caps = fill(&rim, normal).into_iter().map(|places| Face {
        corners: (places.into_iter())
            .map(|place| Corner {
                place,
                normal,
                uv: Vec2::ZERO,
            })
            .collect(),
        from,
    });
    kept.extend(caps);
    kept
}

/// The flat polygons without dents that fill an outline, which can have dents, holes and several parts.
fn fill(rim: &[[Vec3; 2]], normal: Vec3) -> Vec<Vec<Vec3>> {
    if rim.len() < 3 {
        return Vec::new();
    }
    let u = normal.any_orthonormal_vector();
    let v = normal.cross(u);
    let high = normal * normal.dot(rim[0][0]);
    let back = |at: Vec2| high + u * at.x + v * at.y;
    let flat = |place: Vec3| vec2(u.dot(place), v.dot(place));
    let lines: Vec<[Vec2; 2]> = rim.iter().map(|line| line.map(flat)).collect();
    // An outline without dents is as long as the shortest line around it.
    let around = hull(lines.iter().flatten().copied().collect());
    let long: f32 = lines.iter().map(|[a, b]| a.distance(*b)).sum();
    let next = around.iter().cycle().skip(1);
    let shortest: f32 = around.iter().zip(next).map(|(a, b)| a.distance(*b)).sum();
    if (long - shortest).abs() < 2e-3 * shortest {
        return vec![around.into_iter().map(back).collect()];
    }
    // Otherwise in stripes, each between two heights where lines start or end.
    let mut heights: Vec<f32> = lines.iter().flatten().map(|at| at.y).collect();
    heights.sort_by(f32::total_cmp);
    heights.dedup_by(|a, b| *a - *b < SAME / 10.0);
    let mut found = Vec::new();
    for stripe in heights.windows(2) {
        let (low, high) = (stripe[0], stripe[1]);
        let middle = (low + high) / 2.0;
        let at = |[a, b]: [Vec2; 2], y: f32| a.x + (b.x - a.x) * ((y - a.y) / (b.y - a.y));
        let crossing = lines.iter().copied();
        let crossing = crossing.filter(|[a, b]| (a.y < middle) != (b.y < middle));
        let mut crossing: Vec<_> = crossing.collect();
        crossing.sort_by(|a, b| at(*a, middle).total_cmp(&at(*b, middle)));
        for pair in crossing.as_chunks::<2>().0 {
            let [left, right] = *pair;
            let mut points = Vec::with_capacity(4);
            for (line, y) in [(left, low), (right, low), (right, high), (left, high)] {
                let point = vec2(at(line, y), y);
                if points
                    .last()
                    .is_none_or(|last: &Vec2| last.distance(point) > SAME / 10.0)
                {
                    points.push(point);
                }
            }
            if points.len() > 2 && points[0].distance(points[points.len() - 1]) < SAME / 10.0 {
                points.pop();
            }
            if points.len() > 2 {
                found.push(points.into_iter().map(back).collect());
            }
        }
    }
    found
}

/// The outline around points, counter-clockwise.
fn hull(mut points: Vec<Vec2>) -> Vec<Vec2> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup_by(|a, b| a.distance(*b) < SAME / 10.0);
    if points.len() < 3 {
        return points;
    }
    let half = |points: &mut dyn Iterator<Item = Vec2>| {
        let mut line: Vec<Vec2> = Vec::new();
        for point in points {
            while let [.., a, b] = line[..]
                && (b - a).perp_dot(point - b) <= 1e-9
            {
                line.pop();
            }
            line.push(point);
        }
        line.pop();
        line
    };
    let mut around = half(&mut points.iter().copied());
    around.extend(half(&mut points.iter().rev().copied()));
    around
}

/// A smooth number from -1 to 1 for every place.
fn noise(place: Vec3, seed: u32) -> f32 {
    let cell = place.floor();
    let part = place - cell;
    let part = part * part * (3.0 - 2.0 * part);
    let cell = cell.as_ivec3();
    let mut sum = 0.0;
    for corner in 0..8 {
        let on = glam::ivec3(corner & 1, corner >> 1 & 1, corner >> 2);
        let at = (cell + on).as_uvec3();
        let mut hash = at.x.wrapping_mul(73_856_093)
            ^ at.y.wrapping_mul(19_349_663)
            ^ at.z.wrapping_mul(83_492_791)
            ^ seed.wrapping_mul(2_654_435_769);
        hash = (hash ^ hash >> 13).wrapping_mul(1_274_126_177);
        hash ^= hash >> 16;
        let near = |on: i32, part: f32| if on == 1 { part } else { 1.0 - part };
        let weight = near(on.x, part.x) * near(on.y, part.y) * near(on.z, part.z);
        sum += weight * ((hash & 0xffff) as f32 / 32767.5 - 1.0);
    }
    sum
}

/// How far a point of a cut is from the plane of the cut, in every direction.
fn jag(place: Vec3, far: f32, step: f32) -> Vec3 {
    let (slow, fast) = (place / (step * 2.2), place / (step * 0.8));
    let along = |seed| noise(slow, seed) + 0.45 * noise(fast, seed + 7);
    vec3(along(1), along(2), along(3)) * far
}

/// A place as a key. What is the same place can still be rounded to two of them, so look at those beside it too.
fn key(place: Vec3) -> [i32; 3] {
    (place / (SAME * 4.0)).round().as_ivec3().to_array()
}

/// The directions that the surface of the object faces at places where cuts reach it.
#[derive(Default)]
struct Rims(HashMap<[i32; 3], Vec<Vec3>>);

impl Rims {
    fn add(&mut self, place: Vec3, normal: Vec3) {
        let known = self.0.entry(key(place)).or_default();
        // A rounded surface faces almost the same way on both sides of an edge.
        if !known.iter().any(|known| known.dot(normal) > 0.95) {
            known.push(normal);
        }
    }

    /// A way that stays on the surface of the object.
    fn along(&self, place: Vec3, mut way: Vec3) -> Vec3 {
        let [x, y, z] = key(place);
        let mut used: Vec<Vec3> = Vec::new();
        for near in 0..27 {
            let near = [x + near % 3 - 1, y + near / 3 % 3 - 1, z + near / 9 - 1];
            for &normal in self.0.get(&near).into_iter().flatten() {
                let normal = used
                    .iter()
                    .fold(normal, |left, used| left - used * left.dot(*used));
                if normal.length() > 0.3 {
                    let normal = normal.normalize();
                    way -= normal * way.dot(normal);
                    used.push(normal);
                }
            }
        }
        way
    }
}

/// An edge with points in between. They are where a grid crosses it, so that every polygon along the same line has
/// the same ones.
fn divided(from: Corner, to: Corner, step: f32) -> Vec<Corner> {
    let way = to.place - from.place;
    let size = way.abs();
    let axis = (0..3).fold(
        0,
        |best, axis| if size[axis] > size[best] { axis } else { best },
    );
    let mut points = vec![from];
    let (a, b) = (from.place[axis], to.place[axis]);
    if size[axis] > SAME {
        let (first, last) = (
            (a.min(b) / step).ceil() as i32,
            (a.max(b) / step).floor() as i32,
        );
        let between = (first..=last).map(|number| (number as f32 * step - a) / (b - a));
        let near = 4.0 * SAME / size[axis];
        let between = between.filter(|part| *part > near && *part < 1.0 - near);
        let mut between: Vec<f32> = between.collect();
        if b < a {
            between.reverse();
        }
        points.extend(between.into_iter().map(|part| from.between(to, part)));
    }
    points
}

/// Adds triangles around the middle of a polygon without dents.
fn fan(mesh: &mut Drawn, points: &[Corner], middle: Corner) {
    let middle = mesh.add(middle);
    let first = middle + 1;
    points.iter().for_each(|point| {
        mesh.add(*point);
    });
    let count = points.len() as u32;
    for index in 0..count {
        mesh.indices
            .extend([middle, first + index, first + (index + 1) % count]);
    }
}

#[derive(Default)]
struct Drawn {
    corners: Vec<Corner>,
    indices: Vec<u32>,
}

impl Drawn {
    fn add(&mut self, corner: Corner) -> u32 {
        self.corners.push(corner);
        self.corners.len() as u32 - 1
    }

    /// Lets the points from `first` on face as their triangles do.
    fn face_outwards(&mut self, first: usize) {
        let mut sums = vec![Vec3::ZERO; self.corners.len() - first];
        for triangle in self.indices.as_chunks::<3>().0 {
            if triangle[0] as usize >= first {
                let way = facing(&triangle.map(|index| self.corners[index as usize].place));
                for index in triangle {
                    sums[*index as usize - first] += way;
                }
            }
        }
        for (corner, sum) in self.corners[first..].iter_mut().zip(sums) {
            corner.normal = sum.normalize_or(corner.normal);
        }
    }

    fn mesh(self, shift: Vec3, like: Option<&Mesh>) -> Arc<Mesh> {
        let corners = self.corners.iter();
        let has_places = like.is_some_and(|like| !like.uvs.is_empty());
        let uvs = has_places.then(|| corners.clone().map(|corner| corner.uv.to_array()).collect());
        let points = corners.map(|corner| (corner.place + shift, corner.normal));
        let mut mesh = Mesh::new(points, self.indices, uvs);
        mesh.tiled = like.is_none_or(|like| like.tiled);
        mesh.two_sided = like.is_some_and(|like| like.two_sided);
        mesh.cutout = like.is_some_and(|like| like.cutout);
        mesh.name = like.map(|like| like.name.clone()).unwrap_or_default();
        Arc::new(mesh)
    }
}

/// A mesh of the object, and its number.
pub type Part = (usize, Arc<Mesh>);

/// The surface of an object at its size.
fn surface(parts: &[Part], scale: Vec3, detail: f32) -> Vec<Face> {
    let turned = scale.x * scale.y * scale.z < 0.0;
    let mut faces = Vec::new();
    for (number, mesh) in parts {
        // Thousands of triangles are more than anyone sees on a stone that breaks.
        let large = scale.abs().max_element();
        let mut simple = mesh
            .lods
            .iter()
            .take_while(|lod| lod.error * large < detail);
        let indices = match mesh.indices.len() / 3 > MANY_TRIANGLES {
            true => simple.find(|lod| lod.indices.len() / 3 <= MANY_TRIANGLES),
            false => None,
        };
        let indices = indices.map_or(&mesh.indices, |lod| &lod.indices);
        for triangle in indices.as_chunks::<3>().0 {
            let mut corners = triangle.map(|index| {
                let index = index as usize;
                let vertex = mesh.vertices[index];
                Corner {
                    place: Vec3::from(vertex.position) * scale,
                    normal: (Vec3::from(vertex.normal) / scale).normalize_or(Vec3::Y),
                    uv: mesh.uvs.get(index).copied().unwrap_or_default().into(),
                }
            });
            if turned {
                corners.swap(1, 2);
            }
            if facing(&corners.map(|corner| corner.place)).length() > 1e-10 {
                faces.push(Face {
                    corners: corners.to_vec(),
                    from: Source::Outside(*number),
                });
            }
        }
    }
    faces
}

const MANY_TRIANGLES: usize = 6000;

/// If every edge has a triangle on both sides.
fn is_closed(faces: &[Face]) -> bool {
    let mut edges: HashMap<_, i32> = HashMap::new();
    for face in faces {
        let keys: Vec<_> = face
            .corners
            .iter()
            .map(|corner| key(corner.place))
            .collect();
        for index in 0..keys.len() {
            let (a, b) = (keys[index], keys[(index + 1) % keys.len()]);
            if a != b {
                *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
            }
        }
    }
    let open = edges.values().filter(|count| **count != 0).count();
    open * 100 <= edges.len()
}

/// The points that pieces are around, and how each direction is stretched.
fn seeds([low, high]: [Vec3; 2], breaks: &Breaks) -> (Vec<Vec3>, Vec3) {
    let size = high - low;
    let mut stretch = Vec3::ONE;
    if breaks.substance == Substance::Wood {
        // It splinters along its grain.
        let axis = (0..3).fold(
            0,
            |best, axis| if size[axis] > size[best] { axis } else { best },
        );
        stretch[axis] = 4.0;
    }
    let mut piece = breaks.piece_size();
    let counts = |piece: f32| (size / (stretch * piece)).round().max(Vec3::ONE);
    while counts(piece).element_product() > MOST_PIECES as f32 {
        piece *= 1.1;
    }
    let counts = counts(piece);
    let random = &mut Random::new(
        size.to_array()
            .iter()
            .fold(5, |seed, side| seed * 31 + u64::from((side * 100.0) as u32)),
    );
    let mut points = Vec::new();
    for x in 0..counts.x as u32 {
        for y in 0..counts.y as u32 {
            for z in 0..counts.z as u32 {
                let at = glam::uvec3(x, y, z).as_vec3() + 0.5;
                let mut moved = vec3(random.unit(), random.unit(), random.unit()) * 0.68 - 0.34;
                for axis in 0..3 {
                    // Something thin gets cracks that are a bit slanted.
                    if counts[axis] == 1.0 {
                        moved[axis] *= 0.35 * (piece / size[axis].max(1e-3)).min(1.0);
                    }
                }
                points.push(low + (at + moved) / counts * size);
            }
        }
    }
    (points, stretch)
}

/// Which point a cell is around, its faces, and the planes that cut it out.
type Cell = (usize, Vec<Face>, Vec<(Vec3, f32)>);

/// The cells around the points. Only for what is there of the object.
fn cells(
    surface: &[Face],
    points: &[Vec3],
    stretch: Vec3,
    range: std::ops::Range<usize>,
) -> Vec<Cell> {
    let even: Vec<Vec3> = points.iter().map(|point| *point / stretch).collect();
    range
        .filter_map(|own| {
            let mut others: Vec<_> = (0..points.len())
                .filter(|other| *other != own)
                .map(|other| (even[own].distance_squared(even[other]), other))
                .collect();
            // Those far away can't reach it.
            let near = others.len().min(44);
            if near < others.len() {
                others.select_nth_unstable_by(near, |a, b| a.0.total_cmp(&b.0));
                others.truncate(near);
            }
            others.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut faces = surface.to_vec();
            let mut planes = Vec::new();
            for (_, other) in others {
                let normal = (even[other] - even[own]) / stretch;
                let far = (even[other] - even[own]).dot(even[other] + even[own]) / 2.0;
                let (normal, far) = (normal.normalize(), far / normal.length());
                let corners = || faces.iter().flat_map(|face| &face.corners);
                if !corners().any(|corner| normal.dot(corner.place) > far + SAME) {
                    continue;
                }
                faces = clip(faces, normal, far, other);
                planes.push((normal, far));
                if faces.is_empty() {
                    return None;
                }
            }
            Some((own, faces, planes))
        })
        .collect()
}

/// Cuts an object. Nothing if there is nothing to cut.
pub fn cut(parts: &[Part], scale: Vec3, breaks: &Breaks) -> Option<Cut> {
    let size = breaks.piece_size();
    let surface = surface(parts, scale, size * 0.01);
    let places = surface.iter().flat_map(|face| &face.corners);
    let start = [Vec3::INFINITY, Vec3::NEG_INFINITY];
    let corners = places.fold(start, |[low, high], corner| {
        [low.min(corner.place), high.max(corner.place)]
    });
    if surface.len() < 4 || !corners.iter().all(|corner| corner.is_finite()) {
        return None;
    }
    let (points, stretch) = seeds(corners, breaks);
    let shift = (scale.abs() - Vec3::ONE) / 2.0;
    let thinnest = (corners[1] - corners[0]).min_element();
    let traits = breaks.substance.traits();
    // Smaller pieces have finer cracks, and thin things have none that are deeper than they are.
    let far = traits.rough.min(size * 0.06).min(thinnest * 0.2);
    let step = (size / 5.0).max(0.02);
    let workers = thread::available_parallelism().map_or(4, |count| count.get());
    let share = points.len().div_ceil(workers * 2).max(8);
    let made: Vec<_> = thread::scope(|scope| {
        let ranges = (0..points.len()).step_by(share);
        let ranges = ranges.map(|first| first..(first + share).min(points.len()));
        let (surface, points) = (&surface, &points);
        let jobs: Vec<_> = ranges
            .map(|range| {
                scope.spawn(move || {
                    let cells = cells(surface, points, stretch, range);
                    let made = cells.into_iter().filter_map(|(own, faces, planes)| {
                        let (fragment, patches) =
                            fragment(own, &faces, &planes, parts, shift, far, step)?;
                        Some((own, fragment, patches))
                    });
                    made.collect::<Vec<_>>()
                })
            })
            .collect();
        let done = jobs.into_iter();
        done.flat_map(|job| job.join().expect("cutting doesn't panic"))
            .collect()
    });
    let places: HashMap<usize, usize> = (made.iter().enumerate())
        .map(|(place, (own, ..))| (*own, place))
        .collect();
    let mut fragments = Vec::new();
    let mut bonds = Vec::new();
    for (own, (_, fragment, patches)) in made.into_iter().enumerate() {
        fragments.push(fragment);
        let others = patches.into_iter();
        let others = others.filter_map(|(other, patch)| Some((*places.get(&other)?, patch)));
        bonds.extend(others.map(|(other, patch)| (own, other, patch)));
    }
    (!fragments.is_empty()).then(|| Cut {
        fragments,
        bonds,
        shift,
        is_closed: is_closed(&surface),
    })
}

/// A piece, and the patches where it holds on to those with a higher number.
fn fragment(
    own: usize,
    faces: &[Face],
    planes: &[(Vec3, f32)],
    parts: &[Part],
    shift: Vec3,
    far: f32,
    step: f32,
) -> Option<(Fragment, Vec<(usize, Patch)>)> {
    let all = || {
        faces
            .iter()
            .flat_map(|face| &face.corners)
            .map(|corner| corner.place)
    };
    let [low, high] = all().fold(
        [Vec3::INFINITY, Vec3::NEG_INFINITY],
        |[low, high], place| [low.min(place), high.max(place)],
    );
    let center = (low + high) / 2.0;
    // Pyramids from the center to each part of the surface.
    let (mut volume, mut middle) = (0.0, Vec3::ZERO);
    for face in faces {
        let first = face.corners[0].place - center;
        for pair in face.corners.windows(2).skip(1) {
            let [a, b] = [pair[0], pair[1]].map(|corner| corner.place - center);
            let part = first.dot(a.cross(b)) / 6.0;
            volume += part;
            middle += (first + a + b) / 4.0 * part;
        }
    }
    let inside =
        |place: Vec3| (place - low).min_element() >= 0.0 && (high - place).min_element() >= 0.0;
    let whole = (high - low).element_product();
    let middle = center + middle / volume;
    // A mesh with holes can have any volume.
    let (volume, middle) = match volume > 0.0 && volume <= whole * 1.01 && inside(middle) {
        true => (volume, middle),
        false => (whole * 0.5, center),
    };
    if volume < 1e-7 {
        return None;
    }
    let mut points: Vec<Vec3> = all().collect();
    points.sort_by(|a, b| {
        a.x.total_cmp(&b.x)
            .then(a.y.total_cmp(&b.y))
            .then(a.z.total_cmp(&b.z))
    });
    points.dedup_by(|a, b| a.distance(*b) < 1e-3);
    let points = points.iter().step_by(1 + points.len() / 120);
    let small: Vec<Vector> = points
        .map(|place| Vector::from_array((middle + (*place - middle) * SHRUNK).to_array()))
        .collect();
    let round = ConvexPolyhedron::from_convex_hull(&small)?;
    let around = round.faces().iter().filter_map(|face| {
        let corner = round.vertices_adj_to_face()[face.first_vertex_or_edge as usize];
        let normal = Vec3::from_array(face.normal.to_array());
        let corner = Vec3::from_array(round.points()[corner as usize].to_array());
        // As large as it really is.
        let corner = middle + (corner - middle) / SHRUNK;
        normal.is_finite().then(|| (normal, normal.dot(corner)))
    });
    let around: Vec<_> = around.collect();
    // Which points of the surface can only move along it.
    let mut rims = Rims::default();
    let on_cut = |place: Vec3| {
        let mut on = planes.iter().enumerate();
        on.any(|(_, (normal, far))| (normal.dot(place) - far).abs() < SAME * 2.0)
    };
    let same_cut = |a: Vec3, b: Vec3| {
        planes.iter().any(|(normal, far)| {
            [a, b]
                .iter()
                .all(|place| (normal.dot(*place) - far).abs() < SAME * 2.0)
        })
    };
    let is_outside = |face: &&Face| matches!(face.from, Source::Outside(_));
    let rounded = |face: &Face, is_all: bool| {
        let corners = face.corners.iter().zip(face.corners.iter().cycle().skip(1));
        let edges = corners.map(|(a, b)| match is_all || same_cut(a.place, b.place) {
            true => divided(*a, *b, step),
            false => vec![*a],
        });
        edges.flatten().collect::<Vec<Corner>>()
    };
    let outside: Vec<(&Face, Vec<Corner>)> = (faces.iter().filter(is_outside))
        .map(|face| (face, rounded(face, false)))
        .collect();
    for (face, corners) in &outside {
        let normal = facing(&face.places()).normalize_or_zero();
        for corner in corners.iter().filter(|corner| on_cut(corner.place)) {
            rims.add(corner.place, normal);
        }
    }
    let moved = |corner: Corner| Corner {
        place: corner.place + rims.along(corner.place, jag(corner.place, far, step)),
        ..corner
    };
    let middle_of = |corners: &[Corner]| {
        let sum = corners
            .iter()
            .fold((Vec3::ZERO, Vec3::ZERO, Vec2::ZERO), |sum, one| {
                (sum.0 + one.place, sum.1 + one.normal, sum.2 + one.uv)
            });
        let count = corners.len() as f32;
        Corner {
            place: sum.0 / count,
            normal: sum.1.normalize_or(corners[0].normal),
            uv: sum.2 / count,
        }
    };
    let mut drawn: Vec<(usize, Drawn)> = Vec::new();
    for (face, corners) in &outside {
        let Source::Outside(number) = face.from else {
            continue;
        };
        let place = match drawn.iter().position(|(known, _)| *known == number) {
            Some(place) => place,
            None => {
                drawn.push((number, Drawn::default()));
                drawn.len() - 1
            }
        };
        let middle = middle_of(&face.corners);
        let on = corners.iter().any(|corner| on_cut(corner.place));
        let corners: Vec<Corner> = corners
            .iter()
            .map(|corner| {
                if on_cut(corner.place) {
                    moved(*corner)
                } else {
                    *corner
                }
            })
            .collect();
        let drawn = &mut drawn[place].1;
        if on && corners.len() > 3 {
            fan(drawn, &corners, middle);
        } else {
            let first = drawn.corners.len() as u32;
            drawn.corners.extend(&corners);
            for index in 1..corners.len() as u32 - 1 {
                drawn
                    .indices
                    .extend([first, first + index, first + index + 1]);
            }
        }
    }
    let mut hidden = Drawn::default();
    let mut patches: Vec<(usize, Vec<Vec<Vec3>>)> = Vec::new();
    for face in faces {
        let Source::Cut(other) = face.from else {
            continue;
        };
        if other > own {
            match patches.iter_mut().find(|(known, _)| *known == other) {
                Some((_, known)) => known.push(face.places()),
                None => patches.push((other, vec![face.places()])),
            }
        }
        let first = hidden.corners.len();
        let corners = rounded(face, true);
        let middle = middle_of(&face.corners);
        let size = facing(&face.places()).length().sqrt();
        let border: Vec<Corner> = corners.iter().map(|corner| moved(*corner)).collect();
        if far > 0.0 && size > step * 2.0 {
            // A ring in between, so that it is as rough as it should be.
            let ring = corners.iter().map(|corner| corner.between(middle, 0.45));
            let ring: Vec<Corner> = ring.map(moved).collect();
            let count = border.len() as u32;
            let start = first as u32;
            border.iter().chain(&ring).for_each(|corner| {
                hidden.add(*corner);
            });
            for index in 0..count {
                let next = (index + 1) % count;
                let (a, b) = (start + index, start + next);
                hidden
                    .indices
                    .extend([a, b, b + count, a, b + count, a + count]);
            }
            fan(&mut hidden, &ring, moved(middle));
        } else {
            fan(&mut hidden, &border, moved(middle));
        }
        hidden.face_outwards(first);
    }
    let patches = patches.into_iter().filter_map(|(other, faces)| {
        let patch = patch(faces.iter().map(Vec::as_slice), Vec3::Y)?;
        Some((other, patch))
    });
    let patches = patches.collect();
    let like = |number| parts.iter().find(|(known, _)| *known == number);
    let fragment = Fragment {
        middle,
        volume,
        shape: SharedShape::new(round),
        outside: drawn
            .into_iter()
            .map(|(number, drawn)| (number, drawn.mesh(shift, like(number).map(|part| &*part.1))))
            .collect(),
        inside: (!hidden.indices.is_empty()).then(|| hidden.mesh(shift, None)),
        faces: outside.iter().map(|(face, _)| face.places()).collect(),
        planes: around,
        corners: [low, high],
    };
    Some((fragment, patches))
}

/// What polygons have in common. `way` is the normal if they face every direction alike.
fn patch<'a>(faces: impl Iterator<Item = &'a [Vec3]>, way: Vec3) -> Option<Patch> {
    let (mut area, mut middle, mut normal) = (0.0, Vec3::ZERO, Vec3::ZERO);
    let mut triangles = Vec::new();
    for face in faces {
        for index in 1..face.len().saturating_sub(1) {
            let triangle = [face[0], face[index], face[index + 1]];
            let turned = facing(&triangle) / 2.0;
            let size = turned.length();
            area += size;
            normal += turned;
            middle += triangle.iter().sum::<Vec3>() / 3.0 * size;
            triangles.push((triangle, size));
        }
    }
    if area < SMALLEST_PATCH {
        return None;
    }
    let middle = middle / area;
    let mut spread = Mat3::ZERO;
    for (triangle, size) in triangles {
        let corners = triangle.map(|corner| corner - middle);
        let square = |way: Vec3| Mat3::from_cols(way * way.x, way * way.y, way * way.z);
        let sum: Vec3 = corners.iter().sum();
        let all = corners
            .iter()
            .fold(square(sum), |all, corner| all + square(*corner));
        spread += all * (size / 12.0);
    }
    Some(Patch {
        area,
        middle,
        normal: match normal.length() > 0.3 * area {
            true => normal.normalize(),
            false => way.normalize_or(Vec3::Y),
        },
        spread,
    })
}

/// The same without the narrow strips at the sides, which are only near because `REACH` is not 0.
fn touching(faces: &[Vec<Vec3>], way: Vec3) -> Option<Patch> {
    let faces = || faces.iter().map(Vec::as_slice);
    let all = patch(faces(), way)?;
    let across = |face: &&[Vec3]| facing(face).normalize_or_zero().dot(all.normal).abs() > 0.3;
    patch(faces().filter(across), way).or(Some(all))
}

/// Where a piece is that belongs to an object.
#[derive(Clone, Copy)]
pub struct At<'a> {
    pub fragment: &'a Fragment,
    pub place: Vec3,
    pub turn: Quat,
}

impl At<'_> {
    pub fn middle(&self) -> Vec3 {
        self.place + self.turn * self.fragment.middle
    }

    /// The box around it in the world.
    pub fn corners(&self) -> [Vec3; 2] {
        let [low, high] = self.fragment.corners;
        let (middle, half) = ((low + high) / 2.0, (high - low) / 2.0);
        let turn = Mat3::from_quat(self.turn);
        let half =
            turn.x_axis.abs() * half.x + turn.y_axis.abs() * half.y + turn.z_axis.abs() * half.z;
        let middle = self.place + self.turn * middle;
        [middle - half, middle + half]
    }

    /// What is inside of the other one, or almost touches it.
    fn inside_of(&self, other: &Self) -> Vec<Vec<Vec3>> {
        let back = other.turn.inverse();
        let place = |point: &Vec3| back * (self.place + self.turn * *point - other.place);
        let faces = self.fragment.faces.iter();
        let faces = faces.filter_map(|face| {
            let mut points: Vec<Vec3> = face.iter().map(place).collect();
            for (normal, far) in &other.fragment.planes {
                let far = far + REACH;
                let side = |point: &Vec3| normal.dot(*point) - far;
                if points.iter().all(|point| side(point) <= 0.0) {
                    continue;
                }
                let mut kept = Vec::with_capacity(points.len() + 1);
                for index in 0..points.len() {
                    let (a, b) = (points[index], points[(index + 1) % points.len()]);
                    let (sa, sb) = (side(&a), side(&b));
                    if sa <= 0.0 {
                        kept.push(a);
                    }
                    if sa * sb < 0.0 {
                        kept.push(a.lerp(b, sa / (sa - sb)));
                    }
                }
                points = kept;
                if points.len() < 3 {
                    return None;
                }
            }
            let back = |point: &Vec3| other.place + other.turn * *point;
            Some(points.iter().map(back).collect())
        });
        faces.collect()
    }

    /// Where it touches a piece of another object.
    pub fn touch(&self, other: &Self) -> Option<Patch> {
        let way = other.middle() - self.middle();
        let own = self.inside_of(other);
        let others = other.inside_of(self);
        let own = touching(&own, way);
        let others = touching(&others, -way).map(|patch| Patch {
            normal: -patch.normal,
            ..patch
        });
        match (own, others) {
            (Some(a), Some(b)) => Some(if a.area > b.area { a } else { b }),
            (a, b) => a.or(b),
        }
    }
}

/// What was cut already. Playing the same scene again has to start at once.
#[derive(Default)]
pub struct Cuts(Mutex<Vec<Known>>);

struct Known {
    parts: Vec<Part>,
    scale: [u32; 3],
    breaks: Breaks,
    made: Option<Arc<Cut>>,
    used: u32,
}

/// How many times the scene is played before something is forgotten that it no longer has.
const KEPT: u32 = 4;

impl Cuts {
    /// Call before a scene plays.
    pub fn start(&self) {
        let mut known = self.0.lock().unwrap_or_else(|broken| broken.into_inner());
        known.retain_mut(|known| {
            known.used += 1;
            known.used <= KEPT
        });
    }

    pub fn clear(&self) {
        self.0
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
            .clear();
    }

    /// The pieces of an object, which all copies of the same size share.
    pub fn get(&self, parts: &[Part], scale: Vec3, breaks: &Breaks) -> Option<Arc<Cut>> {
        // Only what changes the pieces.
        let breaks = Breaks {
            strength: 1.0,
            joints: 1.0,
            inside: None,
            ..*breaks
        };
        let size = scale.to_array().map(f32::to_bits);
        let mut known = self.0.lock().unwrap_or_else(|broken| broken.into_inner());
        let same = |known: &[Part]| {
            let pairs = known.iter().zip(parts);
            known.len() == parts.len() && pairs.into_iter().all(|(a, b)| Arc::ptr_eq(&a.1, &b.1))
        };
        let mut all = known.iter_mut();
        let found = all.find(|one| one.scale == size && one.breaks == breaks && same(&one.parts));
        if let Some(found) = found {
            found.used = 0;
            return found.made.clone();
        }
        let made = cut(parts, scale, &breaks).map(Arc::new);
        known.push(Known {
            parts: parts.to_vec(),
            scale: size,
            breaks,
            made: made.clone(),
            used: 0,
        });
        made
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh;

    fn made(mesh: Mesh, scale: Vec3, size: f32) -> Cut {
        let breaks = Breaks {
            size,
            ..Breaks::default()
        };
        cut(&[(0, Arc::new(mesh))], scale, &breaks).unwrap()
    }

    #[test]
    fn pieces_fill_the_object() {
        let ball = 4.0 / 3.0 * std::f32::consts::PI;
        // A ring has a hole, so cuts through it have two parts.
        let ring = 2.0 * std::f32::consts::PI.powi(2) * 0.25 * 0.25;
        for (name, mesh, scale, volume) in [
            ("wall", mesh::cube(), vec3(4.0, 3.0, 0.25), 3.0),
            ("ball", mesh::sphere(32), Vec3::splat(1.0), ball),
            ("ring", mesh::torus(64, 0.25), Vec3::splat(2.0), ring * 8.0),
        ] {
            let cut = made(mesh, scale, 0.6);
            assert!(cut.is_closed, "{name}");
            assert!(cut.fragments.len() > 12, "{name}: {}", cut.fragments.len());
            let part = cut.volume() / volume;
            assert!((part - 1.0).abs() < 0.02, "{name}: {part}");
        }
    }

    #[test]
    fn all_pieces_hold_together() {
        let cut = made(mesh::cube(), vec3(4.0, 3.0, 0.25), 0.5);
        let mut reached = vec![false; cut.fragments.len()];
        reached[0] = true;
        for _ in 0..cut.fragments.len() {
            for (a, b, patch) in &cut.bonds {
                let any = reached[*a] || reached[*b];
                (reached[*a], reached[*b]) = (any, any);
                assert!(patch.area > 0.0 && patch.normal.is_normalized());
                let way = cut.fragments[*b].middle - cut.fragments[*a].middle;
                assert!(way.dot(patch.normal) > 0.0);
            }
        }
        assert!(reached.iter().all(|reached| *reached));
    }

    #[test]
    fn walls_side_by_side_touch_where_they_meet() {
        let cut = made(mesh::cube(), Vec3::ONE, 5.0);
        let at = |x: f32, y: f32| At {
            fragment: &cut.fragments[0],
            place: vec3(x, y, 0.0),
            turn: Quat::IDENTITY,
        };
        let patch = at(0.0, 0.0).touch(&at(1.0, 0.5)).unwrap();
        assert!((patch.area - 0.5).abs() < 0.12, "{}", patch.area);
        assert!(patch.normal.x > 0.95, "{}", patch.normal);
        assert!(at(0.0, 0.0).touch(&at(1.2, 0.0)).is_none());
        // One is partly inside of the other.
        let patch = at(0.0, 0.0).touch(&at(0.8, 0.0)).unwrap();
        assert!(patch.area > 0.8, "{}", patch.area);
    }

    #[test]
    fn the_same_object_is_cut_once() {
        let cuts = Cuts::default();
        let parts = [(0, Arc::new(mesh::cube()))];
        let get = |strength| {
            let breaks = Breaks {
                strength,
                ..Breaks::default()
            };
            cuts.get(&parts, Vec3::ONE, &breaks).unwrap()
        };
        assert!(Arc::ptr_eq(&get(1.0), &get(2.0)));
    }
}
