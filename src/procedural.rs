//! Procedural generation: rules that place things on the surfaces inside a box, such as trees on a
//! hill. Only the rules are saved. What they make is found again whenever something it depends on
//! changes, and is the same every time.
//!
//! Each layer drops points onto a grid with one point somewhere in every cell, leaves out those that
//! its rules don't allow, and then those too close to others. A layer can keep away from the ones above
//! it, like the plants in "Realistic Modeling and Rendering of Plant Ecosystems" (Deussen et al.,
//! 1998). The grid belongs to the world, so points stay where they are when the box grows.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::Arc,
    time::Instant,
};

use glam::{Mat4, Quat, Vec2, Vec3, vec2, vec3};
use serde::{Deserialize, Serialize};

use crate::{
    animation::Property,
    document::{Body, Document, Library, Object, Shape},
    random::Random,
};

/// The most things that one layer places.
pub const MOST_PLACED: usize = 50_000;
/// The most layers that a generator has, and things in a layer.
pub const MOST_LAYERS: usize = 32;
pub const MOST_THINGS: usize = 64;
/// How many results are remembered at least, for generators whose surroundings didn't change.
const REMEMBERED: usize = 64;
/// The most cells along each side of the grid that finds the triangles below a point.
const MOST_CELLS: usize = 512;
/// A surface can be simplified this much, in meters, if it has more triangles than `DETAILED`.
const SIMPLER: [f32; 3] = [0.01, 0.05, 0.2];
const DETAILED: usize = 100_000;

/// The limits of the numbers in a layer. The inspector and the AI tools have the same.
pub const DENSITY: [f32; 2] = [0.01, 2000.0];
pub const DISTANCE: [f32; 2] = [0.0, 100.0];
pub const SIZE: [f32; 2] = [0.01, 100.0];
pub const SLOPE: [f32; 2] = [0.0, 90.0];
pub const HEIGHT: [f32; 2] = [-10_000.0, 10_000.0];
pub const PATCH: [f32; 2] = [0.1, 1000.0];
pub const SINK: [f32; 2] = [-10.0, 10.0];

/// Ground whose direction points up more than this has no side that is downhill.
const LEVEL: f32 = 0.999;
/// How far from downhill things look that are also turned at random, in radians.
const AROUND_DOWNHILL: f32 = 0.5;

/// What a `Shape::Generator` makes.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Generation {
    /// Another number gives another arrangement.
    pub seed: u32,
    /// The name of the only object that things stand on. Nothing is placed where another object covers
    /// it. Without one, they stand on whatever is highest. See `can_hold`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    pub layers: Vec<Layer>,
}

/// Things that are placed by the same rules.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Layer {
    pub name: String,
    pub on: bool,
    /// One of these is chosen at each place.
    pub things: Vec<Thing>,
    /// How many there are on 100 square meters, before the rules leave some out.
    pub density: f32,
    /// The least distance between two of them, in meters.
    pub spacing: f32,
    /// The least distance to anything of the layers above it.
    pub clearance: f32,
    /// The smallest and the largest, compared with the thing itself.
    pub size: [f32; 2],
    /// How steep the ground can be, in degrees.
    pub slope: [f32; 2],
    /// How high the ground can be, in meters.
    pub height: [f32; 2],
    /// How much of the ground has any, from 0 to 1. Less than 1 leaves patches.
    pub coverage: f32,
    /// How large those patches are, in meters.
    pub patch: f32,
    /// Turned at random around the upright axis.
    pub turn: bool,
    /// Its front looks downhill instead, more or less. For things such as cliffs, whose back is open.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub downhill: bool,
    /// How much it leans with the ground, from 0 to 1.
    pub lean: f32,
    /// How deep it stands in the ground, in meters.
    pub sink: f32,
    /// Other objects collide with it while the scene plays.
    pub solid: bool,
}

/// Something that a layer places.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Thing {
    /// How it looks. It is a copy, so the object that it came from can change or go.
    pub object: Object,
    /// How often it is chosen, compared with the others.
    #[serde(default = "one")]
    pub share: f32,
}

fn one() -> f32 {
    1.0
}

impl Default for Layer {
    fn default() -> Self {
        Self {
            name: "Layer".into(),
            on: true,
            things: Vec::new(),
            density: 10.0,
            spacing: 1.0,
            clearance: 0.5,
            size: [0.8, 1.2],
            slope: [0.0, 35.0],
            height: HEIGHT,
            coverage: 1.0,
            patch: 8.0,
            turn: true,
            downhill: false,
            lean: 0.0,
            sink: 0.0,
            solid: true,
        }
    }
}

impl Default for Generation {
    /// A small wood, to start from.
    fn default() -> Self {
        let layer = |name: &str, shape| Layer {
            name: name.into(),
            things: Thing::new(&Object::new(shape)).into_iter().collect(),
            ..Layer::default()
        };
        let mut rocks = layer("Rocks", Shape::Rock);
        rocks.things[0].object.scale = Vec3::splat(0.3);
        Self {
            seed: 1,
            surface: None,
            layers: vec![
                Layer {
                    density: 8.0,
                    spacing: 2.5,
                    size: [0.7, 1.3],
                    ..layer("Trees", Shape::Tree)
                },
                Layer {
                    density: 5.0,
                    clearance: 1.0,
                    size: [0.4, 1.4],
                    slope: [0.0, 60.0],
                    lean: 1.0,
                    ..rocks
                },
                Layer {
                    density: 300.0,
                    spacing: 0.2,
                    clearance: 0.3,
                    size: [0.6, 1.3],
                    coverage: 0.6,
                    patch: 5.0,
                    lean: 0.5,
                    solid: false,
                    ..layer("Grass", Shape::Grass)
                },
            ],
        }
    }
}

impl Thing {
    /// Whether an object can be placed many times. Lamps would light everything many times over, and
    /// decals lie inside what they are on.
    pub fn can_be(object: &Object) -> bool {
        object.shape.has_material() && !matches!(object.shape, Shape::Decal | Shape::Terrain)
    }

    /// Nothing for what can't be placed.
    pub fn new(object: &Object) -> Option<Self> {
        Self::can_be(object).then(|| Self {
            object: Object {
                position: Vec3::ZERO,
                hidden: false,
                folder: None,
                tracks: Vec::new(),
                ..object.clone()
            },
            share: 1.0,
        })
    }
}

impl Generation {
    /// Says what is wrong with it, if it can't be used.
    pub fn check(&self) -> Result<(), String> {
        if self.layers.len() > MOST_LAYERS {
            return Err(format!("has more than {MOST_LAYERS} layers"));
        }
        self.layers.iter().try_for_each(|layer| {
            let wrong = |what: &str| Err(format!("has a layer {:?} with {what}", layer.name));
            let within = |value: f32, [low, high]: [f32; 2]| (low..=high).contains(&value);
            let range = |[a, b]: [f32; 2], limits| within(a, limits) && within(b, limits) && a <= b;
            let numbers = [
                (within(layer.density, DENSITY), "a wrong density"),
                (within(layer.spacing, DISTANCE), "a wrong spacing"),
                (within(layer.clearance, DISTANCE), "a wrong clearance"),
                (range(layer.size, SIZE), "a wrong size"),
                (range(layer.slope, SLOPE), "a wrong slope"),
                (range(layer.height, HEIGHT), "a wrong height"),
                (within(layer.coverage, [0.0, 1.0]), "a wrong coverage"),
                (within(layer.patch, PATCH), "a wrong patch"),
                (within(layer.lean, [0.0, 1.0]), "a wrong lean"),
                (within(layer.sink, SINK), "a wrong sink"),
                (layer.things.len() <= MOST_THINGS, "too many objects"),
            ];
            if let Some((_, what)) = numbers.iter().find(|(is_right, _)| !is_right) {
                return wrong(what);
            }
            for thing in &layer.things {
                if !Thing::can_be(&thing.object) || !within(thing.share, [0.0, 1000.0]) {
                    return wrong("something that can't be placed");
                }
                thing.object.check()?;
            }
            Ok(())
        })
    }

    pub fn objects(&self) -> impl Iterator<Item = &Object> {
        let layers = self.layers.iter();
        layers.flat_map(|layer| layer.things.iter().map(|thing| &thing.object))
    }

    pub fn objects_mut(&mut self) -> impl Iterator<Item = &mut Object> {
        let layers = self.layers.iter_mut();
        layers.flat_map(|layer| layer.things.iter_mut().map(|thing| &mut thing.object))
    }

    /// A name for a new layer.
    pub fn free_name(&self) -> String {
        let taken = |name: &String| self.layers.iter().any(|layer| layer.name == *name);
        let mut names = (self.layers.len() + 1..).map(|number| format!("Layer {number}"));
        names.find(|name| !taken(name)).unwrap_or_default()
    }
}

/// What a generator made.
#[derive(Default, Debug)]
pub struct Made {
    pub objects: Vec<Object>,
    /// How many each layer placed.
    pub counts: Vec<usize>,
    /// Layers that would place more than `MOST_PLACED`, and so are thinner than they should be.
    pub thinned: Vec<usize>,
}

/// What a result was made from.
struct Known {
    generator: Object,
    surfaces: Vec<Object>,
    made: Arc<Made>,
}

/// The latest results. The last one was used last.
#[derive(Default)]
pub struct Cache {
    known: RefCell<Vec<Known>>,
    rests: Cell<bool>,
}

impl Cache {
    /// For when models are read again.
    pub fn clear(&self) {
        self.known.borrow_mut().clear();
    }

    /// While it rests, things stay where they are, even if the ground below them changes.
    pub fn rest(&self, rests: bool) {
        self.rests.set(rests);
    }
}

/// True if nothing that decides what is made is different.
fn makes_the_same(a: &Object, b: &Object) -> bool {
    (a.position, a.rotation, a.scale) == (b.position, b.rotation, b.scale)
        && a.generation == b.generation
}

/// The same for two surfaces. Their colors don't matter.
fn holds_the_same(a: &Object, b: &Object) -> bool {
    let place = |o: &Object| (o.position, o.rotation, o.scale, o.shape, o.piece);
    place(a) == place(b)
        && a.name == b.name
        && a.model == b.model
        && a.mesh == b.mesh
        && a.terrain == b.terrain
}

/// Whether things can stand on an object, or be covered by it. They stand between plants, not on
/// them, and would stay in the air when it moves away.
pub fn can_hold(object: &Object) -> bool {
    let moves = |property| {
        let mut tracks = object.tracks.iter();
        tracks.any(|track| track.property == property)
    };
    object.shape.has_material()
        && !matches!(object.shape, Shape::Tree | Shape::Grass | Shape::Decal)
        && object.body != Body::Moving
        && !object.hidden
        && object.motion().is_none()
        && ![Property::Location, Property::Rotation, Property::Scale]
            .into_iter()
            .any(moves)
}

impl Library {
    /// What a generator of the document places, whether it is hidden or not.
    pub fn made_by(&self, document: &Document, generator: &Object) -> Arc<Made> {
        let Some(generation) = &generator.generation else {
            return Arc::default();
        };
        let mut known = self.made.known.borrow_mut();
        if self.made.rests.get() {
            let same = |known: &&Known| makes_the_same(&known.generator, generator);
            if let Some(known) = known.iter().rev().find(same) {
                return known.made.clone();
            }
        }
        let surfaces = self.surfaces(document, generator);
        let found = known.iter().position(|known| {
            makes_the_same(&known.generator, generator)
                && known.surfaces.len() == surfaces.len()
                && known
                    .surfaces
                    .iter()
                    .zip(&surfaces)
                    .all(|(a, b)| holds_the_same(a, b))
        });
        if let Some(found) = found {
            let result = known.remove(found);
            let made = result.made.clone();
            known.push(result);
            return made;
        }
        let start = Instant::now();
        let made = Arc::new(make(self, generator, generation, &surfaces));
        let count = made.objects.len();
        log::debug!("placed {count} things in {:?}", start.elapsed());
        // Room for all of them, or each would push out the one that is asked for next, and all would
        // be made again in every frame.
        let objects = document.objects.iter();
        let count = objects.filter(|o| o.generation.is_some()).count();
        let extra = (known.len() + 1).saturating_sub(REMEMBERED.max(count * 2));
        known.drain(..extra);
        known.push(Known {
            generator: generator.clone(),
            surfaces: surfaces.into_iter().cloned().collect(),
            made: made.clone(),
        });
        made
    }

    /// What all generators that aren't hidden place.
    pub fn all_made(&self, document: &Document) -> Vec<Arc<Made>> {
        let objects = document.objects.iter();
        let generators = objects.filter(|o| o.shape == Shape::Generator && !o.hidden);
        generators.map(|o| self.made_by(document, o)).collect()
    }

    /// The objects that can be below or above what a generator places.
    fn surfaces<'a>(&self, document: &'a Document, generator: &Object) -> Vec<&'a Object> {
        let [low, high] = around_box(generator.transform(), HALF_BOX);
        let objects = document.objects.iter().filter(|object| {
            can_hold(object) && {
                let [a, b] = around_box(object.transform(), self.corners(object));
                // What is higher than the box can still cover the ground.
                a.with_y(low.y).cmple(high).all() && b.cmpge(low).all()
            }
        });
        objects.collect()
    }
}

/// The box of a generator, before its own transform.
pub const HALF_BOX: [Vec3; 2] = [Vec3::splat(-0.5), Vec3::splat(0.5)];

/// The upright box around another one.
fn around_box(transform: Mat4, [low, high]: [Vec3; 2]) -> [Vec3; 2] {
    let start = [Vec3::INFINITY, Vec3::NEG_INFINITY];
    (0..8).fold(start, |[least, most], corner| {
        let side = |axis: usize| [low, high][corner >> axis & 1][axis];
        let point = transform.transform_point3(vec3(side(0), side(1), side(2)));
        [least.min(point), most.max(point)]
    })
}

/// A place on a surface.
#[derive(Clone, Copy)]
struct Ground {
    height: f32,
    normal: Vec3,
    surface: usize,
}

/// The triangles below each part of an area, seen from above.
struct Terrain {
    triangles: Vec<([Vec3; 3], usize)>,
    cells: Vec<Vec<u32>>,
    low: Vec2,
    cell: Vec2,
    side: usize,
}

impl Terrain {
    fn new(library: &Library, surfaces: &[&Object], [low, high]: [Vec3; 2]) -> Self {
        let mut triangles = Vec::new();
        for (number, object) in surfaces.iter().enumerate() {
            let scale = object.scale.max_element();
            let reach = around_box(
                object.transform().inverse(),
                [low.with_y(-1e6), high.with_y(1e6)],
            );
            let (mut points, mut corners) = library.surface_within(object, 0.0, reach);
            for error in SIMPLER {
                // Things would stand above or below the ground that is seen near the camera.
                if corners.len() > DETAILED && object.shape != Shape::Terrain {
                    (points, corners) = library.surface(object, error / scale);
                }
            }
            let transform = object.transform();
            for point in &mut points {
                *point = transform.transform_point3(*point);
            }
            triangles.extend(corners.iter().filter_map(|corners| {
                let corners = corners.map(|corner| points[corner as usize]);
                let least = corners.into_iter().fold(Vec3::INFINITY, Vec3::min);
                let most = corners.into_iter().fold(Vec3::NEG_INFINITY, Vec3::max);
                // Also far below and above the box, to know what is inside a tower.
                let is_inside =
                    least.with_y(low.y).cmple(high).all() && most.with_y(high.y).cmpge(low).all();
                is_inside.then_some((corners, number))
            }));
        }
        let side = (triangles.len() as f32).sqrt() as usize;
        let side = side.clamp(1, MOST_CELLS);
        let low = vec2(low.x, low.z);
        let cell = (vec2(high.x, high.z) - low).max(Vec2::splat(1e-3)) / side as f32;
        let mut terrain = Self {
            cells: vec![Vec::new(); side * side],
            triangles: Vec::new(),
            low,
            cell,
            side,
        };
        for (number, (corners, _)) in triangles.iter().enumerate() {
            let flat = corners.map(|corner| vec2(corner.x, corner.z));
            let [from_x, from_z] = terrain.cell_at(flat[0].min(flat[1]).min(flat[2]));
            let [to_x, to_z] = terrain.cell_at(flat[0].max(flat[1]).max(flat[2]));
            for z in from_z..=to_z {
                for x in from_x..=to_x {
                    terrain.cells[z * side + x].push(number as u32);
                }
            }
        }
        terrain.triangles = triangles;
        terrain
    }

    /// The nearest one for a place outside.
    fn cell_at(&self, place: Vec2) -> [usize; 2] {
        let cell = (place - self.low) / self.cell;
        // Below 0 becomes 0.
        cell.to_array().map(|at| (at as usize).min(self.side - 1))
    }

    /// The highest surface at a place, of those whose height counts. Nothing if that is inside
    /// something that reaches higher, such as a tower.
    fn highest(&self, place: Vec2, counts: impl Fn(f32) -> bool) -> Option<Ground> {
        let [x, z] = self.cell_at(place);
        let mut best: Option<Ground> = None;
        let mut hits: Vec<(usize, f32)> = Vec::new();
        for &number in &self.cells[z * self.side + x] {
            let ([a, b, c], surface) = self.triangles[number as usize];
            let (ab, ac) = (b - a, c - a);
            let area = ab.x * ac.z - ab.z * ac.x;
            if area.abs() < 1e-12 {
                // It stands upright, so nothing can stand on it.
                continue;
            }
            let (x, z) = (place.x - a.x, place.y - a.z);
            let along_b = (x * ac.z - z * ac.x) / area;
            let along_c = (ab.x * z - ab.z * x) / area;
            // A little more than the triangle, so that nothing falls between two of them.
            if along_b < -1e-5 || along_c < -1e-5 || along_b + along_c > 1.0 + 1e-5 {
                continue;
            }
            let height = a.y + ab.y * along_b + ac.y * along_c;
            hits.push((surface, height));
            if counts(height) && best.is_none_or(|best| height > best.height) {
                let normal = ab.cross(ac).normalize_or(Vec3::Y);
                best = Some(Ground {
                    height,
                    normal: normal * normal.y.signum(),
                    surface,
                });
            }
        }
        let best = best?;
        hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        // Where two triangles meet, both are hit.
        hits.dedup_by(|a, b| a.0 == b.0 && a.1 - b.1 < 1e-3);
        // From inside a solid, the way out goes through its surface an odd number of times, both up and
        // down. From a room or a cave it doesn't, nor from below a roof or leaves.
        let is_inside = hits.chunk_by(|a, b| a.0 == b.0).any(|hits| {
            let below = hits.partition_point(|(_, height)| *height <= best.height + 1e-3);
            below % 2 == 1 && (hits.len() - below) % 2 == 1
        });
        (!is_inside).then_some(best)
    }
}

/// Mixes numbers into one that looks random (the end of SplitMix64, by Sebastiano Vigna).
fn mixed(numbers: [i64; 4]) -> u64 {
    numbers.into_iter().fold(0, |sum: u64, number| {
        let mut next = (sum ^ number as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
        next = (next ^ (next >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        next = (next ^ (next >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        next ^ (next >> 31)
    })
}

/// Soft hills from 0 to 1 that are about 1 wide: random heights with smooth ways between them, after
/// "An Image Synthesizer" (Perlin, 1985).
pub fn noise(place: Vec2, seed: i64) -> f32 {
    let cell = place.floor();
    let part = place - cell;
    let part = part * part * (3.0 - 2.0 * part);
    let corner = |x: i64, z: i64| {
        let mixed = mixed([seed, -1, cell.x as i64 + x, cell.y as i64 + z]);
        (mixed >> 40) as f32 / (1 << 24) as f32
    };
    let across = |z| corner(0, z) + (corner(1, z) - corner(0, z)) * part.x;
    across(0) + (across(1) - across(0)) * part.y
}

/// What the noise is below in this part of all places.
fn noise_below(coverage: f32) -> f32 {
    const SIDE: usize = 64;
    let mut samples: Vec<f32> = (0..SIDE * SIDE)
        .map(|index| vec2((index % SIDE) as f32, (index / SIDE) as f32) * 0.73)
        .map(|place| noise(place, 0))
        .collect();
    samples.sort_by(f32::total_cmp);
    samples[((coverage * samples.len() as f32) as usize).min(samples.len() - 1)]
}

/// Finds places that are near others.
struct Taken {
    cells: HashMap<[i64; 2], Vec<Vec3>>,
    cell: f32,
}

impl Taken {
    /// `far` is the most that `is_near` will ask for.
    fn new(far: f32) -> Self {
        Self {
            cells: HashMap::new(),
            cell: far.max(0.01),
        }
    }

    fn cell_at(&self, place: Vec3) -> [i64; 2] {
        [place.x, place.z].map(|at| (at / self.cell).floor() as i64)
    }

    fn add(&mut self, place: Vec3) {
        let cell = self.cell_at(place);
        self.cells.entry(cell).or_default().push(place);
    }

    fn is_near(&self, place: Vec3) -> bool {
        let [x, z] = self.cell_at(place);
        let near = |known: &Vec3| known.distance_squared(place) < self.cell * self.cell;
        (-1..=1).any(|dx| {
            (-1..=1).any(|dz| {
                let cell = self.cells.get(&[x + dx, z + dz]);
                cell.is_some_and(|cell| cell.iter().any(near))
            })
        })
    }
}

/// Somewhere that a thing can go.
struct Candidate {
    /// Who comes first keeps its place.
    order: u64,
    place: Vec3,
    normal: Vec3,
    random: Random,
}

fn make(
    library: &Library,
    generator: &Object,
    generation: &Generation,
    surfaces: &[&Object],
) -> Made {
    let mut made = Made {
        counts: vec![0; generation.layers.len()],
        ..Made::default()
    };
    let only = match &generation.surface {
        None => None,
        Some(name) => match surfaces.iter().position(|object| object.name == *name) {
            Some(index) => Some(index),
            None => return made,
        },
    };
    let transform = generator.transform();
    let inverse = transform.inverse();
    let area = around_box(transform, HALF_BOX);
    let terrain = Terrain::new(library, surfaces, area);
    // Where the layers so far placed something.
    let mut placed: Vec<Vec3> = Vec::new();
    for (number, layer) in generation.layers.iter().enumerate() {
        let shares: f32 = layer.things.iter().map(|thing| thing.share).sum();
        if !layer.on || shares <= 0.0 || layer.coverage <= 0.0 {
            continue;
        }
        let seed = i64::from(generation.seed) << 8 | number as i64;
        let [low, high] = area.map(|corner| vec2(corner.x, corner.z));
        let ground = f64::from(high.x - low.x) * f64::from(high.y - low.y);
        // As many as there can be, whatever the rules leave out.
        let wanted = ground * f64::from(layer.density) / 100.0;
        let density = match wanted > MOST_PLACED as f64 {
            true => {
                made.thinned.push(number);
                MOST_PLACED as f64 / ground
            }
            false => f64::from(layer.density) / 100.0,
        };
        let cell = density.sqrt().recip();
        let cells = |low: f32, high: f32| {
            let at = |edge: f32| (f64::from(edge) / cell).floor() as i64;
            at(low)..=at(high)
        };
        let limit = (layer.coverage < 1.0).then(|| noise_below(layer.coverage));
        let steep = layer.slope.map(|degrees| degrees.to_radians().cos());
        let mut candidates = Vec::new();
        for z in cells(low.y, high.y) {
            for x in cells(low.x, high.x) {
                let order = mixed([seed, 0, x, z]);
                let mut random = Random::new(order);
                let mut along = |at: i64| ((at as f64 + f64::from(random.unit())) * cell) as f32;
                let flat = vec2(along(x), along(z));
                if limit.is_some_and(|limit| noise(flat / layer.patch, seed) >= limit) {
                    continue;
                }
                let is_inside = |height: f32| {
                    let place = inverse.transform_point3(vec3(flat.x, height, flat.y));
                    place.abs().max_element() <= 0.5
                };
                let Some(ground) = terrain.highest(flat, is_inside) else {
                    continue;
                };
                let [least, most] = steep;
                let is_right = only.is_none_or(|only| only == ground.surface)
                    && (most - 1e-4..=least + 1e-4).contains(&ground.normal.y)
                    && (layer.height[0]..=layer.height[1]).contains(&ground.height);
                if is_right {
                    candidates.push(Candidate {
                        order,
                        place: vec3(flat.x, ground.height, flat.y),
                        normal: ground.normal,
                        random,
                    });
                }
            }
        }
        candidates.sort_by_key(|candidate| candidate.order);
        let mut others = Taken::new(layer.clearance);
        if layer.clearance > 0.0 {
            placed.iter().for_each(|&place| others.add(place));
        }
        let mut own = Taken::new(layer.spacing);
        for Candidate {
            place,
            normal,
            mut random,
            ..
        } in candidates
        {
            if layer.clearance > 0.0 && others.is_near(place)
                || layer.spacing > 0.0 && own.is_near(place)
            {
                continue;
            }
            own.add(place);
            made.counts[number] += 1;
            let mut chosen = random.unit() * shares;
            let thing = layer.things.iter().find(|thing| {
                chosen -= thing.share;
                chosen < 0.0
            });
            // Rounding can leave a little over.
            let Some(thing) = thing.or(layer.things.last()) else {
                continue;
            };
            let size = random.between(layer.size[0], layer.size[1]);
            let turn = match layer.turn {
                true => random.between(0.0, std::f32::consts::TAU),
                false => 0.0,
            };
            let turn = match layer.downhill && normal.y < LEVEL {
                true => normal.x.atan2(normal.z) + turn.sin() * AROUND_DOWNHILL,
                false => turn,
            };
            let up = Vec3::Y.lerp(normal, layer.lean).normalize_or(Vec3::Y);
            let mut object = thing.object.clone();
            object.set_turn(
                Quat::from_rotation_arc(Vec3::Y, up)
                    * Quat::from_rotation_y(turn)
                    * thing.object.turn(),
            );
            object.scale *= size;
            object.position = place - up * layer.sink;
            // Shapes like a cube have their middle where they are, and have to stand on the ground.
            if stands_on_its_middle(object.shape) || object.mesh.is_some() {
                let [low, _] = around_box(
                    Mat4::from_scale_rotation_translation(
                        object.scale,
                        thing.object.turn(),
                        Vec3::ZERO,
                    ),
                    library.corners(&object),
                );
                object.position += up * -low.y;
            }
            object.body = match layer.solid {
                true => Body::Fixed,
                false => Body::None,
            };
            object.hidden = false;
            object.tracks.clear();
            made.objects.push(object);
        }
        placed.extend(own.cells.into_values().flatten());
    }
    made
}

/// False for what is made to stand on the ground, and for models, which know best how deep they do.
fn stands_on_its_middle(shape: Shape) -> bool {
    matches!(shape, Shape::Cube | Shape::Sphere | Shape::Torus)
}

impl Document {
    /// Lets generators follow a surface that got another name since `before`.
    pub fn follow_renamed_surfaces(&mut self, before: &Self) {
        if self.objects.len() != before.objects.len() {
            return;
        }
        for index in 0..self.objects.len() {
            let surface = |document: &Self| {
                let generation = document.objects[index].generation.as_ref()?;
                generation.surface.clone()
            };
            let (Some(old), Some(new)) = (surface(before), surface(self)) else {
                continue;
            };
            if self.objects.iter().any(|object| object.name == new) {
                continue;
            }
            let known = before.objects.iter().position(|object| object.name == old);
            let name = known.map(|known| self.objects[known].name.clone());
            if let (Some(name), Some(generation)) = (name, &mut self.objects[index].generation) {
                generation.surface = Some(name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        animation::Moves,
        editor::{Command, Editor},
        physics::Physics,
        tools::tests::{call, editor},
    };
    use serde_json::json;

    /// A level ground with a generator that has one layer.
    fn scene(layer: Layer) -> Document {
        let mut document = Document::default();
        document.objects.truncate(1);
        let mut generator = Object::new(Shape::Generator);
        generator.generation = Some(Generation {
            seed: 3,
            surface: None,
            layers: vec![Layer {
                things: vec![Thing::new(&Object::new(Shape::Rock)).unwrap()],
                ..layer
            }],
        });
        document.objects.push(generator);
        document
    }

    fn made(document: &Document) -> Arc<Made> {
        Library::new().made_by(document, &document.objects[1])
    }

    fn places(document: &Document) -> Vec<Vec3> {
        let made = made(document);
        let mut places: Vec<_> = made.objects.iter().map(|object| object.position).collect();
        places.sort_by(|a, b| a.x.total_cmp(&b.x));
        places
    }

    #[test]
    fn what_looks_the_same_shares_its_material() {
        let document = scene(Layer {
            density: 60.0,
            ..Layer::default()
        });
        let scene = Library::new().scene(&document, Moves::Game);
        assert!(scene.objects.len() > 100, "{}", scene.objects.len());
        assert!(scene.materials.len() < 5, "{}", scene.materials.len());
    }

    #[test]
    fn it_is_the_same_every_time_and_keeps_its_distance() {
        let document = scene(Layer {
            density: 60.0,
            ..Layer::default()
        });
        let first = places(&document);
        assert_eq!(first, places(&document));
        assert!((100..400).contains(&first.len()), "{}", first.len());
        for (index, a) in first.iter().enumerate() {
            assert!(a.x.abs() <= 10.0 && a.z.abs() <= 10.0 && a.y.abs() < 1e-4);
            assert!(first[..index].iter().all(|b| a.distance(*b) >= 1.0));
        }
        let mut other = document.clone();
        other.objects[1].generation.as_mut().unwrap().seed = 4;
        assert_ne!(first, places(&other));
        // The density counts for the ground, not for the box.
        let mut loose = scene(Layer {
            density: 60.0,
            spacing: 0.0,
            ..Layer::default()
        });
        assert!((places(&loose).len() as f32 - 240.0).abs() < 25.0);
        loose.objects[1].position.y = 100.0;
        assert!(places(&loose).is_empty());
    }

    #[test]
    fn many_generators_are_all_remembered() {
        let mut document = scene(Layer::default());
        let generator = document.objects[1].clone();
        for number in 0..REMEMBERED {
            let mut other = generator.clone();
            other.generation.as_mut().unwrap().seed = number as u32 + 10;
            document.objects.push(other);
        }
        let library = Library::new();
        let first = library.all_made(&document);
        let again = library.all_made(&document);
        assert_eq!(first.len(), REMEMBERED + 1);
        assert!(first.iter().zip(&again).all(|(a, b)| Arc::ptr_eq(a, b)));
    }

    #[test]
    fn a_larger_box_leaves_things_where_they_were() {
        let mut document = scene(Layer {
            spacing: 0.0,
            ..Layer::default()
        });
        let before = places(&document);
        document.objects[1].scale.x = 30.0;
        document.objects[1].position.x = 5.0;
        let after = places(&document);
        assert!(after.len() > before.len());
        assert!(before.iter().all(|place| after.contains(place)));
    }

    #[test]
    fn steep_ground_and_what_covers_it_stay_free() {
        let layer = Layer {
            density: 100.0,
            spacing: 0.0,
            ..Layer::default()
        };
        let mut document = scene(layer.clone());
        let level = places(&document).len();
        document.objects[0].rotation.z = 40.0;
        assert!(places(&document).is_empty());
        document.objects[1].generation.as_mut().unwrap().layers[0].slope = [30.0, 50.0];
        assert!(!places(&document).is_empty());

        // On top of a house, unless only the ground counts.
        let mut document = scene(layer);
        let mut house = Object::new(Shape::Cube);
        (house.position.y, house.scale) = (1.0, vec3(8.0, 2.0, 8.0));
        document.objects.push(house);
        let on_roof = places(&document);
        assert_eq!(on_roof.len(), level);
        assert!(on_roof.iter().any(|place| (place.y - 2.0).abs() < 1e-4));
        let generation = document.objects[1].generation.as_mut().unwrap();
        generation.surface = Some("Ground".into());
        let on_ground = places(&document);
        assert!(on_ground.len() < level && !on_ground.is_empty());
        for place in on_ground {
            assert!(place.y.abs() < 1e-4 && place.x.abs().max(place.z.abs()) >= 4.0);
        }
        // The same for a tower that is higher than the box.
        document.objects[2].scale.y = 30.0;
        document.objects[2].position.y = 15.0;
        let around_tower = places(&document);
        assert!(!around_tower.is_empty());
        let is_outside = |place: &Vec3| place.x.abs().max(place.z.abs()) >= 4.0;
        assert!(around_tower.iter().all(is_outside));
        // It can go deep into the ground, and a sail high above covers nothing.
        document.objects[2].position.y = 0.0;
        let mut sail = Object::new(Shape::Plane);
        (sail.position.y, sail.scale) = (50.0, vec3(90.0, 1.0, 90.0));
        document.objects.push(sail);
        assert_eq!(places(&document), around_tower);
        // What moves away can't hold anything.
        document.objects[0].turning = 10.0;
        assert!(places(&document).is_empty());
        document.objects[0].turning = 0.0;
        let generation = document.objects[1].generation.as_mut().unwrap();
        generation.surface = Some("Sea".into());
        assert!(places(&document).is_empty());
    }

    #[test]
    fn cliffs_look_downhill() {
        let mut document = scene(Layer {
            slope: [0.0, 90.0],
            downhill: true,
            ..Layer::default()
        });
        document.objects[0].rotation.z = 40.0;
        let made = made(&document);
        assert!(made.objects.len() > 3);
        // The ground falls towards -x.
        let fronts = made.objects.iter().map(|object| object.turn() * Vec3::Z);
        assert!(
            fronts.clone().all(|front| front.x < -0.8),
            "{:?}",
            fronts.collect::<Vec<_>>()
        );
    }

    #[test]
    fn layers_keep_away_from_those_above() {
        let mut document = scene(Layer {
            density: 5.0,
            ..Layer::default()
        });
        let generation = document.objects[1].generation.as_mut().unwrap();
        let mut second = generation.layers[0].clone();
        second.things = vec![Thing::new(&Object::new(Shape::Cube)).unwrap()];
        (second.density, second.spacing, second.clearance) = (200.0, 0.0, 1.5);
        (second.size, second.coverage) = ([1.0; 2], 0.5);
        generation.layers.push(second);
        let made = made(&document);
        let [rocks, cubes] = made.counts[..] else {
            panic!("{:?}", made.counts);
        };
        assert_eq!(rocks + cubes, made.objects.len());
        // Half of it has patches, and rocks take some of that.
        assert!((150..450).contains(&cubes), "{cubes}");
        let (rocks, cubes) = made.objects.split_at(rocks);
        for cube in cubes {
            // It stands on the ground instead of being halfway in it.
            assert!((cube.position.y - 0.5).abs() < 1e-4);
            let foot = cube.position.with_y(0.0);
            assert!(rocks.iter().all(|rock| rock.position.distance(foot) >= 1.5));
        }
    }

    #[test]
    fn a_layer_with_too_many_gets_thinner() {
        let mut document = scene(Layer {
            density: 2000.0,
            spacing: 0.0,
            ..Layer::default()
        });
        document.objects[0].scale = vec3(400.0, 1.0, 400.0);
        document.objects[1].scale = vec3(400.0, 10.0, 400.0);
        let made = made(&document);
        assert_eq!(made.thinned, [0]);
        assert!(made.objects.len().abs_diff(MOST_PLACED) < MOST_PLACED / 50);
    }

    #[test]
    fn it_is_drawn_and_only_its_rules_are_saved() {
        let document = scene(Layer::default());
        let library = Library::new();
        let count = library.made_by(&document, &document.objects[1]);
        let count = count.objects.len();
        let drawn = |document: &Document| library.scene(document, Moves::Game).objects.len();
        assert_eq!(drawn(&document), 1 + count);
        let mut hidden = document.clone();
        hidden.objects[1].hidden = true;
        assert_eq!(drawn(&hidden), 1);
        let folder = std::env::temp_dir().join(format!("maximus-made-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("wood.json");
        // A model that is only placed is also found next to the scene.
        let mut with_model = document.clone();
        let generation = with_model.objects[1].generation.as_mut().unwrap();
        generation.layers[0].things[0].object = Object {
            model: Some(folder.join("fir.glb")),
            ..Object::new(Shape::Model)
        };
        with_model.register_files();
        with_model.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#""model": "fir.glb""#) && text.len() < 10_000);
        let opened = Document::open(&path).unwrap();
        assert_eq!(opened.objects, with_model.objects);
        assert_eq!(Library::new().load_all(&opened).len(), 1);
        let wrong = text.replace(r#""density": 10.0"#, r#""density": -1"#);
        assert_ne!(wrong, text);
        std::fs::write(&path, wrong).unwrap();
        assert!(Document::open(&path).unwrap_err().contains("density"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn others_collide_with_what_is_solid() {
        let mut document = scene(Layer {
            density: 400.0,
            spacing: 0.0,
            size: [1.0; 2],
            ..Layer::default()
        });
        let mut ball = Object::new(Shape::Sphere);
        (ball.position.y, ball.scale, ball.body) = (4.0, Vec3::splat(0.2), Body::Moving);
        document.objects.push(ball);
        let library = Library::new();
        let height = |document: &Document| {
            let mut physics = Physics::new(document, &library).unwrap();
            physics.advance(1.5);
            physics.position_at(2, 1.5).unwrap().y
        };
        assert!(height(&document) > 0.5);
        document.objects[1].generation.as_mut().unwrap().layers[0].solid = false;
        assert!((height(&document) - 0.2).abs() < 0.05);
    }

    #[test]
    fn the_editor_adds_it_and_turns_it_into_objects() {
        let mut editor = Editor::new(None, None);
        let run = |editor: &mut Editor, command| {
            editor.run_now(command);
            editor.finish_frame(false);
        };
        run(&mut editor, Command::Add(Shape::Generator, None));
        let index = editor.document.objects.len() - 1;
        assert_eq!(editor.selected, [index]);
        // Its trees can be clicked.
        let first = editor.library.all_made(&editor.document)[0].objects[0].clone();
        let toward = first.position + Vec3::Y * 1.5 - editor.camera.position;
        assert!((editor.hit_along(toward, |object| object.shape == Shape::Generator)).is_some());
        // It follows a surface that gets another name.
        let mut generation = editor.document.objects[index].generation.clone().unwrap();
        generation.surface = Some("Ground".into());
        editor.document.objects[index].generation = Some(generation);
        editor.finish_frame(false);
        editor.document.objects[0].name = "Hill".into();
        editor.finish_frame(false);
        let generation = editor.document.objects[index].generation.as_ref();
        assert_eq!(generation.unwrap().surface.as_deref(), Some("Hill"));

        let before = editor.document.clone();
        let count = editor.library.all_made(&before)[0].objects.len();
        run(&mut editor, Command::TurnIntoObjects(index));
        assert_eq!(editor.document.objects.len(), index + count);
        assert_eq!(editor.selected.len(), count);
        run(&mut editor, Command::Undo);
        assert_eq!(editor.document, before);
    }

    #[test]
    fn ai_tools_can_change_it() {
        let mut editor = editor();
        let new =
            json!({ "objects": [{ "shape": "generator", "name": "Wood", "position": [0, 0, 0] }] });
        call(&mut editor, "add_objects", new).unwrap();
        let change = json!({ "object": "Wood", "surface": "Ground", "seed": 9, "layers": [
            { "name": "Trees", "density": 20 },
            { "name": "Boxes", "things": [{ "object": "Cube", "share": 2 }, { "shape": "rock" }],
              "size": [0.2, 0.3] },
        ]});
        let answer = call(&mut editor, "change_generator", change).unwrap();
        assert_eq!(answer["layers"][0]["things"][0]["shape"], "tree");
        assert_eq!(answer["layers"][1]["things"][0]["share"], 2.0);
        assert!(answer["layers"][1]["placed"].as_u64().unwrap() > 0);
        let known = json!({ "objects": ["Wood"] });
        let known = call(&mut editor, "get_objects", known).unwrap();
        assert_eq!(known[0]["generation"], answer);
        assert!(known[0].get("mass").is_none());
        let before = editor.document.clone();
        for wrong in [
            json!({ "object": "Cube", "seed": 1 }),
            json!({ "object": "Wood", "surface": "Sea" }),
            json!({ "object": "Wood", "layers": [{ "name": "Trees", "density": 1e9 }] }),
            json!({ "object": "Wood", "layers": [{ "name": "Trees", "hight": 1 }] }),
            json!({ "object": "Wood", "layers": [{ "name": "A", "things": [{ "object": "Lamp" }] }] }),
        ] {
            assert!(
                call(&mut editor, "change_generator", wrong.clone()).is_err(),
                "{wrong}"
            );
        }
        for set in [json!({ "color": [1, 0, 0] }), json!({ "shape": "cube" })] {
            let given = json!({ "changes": [{ "object": "Wood", "set": set }] });
            assert!(call(&mut editor, "change_objects", given).is_err());
        }
        assert_eq!(editor.document, before);
        let bake = json!({ "object": "Wood", "turn_into_objects": true });
        let answer = call(&mut editor, "change_generator", bake).unwrap();
        let added = answer["added"].as_u64().unwrap() as usize;
        assert_eq!(
            editor.document.objects.len(),
            before.objects.len() - 1 + added
        );
    }
}
