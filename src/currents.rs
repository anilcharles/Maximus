//! Water that moves: it flows, rises and falls, breaks around what stands in it, and carries what floats.
//!
//! Each water has a level grid of columns. What is between two columns speeds up toward the lower one and
//! takes water along (the shallow water equations, on a staggered grid as in Chentanez and Müller, "Real-time
//! Simulation of Large Bodies of Water with Small Scale Details", 2010). It is worked out on the processor in
//! the steps of the physics, because what floats has to know it at once, and so that a slow computer gets
//! the same. water.wgsl adds the small waves of the wind, which `wind_waves` knows too.
//!
//! Large waters only have the grid around the camera. Around it, and at its edge, they are as at the start.

use std::{
    collections::HashSet,
    sync::atomic::{AtomicU64, Ordering},
};

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, Quat, Vec2, Vec3, vec2};
use rapier3d::{
    parry::{query::Ray, shape::FeatureId},
    prelude::{
        Collider, ColliderHandle, PhysicsWorld, QueryFilter, QueryPipeline, RigidBodyHandle, Vector,
    },
};

use crate::{
    document::{Document, Object, Shape},
    physics::STEP,
};

/// How fast the water of a river can be at the start, in meters per second.
pub const CURRENT: std::ops::RangeInclusive<f32> = 0.0..=5.0;
/// How many columns the grid of one water has at most.
const MOST: usize = 256 * 256;
/// How wide a column is, in meters.
const SQUARE: [f32; 2] = [0.08, 0.25];
/// The grid follows the camera in steps of so many columns.
const SCROLL: i32 = 16;
/// Only so many waters have a grid, those that are closest to the camera at the start. In the others things float
/// too, but make no rings.
const MOST_WATERS: usize = 4;
const GRAVITY: f32 = 9.81;
/// Rings in a pond are as fast as in water of this depth, in meters. In truth, short waves don't feel a deeper
/// ground.
const FELT: f32 = 0.35;
/// How deep water is where nothing is found below, in meters.
const DEEPEST: f32 = 20.0;
/// What is shallower counts as dry, in meters.
const DRY: f32 = 0.002;
/// How rough the ground is (the number of Manning, as for a stream with stones).
const ROUGH: f32 = 0.035;
/// How many columns at the edge turn back into what they were at the start.
const EDGE: usize = 8;
/// What a cubic meter of water weighs, in kilograms.
const WATER: f32 = 1000.0;
/// How much of the water that a thing takes the place of rises next to it at once.
const PUSHED: f32 = 0.5;

/// Where a water lies. `along` is its own x direction, seen from above.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Frame {
    middle: Vec3,
    along: Vec2,
    half: Vec2,
    /// How much it rises for each meter, along itself and across.
    slope: Vec2,
}

impl Frame {
    /// Nothing for one that stands on its edge.
    fn new(position: Vec3, turn: Quat, scale: Vec3) -> Option<Self> {
        let [x, z] = [Vec3::X, Vec3::Z].map(|axis| turn * axis);
        let normal = turn * Vec3::Y;
        if normal.y.abs() < 0.5 {
            return None;
        }
        let along = vec2(x.x, x.z).try_normalize()?;
        let across = Vec2::new(-along.y, along.x);
        let slopes = -vec2(normal.x, normal.z) / normal.y;
        let reach = |way: Vec2| {
            let x = vec2(x.x, x.z).dot(way).abs() * scale.x.abs();
            (x + vec2(z.x, z.z).dot(way).abs() * scale.z.abs()) * 0.5
        };
        Some(Self {
            middle: position,
            along,
            half: vec2(reach(along), reach(across)),
            slope: vec2(slopes.dot(along), slopes.dot(across)),
        })
    }

    fn across(&self) -> Vec2 {
        vec2(-self.along.y, self.along.x)
    }

    /// Meters from its middle, along itself and across.
    fn inside(&self, place: Vec3) -> Vec2 {
        let away = vec2(place.x - self.middle.x, place.z - self.middle.z);
        vec2(away.dot(self.along), away.dot(self.across()))
    }

    fn outside(&self, inside: Vec2) -> Vec2 {
        vec2(self.middle.x, self.middle.z) + self.along * inside.x + self.across() * inside.y
    }

    /// How high it is at the start.
    fn level(&self, inside: Vec2) -> f32 {
        self.middle.y + self.slope.dot(inside)
    }

    fn turned(&self, way: Vec2) -> Vec2 {
        vec2(way.dot(self.along), way.dot(self.across()))
    }

    fn in_world(&self, way: Vec2) -> Vec2 {
        self.along * way.x + self.across() * way.y
    }
}

/// What the graphics card knows of a water. Must match `Pool` in water.wgsl.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Default, Debug, Pod, Zeroable)]
pub struct Header {
    /// Where the corner of its grid is, and its own x direction.
    corner: [f32; 2],
    along: [f32; 2],
    slope: [f32; 2],
    /// The level at the corner.
    level: f32,
    square: f32,
    /// How many columns it has along itself and across. 0 if it doesn't move.
    count: [u32; 2],
    /// Where its columns start.
    first: u32,
    /// 1 if the grid covers all of it.
    pub is_all: u32,
}

impl Header {
    /// How many squares are between its columns, if it moves.
    pub fn squares(&self) -> Option<u32> {
        let [x, y] = self.count;
        (x > 1 && y > 1).then(|| (x - 1) * (y - 1))
    }
}

/// All waters at a moment, for the renderer.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Shown {
    /// By the object of each.
    pub headers: Vec<(usize, Header)>,
    /// Three numbers for each column, with two of 16 bits in each: how much higher than at the start it
    /// is now and was before, then how deep and how much foam, then how fast. In thousandths.
    pub columns: Vec<[u32; 3]>,
    /// Another one means that the columns are others.
    pub number: u64,
}

static SHOWN: AtomicU64 = AtomicU64::new(1);

/// A wave of the wind. Must match `wave` in water.wgsl.
fn wave(number: usize, strength: f32, wind: Vec2) -> (Vec2, f32, f32, f32) {
    let i = number as f32;
    let turn = wind.y.atan2(wind.x) + (i * 2.4 + 0.7).sin() * 0.9;
    let length = 9.0 * 0.62_f32.powf(i);
    let per_meter = std::f32::consts::TAU / length;
    let along = Vec2::from_angle(turn) * per_meter;
    (
        along,
        length * 0.0065 * strength,
        length,
        (GRAVITY * per_meter).sqrt(),
    )
}

/// How much higher the waves of the wind are at a place. Those shorter than `smallest` are left out. Must
/// match `waves` in water.wgsl.
fn wind_waves(place: Vec2, time: f32, strength: f32, wind: Vec2, smallest: f32) -> f32 {
    if strength <= 0.0 {
        return 0.0;
    }
    let waves = (0..9).map(|number| {
        let (along, height, length, speed) = wave(number, strength, wind);
        let seen = (length / (2.0 * smallest) - 1.0).clamp(0.0, 1.0);
        let i = number as f32;
        let phase = along.dot(place) - speed * time + i * 1.7;
        let bent = phase + 0.6 * ((along.y * -0.37 * place.x + along.x * 0.41 * place.y) + i).sin();
        bent.sin() * height * seen
    });
    waves.sum()
}

/// What a thing does to one place of the water.
#[derive(Clone, Copy)]
struct Push {
    at: usize,
    /// How much of the column it fills, in meters.
    filled: f32,
    way: Vec2,
}

struct Pool {
    object: usize,
    frame: Frame,
    /// The speed at the start, along itself and across.
    current: Vec2,
    sway: f32,
    square: f32,
    /// Each step of the physics is made of so many of its own.
    substeps: usize,
    /// How many columns all of it would have, how many there are, and where the first is.
    whole: IVec2,
    size: [usize; 2],
    first: IVec2,
    ground: Vec<f32>,
    /// How deep it is, and was at the start.
    depth: Vec<f32>,
    usual: Vec<f32>,
    /// How fast it goes along itself and across, where each column meets the one before.
    along: Vec<f32>,
    across: Vec<f32>,
    foam: Vec<f32>,
    /// How much of each column things fill, and whether that is new, so that nothing splashes at the start.
    filled: Vec<f32>,
    is_new: Vec<bool>,
    /// How high the surface was before the last step.
    before: Vec<f32>,
    /// What the last picture showed.
    shown: Vec<i16>,
    /// To work in.
    other: [Vec<f32>; 2],
    fixed: Vec<(ColliderHandle, [IVec2; 2])>,
    /// Where the ground is another one since the last step.
    changed: Vec<[IVec2; 2]>,
    is_hidden: bool,
    /// Nothing moves in it, so there is nothing to work out until something does.
    is_asleep: bool,
    /// What the graphics card has of it while it is asleep.
    asleep: Vec<[u32; 3]>,
}

/// What the water is like somewhere.
#[derive(Clone, Copy, Default, Debug)]
pub struct Found {
    pub surface: f32,
    pub depth: f32,
    /// In meters per second.
    pub way: Vec2,
}

/// The ground below a level, or `None` if there is none. Inside of something that is its top.
fn ground_below(queries: &QueryPipeline, place: Vec2, level: f32) -> Option<f32> {
    /// How much higher than that it looks for the top, in meters. Nothing floods more.
    const ABOVE: f32 = 4.0;
    let cast = |from: f32, way: f32, only: Option<ColliderHandle>| {
        let from = Vector::new(place.x, from, place.y);
        let ray = Ray::new(from, Vector::new(0.0, way, 0.0));
        let is_it = |handle: ColliderHandle, collider: &Collider| {
            let body = (collider.parent()).and_then(|body| queries.bodies.get(body));
            only.is_none_or(|only| only == handle) && body.is_some_and(|body| body.is_enabled())
        };
        let filter = QueryFilter::only_fixed().exclude_sensors();
        let queries = queries.with_filter(filter.predicate(&is_it));
        let (handle, hit) = queries.cast_ray_and_get_normal(&ray, 200.0, true)?;
        // Triangles tell which of their sides it is.
        let is_back = match queries.colliders.get(handle)?.shape().as_trimesh() {
            Some(_) => hit.feature == FeatureId::Face(1),
            None => hit.time_of_impact == 0.0,
        };
        Some((handle, hit.time_of_impact, is_back))
    };
    let from = level + 0.01;
    let (down, up) = (cast(from, -1.0, None), cast(from, 1.0, None));
    let is_inside = match (down, up) {
        (Some((.., true)), _) => true,
        // Below the ground, or in something that stands in it. Above leaves and roofs there is only air.
        (None, Some((.., true))) => true,
        (Some(_), Some((handle, _, true))) => {
            cast(from, -1.0, Some(handle)).is_some_and(|(.., is_back)| is_back)
        }
        _ => false,
    };
    if is_inside {
        let top = match cast(level + ABOVE, -1.0, None) {
            Some((_, far, false)) => level + ABOVE - far,
            _ => level + ABOVE,
        };
        return Some(top.max(from));
    }
    down.map(|(_, far, _)| from - far)
}

impl Pool {
    /// Without a grid. `grow` gives it one.
    fn new(index: usize, object: &Object) -> Option<Self> {
        let frame = Frame::new(object.position, object.turn(), object.scale)?;
        let downhill = -frame.slope;
        let way = match downhill.length() > 0.003 {
            true => downhill.normalize(),
            false => Vec2::X,
        };
        Some(Self {
            object: index,
            frame,
            current: way * object.current,
            sway: object.sway,
            square: SQUARE[1],
            substeps: 1,
            whole: IVec2::ZERO,
            size: [0, 0],
            first: IVec2::ZERO,
            ground: Vec::new(),
            depth: Vec::new(),
            usual: Vec::new(),
            along: Vec::new(),
            across: Vec::new(),
            foam: Vec::new(),
            filled: Vec::new(),
            is_new: Vec::new(),
            before: Vec::new(),
            shown: Vec::new(),
            other: [Vec::new(), Vec::new()],
            fixed: Vec::new(),
            changed: Vec::new(),
            is_hidden: object.hidden,
            is_asleep: false,
            asleep: Vec::new(),
        })
    }

    fn has_grid(&self) -> bool {
        !self.depth.is_empty()
    }

    fn grow(&mut self, world: &PhysicsWorld) {
        let sides = (self.frame.half * 2.0).max(Vec2::splat(0.2));
        let square = (sides.x * sides.y / MOST as f32).sqrt();
        let square = square.clamp(SQUARE[0], SQUARE[1]);
        let whole = (sides / square).ceil().max(Vec2::splat(4.0)).as_ivec2();
        let [x, y] = [whole.x as usize, whole.y as usize];
        // As wide as it is long, if it has room.
        let size = match x * y <= MOST {
            true => [x, y],
            false if x < 256 => [x, MOST / x],
            false if y < 256 => [MOST / y, y],
            false => [256, 256],
        };
        self.size = [size[0].min(x), size[1].min(y)];
        let all = IVec2::new(self.size[0] as i32, self.size[1] as i32);
        (self.square, self.whole, self.first) = (square, whole, (whole - all) / 2);
        let has_current = self.current != Vec2::ZERO;
        self.substeps = if has_current || square < 0.12 { 2 } else { 1 };
        let count = self.size[0] * self.size[1];
        for values in [
            &mut self.ground,
            &mut self.depth,
            &mut self.usual,
            &mut self.along,
            &mut self.across,
            &mut self.foam,
            &mut self.filled,
            &mut self.before,
        ] {
            *values = vec![0.0; count];
        }
        self.other = [vec![0.0; count], vec![0.0; count]];
        (self.is_new, self.shown) = (vec![true; count], vec![0; count]);
        self.find_ground(world, [IVec2::ZERO, all], true);
        self.fixed = self.all_fixed(world);
    }

    /// Something put it there. Then it has no grid any more, because the ground is another one everywhere.
    fn put(&mut self, position: Vec3, turn: Quat, scale: Vec3) {
        let Some(frame) = Frame::new(position, turn, scale) else {
            self.is_hidden = true;
            return;
        };
        if frame != self.frame {
            self.frame = frame;
            self.size = [0, 0];
            self.depth = Vec::new();
        }
    }

    /// Meters from a place to it, seen from above.
    fn far(&self, place: Vec3) -> f32 {
        let outside = self.frame.inside(place).abs() - self.frame.half;
        outside.max(Vec2::ZERO).length()
    }

    fn is_all(&self) -> bool {
        self.size[0] as i32 == self.whole.x && self.size[1] as i32 == self.whole.y
    }

    /// The middle of a column, in meters from the middle of the water.
    fn inside(&self, x: usize, y: usize) -> Vec2 {
        let at = self.first + IVec2::new(x as i32, y as i32);
        (at.as_vec2() + 0.5 - self.whole.as_vec2() * 0.5) * self.square
    }

    /// Where in the grid something is. Whole numbers are the middles of columns.
    fn at(&self, inside: Vec2) -> Vec2 {
        inside / self.square + self.whole.as_vec2() * 0.5 - self.first.as_vec2() - 0.5
    }

    fn level(&self, x: usize, y: usize) -> f32 {
        self.frame.level(self.inside(x, y))
    }

    /// Looks for the ground of the columns in a part of the grid, and fills them as at the start if `is_start`.
    /// Otherwise their surface stays where it is.
    fn find_ground(&mut self, world: &PhysicsWorld, [low, high]: [IVec2; 2], is_start: bool) {
        let most = IVec2::new(self.size[0] as i32, self.size[1] as i32);
        self.is_asleep = false;
        let (low, high) = (low.max(IVec2::ZERO), high.min(most));
        if low.cmpge(high).any() {
            return;
        }
        let rows: Vec<i32> = (low.y..high.y).collect();
        let threads = std::thread::available_parallelism().map_or(1, |count| count.get().min(8));
        let threads = if rows.len() * (high.x - low.x) as usize > 2000 {
            threads
        } else {
            1
        };
        let this = &*self;
        let look = |rows: &[i32]| -> Vec<f32> {
            let queries = world.query_pipeline_with_filter(QueryFilter::default());
            let columns = (rows.iter()).flat_map(|y| (low.x..high.x).map(move |x| (x, *y)));
            let ground = columns.map(|(x, y)| {
                let inside = this.inside(x as usize, y as usize);
                let level = this.frame.level(inside);
                let place = this.frame.outside(inside);
                ground_below(&queries, place, level).unwrap_or(level - DEEPEST)
            });
            ground.collect()
        };
        let found: Vec<f32> = if threads == 1 {
            look(&rows)
        } else {
            std::thread::scope(|scope| {
                let parts = rows.chunks(rows.len().div_ceil(threads));
                let parts: Vec<_> = parts.map(|part| scope.spawn(move || look(part))).collect();
                let parts = parts.into_iter().map(|part| part.join());
                parts.flat_map(Result::unwrap_or_default).collect()
            })
        };
        let places = (low.y..high.y).flat_map(|y| (low.x..high.x).map(move |x| (x, y)));
        for ((x, y), ground) in places.zip(found) {
            let (x, y) = (x as usize, y as usize);
            let at = y * self.size[0] + x;
            let level = self.level(x, y);
            self.usual[at] = (level - ground).max(0.0);
            let was_solid = self.ground[at] > level;
            if is_start {
                self.depth[at] = self.usual[at];
                let is_wet = self.depth[at] > DRY;
                let current = if is_wet { self.current } else { Vec2::ZERO };
                (self.along[at], self.across[at]) = (current.x, current.y);
                self.foam[at] = 0.0;
                self.before[at] = ground + self.depth[at];
            } else if was_solid && self.depth[at] <= DRY {
                // Something stood there, and the water around it closes the gap.
                self.depth[at] = self.usual[at];
            } else if self.depth[at] > DRY {
                self.depth[at] = (self.ground[at] + self.depth[at] - ground).max(0.0);
            }
            self.ground[at] = ground;
            self.is_new[at] = true;
        }
    }

    /// What doesn't move and could be its ground, with the columns around it.
    fn all_fixed(&self, world: &PhysicsWorld) -> Vec<(ColliderHandle, [IVec2; 2])> {
        let fixed = world.colliders.iter().filter(|(_, collider)| {
            let body = collider
                .parent()
                .and_then(|parent| world.bodies.get(parent));
            !collider.is_sensor() && body.is_some_and(|body| body.is_fixed() && body.is_enabled())
        });
        let most = IVec2::new(self.size[0] as i32, self.size[1] as i32);
        let fixed = fixed.map(|(handle, collider)| (handle, self.around(collider)));
        fixed
            .filter(|(_, [low, high])| high.cmpgt(IVec2::ZERO).all() && low.cmplt(most).all())
            .collect()
    }

    /// Which columns are around something.
    fn around(&self, collider: &Collider) -> [IVec2; 2] {
        let bounds = collider.compute_aabb();
        let (low, high) = (bounds.mins, bounds.maxs);
        let corners = [
            (low.x, low.z),
            (high.x, low.z),
            (low.x, high.z),
            (high.x, high.z),
        ];
        let corners = corners.map(|(x, z)| self.at(self.frame.inside(Vec3::new(x, 0.0, z))));
        let low = corners.into_iter().fold(Vec2::INFINITY, Vec2::min);
        let high = corners.into_iter().fold(Vec2::NEG_INFINITY, Vec2::max);
        let far = Vec2::splat(1e6);
        [
            low.floor().clamp(-far, far).as_ivec2(),
            high.ceil().clamp(-far, far).as_ivec2() + 1,
        ]
    }

    /// Looks for its ground again where something that stood still is gone, new or somewhere else. Only in the
    /// next step, because rays don't know it before.
    fn follow_ground(&mut self, world: &PhysicsWorld) {
        for part in std::mem::take(&mut self.changed) {
            self.find_ground(world, part, false);
        }
        let fixed = self.all_fixed(world);
        if fixed != self.fixed {
            let old: HashSet<_> = self.fixed.iter().copied().collect();
            let new: HashSet<_> = fixed.iter().copied().collect();
            let changed = old.symmetric_difference(&new).map(|(_, part)| *part);
            self.changed = changed.collect();
            self.fixed = fixed;
        }
    }

    /// Takes the grid of a large water to where the camera is.
    fn follow_camera(&mut self, world: &PhysicsWorld, camera: Vec3) {
        if self.is_all() {
            return;
        }
        let size = IVec2::new(self.size[0] as i32, self.size[1] as i32);
        let away = self.at(self.frame.inside(camera)) - size.as_vec2() * 0.5;
        if away.abs().max_element() < SCROLL as f32 {
            return;
        }
        let steps = (away / SCROLL as f32).round().as_ivec2() * SCROLL;
        let first = (self.first + steps).clamp(IVec2::ZERO, self.whole - size);
        let moved = first - self.first;
        if moved == IVec2::ZERO {
            return;
        }
        self.first = first;
        let width = self.size[0];
        let shift = |values: &mut Vec<f32>| {
            let old = values.clone();
            for (at, value) in values.iter_mut().enumerate() {
                let from = IVec2::new((at % width) as i32, (at / width) as i32) + moved;
                let is_known = from.cmpge(IVec2::ZERO).all() && from.cmplt(size).all();
                *value = match is_known {
                    true => old[from.y as usize * width + from.x as usize],
                    false => 0.0,
                };
            }
        };
        for values in [
            &mut self.ground,
            &mut self.depth,
            &mut self.usual,
            &mut self.along,
            &mut self.across,
            &mut self.foam,
            &mut self.filled,
            &mut self.before,
        ] {
            shift(values);
        }
        // What changed just now is still found, as the rest is where it was.
        for part in &mut self.changed {
            *part = part.map(|corner| corner - moved);
        }
        let old: HashSet<_> = (self.fixed.iter())
            .map(|(handle, part)| (*handle, part.map(|corner| corner - moved)))
            .collect();
        self.fixed = self.all_fixed(world);
        let known: HashSet<_> = old.iter().map(|(handle, _)| *handle).collect();
        let other = (self.fixed.iter()).filter(|one| known.contains(&one.0) && !old.contains(one));
        let other: Vec<_> = other.map(|(_, part)| *part).collect();
        self.changed.extend(other);
        let (low, high) = ((-moved).max(IVec2::ZERO), (size - moved).min(size));
        if low.cmpge(high).any() {
            self.find_ground(world, [IVec2::ZERO, size], true);
        } else {
            // Above and below what is known, then at its sides.
            let parts = [
                [IVec2::ZERO, IVec2::new(size.x, low.y)],
                [IVec2::new(0, high.y), size],
                [IVec2::new(0, low.y), IVec2::new(low.x, high.y)],
                [IVec2::new(high.x, low.y), IVec2::new(size.x, high.y)],
            ];
            for part in parts {
                self.find_ground(world, part, true);
            }
        }
        for at in 0..self.shown.len() {
            self.shown[at] = self.offset(at, 1.0);
        }
    }

    /// How much higher a column is than at the start, in thousandths of a meter. `part` is how far the last
    /// step is shown.
    fn offset(&self, at: usize, part: f32) -> i16 {
        let (x, y) = (at % self.size[0], at / self.size[0]);
        let level = self.level(x, y);
        let surface = |at: usize| {
            let now = self.ground[at] + self.depth[at];
            self.before[at] + (now - self.before[at]) * part
        };
        if self.depth[at] > DRY {
            return ((surface(at) - level) * 1000.0) as i16;
        }
        // As high as the water next to it, or it would climb up the shore.
        let (mut sum, mut count) = (0.0, 0.0);
        for (x, y) in around(x, y, self.size) {
            let other = y * self.size[0] + x;
            if self.depth[other] > DRY {
                sum += surface(other) - self.level(x, y);
                count += 1.0;
            }
        }
        match count > 0.0 {
            true => (sum / count * 1000.0) as i16,
            false => ((self.ground[at] - level).min(0.0) * 1000.0) as i16,
        }
    }

    /// Whether there is water next to a column.
    fn has_shore(&self, at: usize) -> bool {
        let mut sides = around(at % self.size[0], at / self.size[0], self.size);
        sides.any(|(x, y)| self.depth[y * self.size[0] + x] > DRY)
    }

    /// Lets it flow for one step.
    fn step(&mut self, pushes: &[Push]) {
        let time = STEP / self.substeps as f32;
        for (before, (ground, depth)) in
            (self.before.iter_mut()).zip(self.ground.iter().zip(&self.depth))
        {
            *before = ground + depth;
        }
        // What comes into a column lifts the water there, and what leaves it lets it fall.
        let filled = &mut self.other[0];
        filled.fill(0.0);
        for push in pushes {
            filled[push.at] += push.filled;
        }
        for at in 0..filled.len() {
            let more = filled[at].min(self.depth[at]) - self.filled[at];
            if more == 0.0 {
                self.is_new[at] = false;
                continue;
            }
            if self.is_new[at] {
                self.filled[at] += more;
            } else {
                // Not all at once, or what falls in fast would tear it apart.
                let more = more.clamp(-0.3, 0.3);
                self.filled[at] += more;
                self.depth[at] = (self.depth[at] + more * PUSHED).max(0.0);
            }
            self.is_new[at] = false;
        }
        for _ in 0..self.substeps {
            self.carry(time);
            self.flow(time);
            self.speed_up(time);
            for push in pushes {
                // Together they are as strong as one that fills as much.
                let part = (push.filled / self.depth[push.at].max(0.01)).clamp(0.0, 1.0);
                let (x, y) = (push.at % self.size[0], push.at / self.size[0]);
                for at in [push.at, push.at + usize::from(x + 1 < self.size[0])] {
                    self.along[at] += (push.way.x - self.along[at]) * part;
                }
                let below = if y + 1 < self.size[1] {
                    self.size[0]
                } else {
                    0
                };
                for at in [push.at, push.at + below] {
                    self.across[at] += (push.way.y - self.across[at]) * part;
                }
            }
            self.hold_edge();
        }
    }

    /// The water takes its own speed and its foam along.
    fn carry(&mut self, time: f32) {
        let [width, height] = self.size;
        let step = time / self.square;
        let (along, across) = (&self.along, &self.across);
        let mix = |values: &[f32], x: f32, y: f32| {
            let x = x.clamp(0.0, (width - 2) as f32);
            let y = y.clamp(0.0, (height - 2) as f32);
            let (left, top) = (x as usize, y as usize);
            let (part_x, part_y) = (x - left as f32, y - top as f32);
            let at = top * width + left;
            let upper = values[at] + (values[at + 1] - values[at]) * part_x;
            let at = at + width;
            let lower = values[at] + (values[at + 1] - values[at]) * part_x;
            upper + (lower - upper) * part_y
        };
        let fast = 0.03 / step * 0.25;
        let [new_along, new_across] = &mut self.other;
        new_along.copy_from_slice(along);
        new_across.copy_from_slice(across);
        let mut foam = None;
        for y in 1..height - 1 {
            for x in 1..width - 1 {
                let at = y * width + x;
                if along[at].abs() + across[at].abs() < fast {
                    continue;
                }
                let (x, y) = (x as f32, y as f32);
                // At the side of the column, and then at its top.
                let other =
                    (across[at] + across[at - 1] + across[at + width] + across[at + width - 1])
                        * 0.25;
                new_along[at] = mix(along, x - along[at] * step, y - other * step);
                let other =
                    (along[at] + along[at + 1] + along[at - width] + along[at + 1 - width]) * 0.25;
                new_across[at] = mix(across, x - other * step, y - across[at] * step);
                let foam = foam.get_or_insert_with(|| self.foam.clone());
                let way_x = (along[at] + along[at + 1]) * 0.5;
                let way_y = (across[at] + across[at + width]) * 0.5;
                self.foam[at] = mix(foam, x - way_x * step, y - way_y * step);
            }
        }
        std::mem::swap(&mut self.along, &mut self.other[0]);
        std::mem::swap(&mut self.across, &mut self.other[1]);
    }

    /// Water goes from column to column.
    fn flow(&mut self, time: f32) {
        let [width, height] = self.size;
        let step = time / self.square;
        // No column can lose more than it has.
        let fastest = 0.24 / step;
        let (depth, new) = (&self.depth, &mut self.other[0]);
        new.copy_from_slice(depth);
        // What goes from `a` to `b`.
        let moved = |way: f32, a: f32, b: f32| {
            let way = way.clamp(-fastest, fastest);
            (if way > 0.0 { a } else { b }) * way * step
        };
        for y in 0..height {
            let row = y * width..(y + 1) * width;
            let (depth, new, along) =
                (&depth[row.clone()], &mut new[row.clone()], &self.along[row]);
            let (a, b, along) = (&depth[..width - 1], &depth[1..], &along[1..]);
            let new_a = &mut new[..width - 1];
            for (((new, way), a), b) in new_a.iter_mut().zip(along).zip(a).zip(b) {
                *new -= moved(*way, *a, *b);
            }
            for (((new, way), a), b) in new[1..].iter_mut().zip(along).zip(a).zip(b) {
                *new += moved(*way, *a, *b);
            }
        }
        for y in 1..height {
            let (above, row) = ((y - 1) * width..y * width, y * width..(y + 1) * width);
            let (a, b) = (&depth[above.clone()], &depth[row.clone()]);
            let across = &self.across[row];
            let (new_above, new_row) = new[above.start..].split_at_mut(width);
            let new = new_above.iter_mut().zip(&mut new_row[..width]);
            for ((((new_a, new_b), way), a), b) in new.zip(across).zip(a).zip(b) {
                let moved = moved(*way, *a, *b);
                *new_a -= moved;
                *new_b += moved;
            }
        }
        std::mem::swap(&mut self.depth, &mut self.other[0]);
    }

    /// It speeds up toward where the surface is lower.
    fn speed_up(&mut self, time: f32) {
        let [width, height] = self.size;
        let fastest = 0.24 * self.square / time;
        // Faster waves than this would grow without end.
        let most = (0.5 * self.square / time).powi(2) / GRAVITY;
        let felt = match self.current == Vec2::ZERO && self.frame.slope.length() < 0.003 {
            true => FELT.min(most),
            false => most,
        };
        let push = GRAVITY * time / self.square;
        let (ground, depth) = (&self.ground, &self.depth);
        let calmer = 1.0 - 0.12 * time;
        // All of it without branches, so that the processor does several columns at once.
        let next = |way: f32, [ground_a, deep_a]: [f32; 2], [ground_b, deep_b]: [f32; 2]| {
            let (high_a, high_b) = (ground_a + deep_a, ground_b + deep_b);
            let is_wall =
                (deep_a <= DRY) & (high_a >= high_b) | (deep_b <= DRY) & (high_b >= high_a);
            let deep = if deep_a > deep_b { deep_a } else { deep_b };
            let deep = if deep > DRY { deep } else { DRY };
            let share = if felt < deep { felt / deep } else { 1.0 };
            let way = way * calmer - push * (high_b - high_a) * share;
            // Slower over rough ground, the shallower it is. Close to the depth to the power of 4 / 3.
            let slowed = GRAVITY * ROUGH * ROUGH * way.abs() / (deep * (0.3 + 0.7 * deep));
            let way = (way / (1.0 + time * slowed)).clamp(-fastest, fastest);
            if is_wall { 0.0 } else { way }
        };
        let change = |ways: &mut [f32], a: usize, b: usize| {
            let count = ways.len();
            let a = ground[a..a + count].iter().zip(&depth[a..a + count]);
            let b = ground[b..b + count].iter().zip(&depth[b..b + count]);
            for ((way, a), b) in ways.iter_mut().zip(a).zip(b) {
                *way = next(*way, [*a.0, *a.1], [*b.0, *b.1]);
            }
        };
        for y in 0..height {
            let row = y * width;
            change(&mut self.along[row + 1..row + width], row, row + 1);
        }
        change(&mut self.across[width..], 0, width);
        // Foam comes where water runs into water, and where it falls.
        let each = 1.0 / self.square;
        let left = 1.0 - 0.45 * time;
        for y in 1..height - 1 {
            let row = y * width + 1..(y + 1) * width - 1;
            let count = row.len();
            let (lefts, rights) = (
                &self.along[row.clone()],
                &self.along[row.start + 1..][..count],
            );
            let (tops, bottoms) = (
                &self.across[row.clone()],
                &self.across[row.start + width..][..count],
            );
            let depth = &self.depth[row.clone()];
            let foam = self.foam[row].iter_mut();
            let sides = lefts.iter().zip(rights).zip(tops.iter().zip(bottoms));
            for ((foam, depth), ((left_way, right), (top, bottom))) in foam.zip(depth).zip(sides) {
                let together = ((left_way - right) + (top - bottom)) * each - 1.2;
                let together = if together > 0.0 { together } else { 0.0 };
                let (x, y) = ((left_way + right) * 0.5, (top + bottom) * 0.5);
                let fast = (x * x + y * y).sqrt();
                let deep = if *depth > 0.02 { *depth } else { 0.02 };
                let wild = (fast / (GRAVITY * deep).sqrt() - 0.9).clamp(0.0, 1.5);
                // A film of water on the shore has none.
                let film = ((*depth - 0.03) * 8.0).clamp(0.0, 1.0);
                let made = together * 0.4 + 0.3 * wild * if fast < 2.0 { fast } else { 2.0 };
                let more = *foam * left + made * film * time;
                let more = if more < 1.0 { more } else { 1.0 };
                *foam = if *depth > DRY { more } else { 0.0 };
            }
        }
    }

    /// The rest of the world goes on behind the edge.
    fn hold_edge(&mut self) {
        let [width, height] = self.size;
        let band = EDGE.min(width / 4).min(height / 4).max(1);
        for y in 0..height {
            let from_top = y.min(height - 1 - y);
            for x in 0..width {
                let far = from_top.min(x).min(width - 1 - x);
                if far >= band {
                    if x == band && from_top >= band {
                        // Nothing more in this row until the other side.
                        break;
                    }
                    continue;
                }
                self.hold(y * width + x, far, band);
            }
            if from_top >= band {
                for x in width - band..width {
                    self.hold(y * width + x, width - 1 - x, band);
                }
            }
        }
    }

    fn hold(&mut self, at: usize, far: usize, band: usize) {
        let part = match far {
            0 => 1.0,
            _ => 0.25 * ((band - far) as f32 / band as f32).powi(2),
        };
        self.depth[at] += (self.usual[at] - self.depth[at]) * part;
        let current = match self.usual[at] > DRY {
            true => self.current,
            false => Vec2::ZERO,
        };
        self.along[at] += (current.x - self.along[at]) * part;
        self.across[at] += (current.y - self.across[at]) * part;
    }

    /// What it is like at a place, without the waves of the wind. Nothing outside of it.
    fn find(&self, place: Vec3) -> Option<Found> {
        let inside = self.frame.inside(place);
        if inside.abs().cmpgt(self.frame.half).any() {
            return None;
        }
        let level = self.frame.level(inside);
        let calm = Found {
            surface: level,
            depth: DEEPEST,
            way: self.frame.in_world(self.current),
        };
        if !self.has_grid() {
            return Some(calm);
        }
        let at = self.at(inside);
        let [width, height] = self.size;
        let most = vec2((width - 1) as f32, (height - 1) as f32);
        if at.cmplt(Vec2::splat(-0.5)).any() || at.cmpgt(most + 0.5).any() {
            return Some(calm);
        }
        let at = at.clamp(Vec2::ZERO, most - 0.001);
        let (x, y) = (at.x as usize, at.y as usize);
        let part = at.fract();
        let (mut surface, mut depth, mut way, mut sum) = (0.0, 0.0, Vec2::ZERO, 0.0);
        for (right, below) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let at = (y + below) * width + x + right;
            let share = |is_far: usize, part: f32| if is_far == 1 { part } else { 1.0 - part };
            let share = share(right, part.x) * share(below, part.y);
            depth += self.depth[at] * share;
            if self.depth[at] > DRY && share > 0.0 {
                let higher = self.ground[at] + self.depth[at] - self.level(x + right, y + below);
                surface += higher * share;
                way += vec2(self.along[at], self.across[at]) * share;
                sum += share;
            }
        }
        (sum > 0.0).then(|| Found {
            surface: level + surface / sum,
            depth,
            way: self.frame.in_world(way / sum),
        })
    }
}

/// The columns at the sides of one.
fn around(x: usize, y: usize, size: [usize; 2]) -> impl Iterator<Item = (usize, usize)> {
    let sides = [
        (-1, 0),
        (1, 0),
        (0, -1),
        (0, 1),
        (-1, -1),
        (1, -1),
        (-1, 1),
        (1, 1),
    ];
    sides.into_iter().filter_map(move |(right, down)| {
        let (x, y) = (x.checked_add_signed(right)?, y.checked_add_signed(down)?);
        (x < size[0] && y < size[1]).then_some((x, y))
    })
}

/// All waters of a running scene.
#[derive(Default)]
pub struct Waters {
    pools: Vec<Pool>,
    has_grown: bool,
    /// Of what was shown last.
    number: u64,
    wind: Vec2,
    /// Where the camera is, for waters that are too large for one grid.
    pub camera: Vec3,
    splashes: Vec<(Vec3, f32)>,
    /// Those that it held up in the last step.
    lifted: Vec<RigidBodyHandle>,
    steps: u32,
}

/// Returns whether things float in an object, if it isn't hidden.
pub fn reacts(object: &Object) -> bool {
    object.shape == Shape::Water
        && object.mesh.is_none()
        && object.floating
        && object.motion().is_none()
        && object.tracks.is_empty()
        && object.attached.is_none()
}

impl Waters {
    /// `world` has to know already where everything is.
    pub fn new(document: &Document, world: &PhysicsWorld) -> Self {
        let waters = document.objects.iter().enumerate();
        let waters = waters.filter(|(_, object)| reacts(object));
        let pools = waters.filter_map(|(index, object)| Pool::new(index, object));
        let mut waters = Self {
            pools: pools.collect(),
            wind: document.world.weather.wind(),
            ..Self::default()
        };
        if waters.seen().count() <= MOST_WATERS {
            waters.grow(world);
        }
        waters
    }

    /// Those that are there.
    fn seen(&self) -> impl Iterator<Item = &Pool> {
        self.pools.iter().filter(|pool| !pool.is_hidden)
    }

    /// Gives those a grid that are closest to the camera.
    fn grow(&mut self, world: &PhysicsWorld) {
        self.has_grown = true;
        let camera = self.camera;
        let pools = self.pools.iter_mut().filter(|pool| !pool.is_hidden);
        let mut pools: Vec<_> = pools.collect();
        pools.sort_by(|a, b| a.far(camera).total_cmp(&b.far(camera)));
        for pool in pools.into_iter().take(MOST_WATERS) {
            pool.grow(world);
        }
    }

    fn pool(&mut self, object: usize) -> Option<&mut Pool> {
        self.pools.iter_mut().find(|pool| pool.object == object)
    }

    pub fn set_hidden(&mut self, object: usize, is_hidden: bool) {
        if let Some(pool) = self.pool(object) {
            pool.is_hidden = is_hidden;
        }
    }

    pub fn put(&mut self, object: usize, (position, turn): (Vec3, Quat), scale: Vec3) {
        if let Some(pool) = self.pool(object) {
            pool.put(position, turn, scale);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pools.is_empty()
    }

    /// The water at a place with its waves, whether the place is in it or above. The highest one counts.
    pub fn find(&self, place: Vec3, time: f32) -> Option<Found> {
        let found = self.seen().filter_map(|pool| {
            let mut found = pool.find(place)?;
            let strength = pool.sway * (self.wind.length() / 3.0).powf(0.8);
            let level = vec2(place.x, place.z);
            // Shallow water has lower waves.
            let calm = (found.depth / 0.6).clamp(0.0, 1.0);
            found.surface += calm * wind_waves(level, time, strength, self.wind, 2.0 * pool.square);
            // What is far below the ground isn't in it.
            (place.y > found.surface - found.depth - 1.0).then_some(found)
        });
        found.max_by(|a, b| a.surface.total_cmp(&b.surface))
    }

    /// The water around a thing, which doesn't count what that pushes up itself: in its middle, and how much
    /// higher it is for each meter along x and z.
    pub fn around(&self, place: Vec3, reach: f32, time: f32) -> Option<(Found, Vec2)> {
        const COUNT: usize = 8;
        let reach = reach + 0.3;
        let (mut all, mut slope, mut count) = (Found::default(), Vec2::ZERO, 0);
        for side in 0..COUNT {
            let way = Vec2::from_angle(side as f32 / COUNT as f32 * std::f32::consts::TAU);
            let away = way * reach;
            if let Some(found) = self.find(place + Vec3::new(away.x, 0.0, away.y), time) {
                all.surface += found.surface;
                all.depth += found.depth;
                all.way += found.way;
                slope += way * found.surface;
                count += 1;
            }
        }
        let each = 1.0 / count as f32;
        let slope = match count == COUNT {
            true => slope * (2.0 * each / reach),
            false => Vec2::ZERO,
        };
        let all = Found {
            surface: all.surface * each,
            depth: all.depth * each,
            way: all.way * each,
        };
        (count > 0).then_some((all, slope))
    }

    /// Something falls into it, or takes off: a push down of so many kilograms times meters per second.
    pub fn splash(&mut self, place: Vec3, strength: f32) {
        if self.splashes.len() < 256 {
            self.splashes.push((place, strength));
        }
    }

    /// Goes on for one step, and pushes what is in it. `time` is when the step starts.
    pub fn step(&mut self, world: &mut PhysicsWorld, time: f32) {
        if self.pools.is_empty() {
            return;
        }
        self.steps += 1;
        if !self.has_grown {
            self.grow(world);
        }
        let camera = self.camera;
        for pool in self.pools.iter_mut().filter(|pool| pool.has_grid()) {
            if self.steps.is_multiple_of(3) || !pool.changed.is_empty() {
                pool.follow_ground(world);
            }
            pool.follow_camera(world, camera);
        }
        for handle in std::mem::take(&mut self.lifted) {
            if let Some(body) = world.bodies.get_mut(handle) {
                body.reset_forces(false);
                body.reset_torques(false);
            }
        }
        let mut pushes = vec![Vec::new(); self.pools.len()];
        let bodies: Vec<_> = (world.bodies.iter())
            .filter(|(_, body)| !body.is_fixed() && body.is_enabled())
            .map(|(handle, _)| handle)
            .collect();
        for handle in bodies {
            self.touch(world, handle, time, &mut pushes);
        }
        for (place, strength) in std::mem::take(&mut self.splashes) {
            for pool in self
                .pools
                .iter_mut()
                .filter(|pool| pool.has_grid() && !pool.is_hidden)
            {
                // Not in a river far below a bridge.
                let found = pool.find(place);
                if found.is_some_and(|found| (found.surface - place.y).abs() < 1.5) {
                    pool.splash(place, strength);
                }
            }
        }
        let is_time = self.steps.is_multiple_of(30);
        for (pool, pushes) in self.pools.iter_mut().zip(&pushes) {
            if !pool.has_grid() || pool.is_hidden || pool.is_asleep && pushes.is_empty() {
                continue;
            }
            pool.is_asleep = false;
            pool.asleep.clear();
            pool.step(pushes);
            if is_time && pushes.is_empty() {
                pool.rest();
            }
        }
    }

    /// What a body and the water do to each other.
    fn touch(
        &mut self,
        world: &mut PhysicsWorld,
        handle: RigidBodyHandle,
        time: f32,
        pushes: &mut [Vec<Push>],
    ) {
        let body = &world.bodies[handle];
        let (mut volume, mut area, mut middle, mut way) = (0.0, 0.0, Vec3::ZERO, Vec2::ZERO);
        for collider in body.colliders() {
            let Some(collider) = world.colliders.get(*collider) else {
                continue;
            };
            if collider.is_sensor() {
                continue;
            }
            let bounds = collider.compute_aabb();
            let (low, high) = (bounds.mins, bounds.maxs);
            let corner = Vec3::new(low.x, low.y, low.z);
            let size = Vec3::new(high.x - low.x, high.y - low.y, high.z - low.z);
            let center = corner + size * 0.5;
            // Most things are far away from any water.
            let reach = vec2(size.x, size.z).length() * 0.5;
            let is_near = self.seen().any(|pool| {
                let inside = pool.frame.inside(center);
                let level = pool.frame.level(inside) + 3.0;
                inside.abs().cmplt(pool.frame.half + reach).all()
                    && low.y < level + pool.frame.slope.length() * reach
            });
            if !is_near {
                continue;
            }
            let Some((around, slope)) = self.around(center, reach, time) else {
                continue;
            };
            let count = |side: f32| ((side / 0.1).ceil() as usize).clamp(6, 24);
            let (wide, long) = (count(size.x), count(size.z));
            let each = vec2(size.x / wide as f32, size.z / long as f32);
            // Not the same places every time, or something light could stand on its edge.
            let shift = (vec2(0.755, 0.57) * (self.steps % 4096) as f32).fract();
            for index in 0..wide * long {
                let at = (vec2((index % wide) as f32, (index / wide) as f32) + shift) * each;
                let place = Vec3::new(corner.x + at.x, low.y, corner.z + at.y);
                let away = vec2(place.x - center.x, place.z - center.z);
                let surface = around.surface + slope.dot(away);
                if surface <= low.y {
                    continue;
                }
                let cast = |from: f32, way: f32| {
                    let ray = Ray::new(
                        Vector::new(place.x, from, place.z),
                        Vector::new(0.0, way, 0.0),
                    );
                    let pose = collider.position();
                    (collider.shape()).cast_ray(pose, &ray, size.y + 1.0, true)
                };
                let (Some(up), Some(down)) = (cast(low.y - 0.5, 1.0), cast(high.y + 0.5, -1.0))
                else {
                    continue;
                };
                let bottom = low.y - 0.5 + up;
                let top = (high.y + 0.5 - down).min(surface);
                let deep = top - bottom;
                if deep <= 0.0 {
                    continue;
                }
                let part = each.x * each.y;
                volume += part * deep;
                area += part;
                middle += Vec3::new(place.x, (top + bottom) * 0.5, place.z) * part * deep;
                way += around.way * part * deep;
                let speed = body.linvel();
                let pools = self.pools.iter().zip(pushes.iter_mut());
                for (pool, pushes) in pools.filter(|(pool, _)| pool.has_grid() && !pool.is_hidden) {
                    let way = pool.frame.turned(vec2(speed.x, speed.z));
                    pool.press(place, each, deep, way, pushes);
                }
            }
        }
        if volume <= 0.0 || !body.is_dynamic() {
            return;
        }
        let (middle, way) = (middle / volume, way / volume);
        let mass = body.mass();
        let held = WATER * volume;
        // It has to take some water along, so that light things don't jump out of it.
        let along = 0.5 * held + 0.1 * WATER * area * area.sqrt();
        let lift = (held - mass) * GRAVITY / (mass + along);
        let push = mass * (GRAVITY + lift);
        let speed = body.linvel();
        let rest = Vec3::new(way.x - speed.x, -speed.y, way.y - speed.z);
        let heavy = held / (mass + held);
        let slowed = |rate: f32| 1.0 - (-rate * heavy * STEP).exp();
        let drag = rest.length() * 1.5 / area.sqrt();
        let level = slowed(0.6 + drag);
        let change = Vec3::new(rest.x * level, rest.y * slowed(5.0 + drag), rest.z * level);
        let turning =
            body.angvel() * (-(1.5 + body.angvel().length()) * along / (mass + along) * STEP).exp();
        let body = &mut world.bodies[handle];
        let speed = speed + Vector::from_array(change.to_array());
        body.set_linvel(speed, true);
        body.set_angvel(turning, true);
        let place = Vector::from_array(middle.to_array());
        let push = Vector::new(0.0, push, 0.0);
        body.add_force(push, true);
        // The water around it turns along too.
        let turn = (place - body.center_of_mass()).cross(push);
        body.add_torque(turn * (mass / (mass + along)), true);
        self.lifted.push(handle);
    }

    /// What a picture at a moment in the last step shows.
    pub fn show(&mut self, part: f32) -> Shown {
        let mut shown = Shown::default();
        let pools = self.pools.iter_mut();
        for pool in pools.filter(|pool| pool.has_grid() && !pool.is_hidden) {
            let corner = pool.inside(0, 0);
            shown.headers.push((
                pool.object,
                Header {
                    corner: pool.frame.outside(corner).into(),
                    along: pool.frame.along.into(),
                    slope: pool.frame.slope.into(),
                    level: pool.frame.level(corner),
                    square: pool.square,
                    count: pool.size.map(|side| side as u32),
                    first: shown.columns.len() as u32,
                    is_all: u32::from(pool.is_all()),
                },
            ));
            if pool.is_asleep && !pool.asleep.is_empty() {
                shown.columns.extend_from_slice(&pool.asleep);
                continue;
            }
            // What stays now was there in the last picture too.
            let is_last = pool.is_asleep
                && (0..pool.depth.len()).all(|at| pool.shown[at] == pool.offset(at, 1.0));
            self.number = SHOWN.fetch_add(1, Ordering::Relaxed);
            let first = shown.columns.len();
            pool.asleep.clear();
            let pack = |low: i16, high: i16| u32::from(low as u16) | u32::from(high as u16) << 16;
            for at in 0..pool.depth.len() {
                let offset = pool.offset(at, part);
                let before = std::mem::replace(&mut pool.shown[at], offset);
                let depth = match pool.depth[at] > DRY {
                    true => pool.depth[at],
                    // It reaches into the shore and what stands in it, or there would be a gap next to them.
                    false if pool.has_shore(at) => 2.0 * DRY,
                    false => -0.03,
                };
                let small = |value: f32| (value * 1000.0).clamp(-32_000.0, 32_000.0) as i16;
                shown.columns.push([
                    pack(offset, before),
                    pack(small(depth), small(pool.foam[at])),
                    pack(small(pool.along[at]), small(pool.across[at])),
                ]);
            }
            if is_last {
                pool.asleep = shown.columns[first..].to_vec();
            }
        }
        shown.number = self.number;
        shown
    }
}

impl Pool {
    /// Fills the columns around a place with a part of a thing that is `size` wide and `deep` meters below the
    /// surface. Each is filled as much as it is below that, so that nothing jumps when it moves slowly.
    fn press(&self, place: Vec3, size: Vec2, deep: f32, way: Vec2, pushes: &mut Vec<Push>) {
        let count = (size / self.square).ceil().max(Vec2::ONE);
        let filled = deep * size.x * size.y / (count.x * count.y * self.square * self.square);
        for index in 0..(count.x * count.y) as usize {
            let wide = count.x as usize;
            let part = (vec2((index % wide) as f32, (index / wide) as f32) + 0.5) / count - 0.5;
            let away = part * size;
            let at = self.at(self.frame.inside(place + Vec3::new(away.x, 0.0, away.y)));
            let (low, part) = (at.floor().as_ivec2(), at - at.floor());
            for (right, below) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let share = if right == 1 { part.x } else { 1.0 - part.x }
                    * if below == 1 { part.y } else { 1.0 - part.y };
                let (x, y) = (low.x + right, low.y + below);
                let is_inside =
                    x >= 0 && y >= 0 && x < self.size[0] as i32 && y < self.size[1] as i32;
                if is_inside && share > 0.0 {
                    pushes.push(Push {
                        at: y as usize * self.size[0] + x as usize,
                        filled: filled * share,
                        way,
                    });
                }
            }
        }
    }

    /// Stops working it out if nothing in it moves any more.
    fn rest(&mut self) {
        let is_slow = |way: &f32| way.abs() < 0.004;
        let is_calm = self.current == Vec2::ZERO
            && self.along.iter().chain(&self.across).all(is_slow)
            && self.foam.iter().all(|foam| *foam < 0.01);
        if is_calm {
            self.along.fill(0.0);
            self.across.fill(0.0);
            self.foam.fill(0.0);
            for at in 0..self.depth.len() {
                self.before[at] = self.ground[at] + self.depth[at];
            }
            self.is_asleep = true;
        }
    }

    /// Presses the water down at a place, as wide as the push is strong, and up around it.
    fn splash(&mut self, place: Vec3, strength: f32) {
        if strength == 0.0 {
            return;
        }
        self.is_asleep = false;
        let middle = self.at(self.frame.inside(place));
        let wide = (strength.abs() / WATER).cbrt().clamp(0.1, 3.0);
        let reach = (wide * 2.0 / self.square).ceil();
        let [low, high] = [-1.0, 1.0].map(|side| (middle + side * reach).as_ivec2());
        for y in low.y.max(1)..=high.y.min(self.size[1] as i32 - 2) {
            for x in low.x.max(1)..=high.x.min(self.size[0] as i32 - 2) {
                let at = y as usize * self.size[0] + x as usize;
                let far = (vec2(x as f32, y as f32) - middle).length() * self.square / wide;
                if self.depth[at] > DRY {
                    // All of it together is 0, so no water gets lost.
                    let shape = (1.0 - 2.0 * far * far) * (-2.0 * far * far).exp();
                    let down = shape * wide * 0.4 * strength.signum();
                    self.depth[at] = (self.depth[at] - down).max(DRY);
                    self.foam[at] = (self.foam[at] + 0.8 * (-far * far).exp()).min(1.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::vec3;

    use super::*;
    use crate::{
        document::{Body, Library},
        physics::Physics,
    };

    fn thing(shape: Shape, position: Vec3, scale: Vec3, body: Body) -> Object {
        Object {
            position,
            scale,
            body,
            ..Object::new(shape)
        }
    }

    /// A pool of 12 x 12 meters that is 2 meters deep, with walls around it and no wind.
    fn pool(things: Vec<Object>) -> Document {
        let mut document = Document::default();
        let water = Object {
            sway: 0.0,
            ..thing(Shape::Water, Vec3::ZERO, vec3(13.0, 1.0, 13.0), Body::Fixed)
        };
        let wall = |x: f32, z: f32, wide: f32, long: f32| {
            let (place, size) = (vec3(x, -0.5, z), vec3(wide, 3.0, long));
            thing(Shape::Cube, place, size, Body::Fixed)
        };
        let floor = vec3(20.0, 1.0, 20.0);
        document.objects = vec![
            water,
            thing(Shape::Cube, vec3(0.0, -2.5, 0.0), floor, Body::Fixed),
            wall(-7.0, 0.0, 2.0, 16.0),
            wall(7.0, 0.0, 2.0, 16.0),
            wall(0.0, -7.0, 16.0, 2.0),
            wall(0.0, 7.0, 16.0, 2.0),
        ];
        document.objects.extend(things);
        document
    }

    fn start(document: &Document) -> Physics {
        Physics::new(document, &Library::new()).unwrap()
    }

    fn cube(mass: f32, place: Vec3) -> Object {
        Object {
            mass,
            ..thing(Shape::Cube, place, Vec3::ONE, Body::Moving)
        }
    }

    #[test]
    fn wood_floats_as_deep_as_it_is_heavy_and_stone_sinks() {
        let places = [
            vec3(-3.0, 0.8, -3.0),
            vec3(3.0, 0.8, 3.0),
            vec3(-3.0, 0.8, 3.0),
            vec3(3.0, 0.8, -3.0),
        ];
        let masses = [600.0, 2500.0, 1.0, 250.0];
        let things = masses
            .iter()
            .zip(places)
            .map(|(mass, place)| cube(*mass, place));
        let document = pool(things.collect());
        let mut physics = start(&document);
        physics.advance(25.0);
        let high = |index: usize| physics.place_now(6 + index).unwrap().0.y;
        // Their middle is half a meter above their lowest side.
        let places: Vec<_> = (0..4).map(high).collect();
        assert!((places[0] + 0.1).abs() < 0.05, "{places:?}");
        assert!((places[1] + 1.5).abs() < 0.02, "{places:?}");
        assert!((places[2] - 0.5).abs() < 0.1, "{places:?}");
        assert!((places[3] - 0.25).abs() < 0.08, "{places:?}");
        for index in 6..10 {
            // The smallest waves throw a single kilogram about.
            let is_calm = physics.velocity(index).length() < 0.05;
            assert!(is_calm || index == 8, "{index}");
        }
    }

    #[test]
    fn calm_water_stays_calm_and_a_splash_makes_rings() {
        let mut physics = start(&pool(vec![cube(600.0, vec3(0.0, 30.0, 0.0))]));
        physics.advance(1.0);
        let far = vec3(3.0, 0.0, 0.0);
        let high = |physics: &Physics, place: Vec3| physics.water(place).unwrap().surface;
        assert!(high(&physics, far).abs() < 1e-4, "{}", high(&physics, far));
        physics.splash(Vec3::ZERO, 300.0);
        physics.advance(1.0 + STEP * 2.0);
        assert!(high(&physics, Vec3::ZERO) < -0.05);
        assert!(high(&physics, far).abs() < 1e-3);
        let mut most = 0.0_f32;
        for frame in 0..90 {
            physics.advance(1.05 + frame as f32 / 60.0);
            most = most.max(high(&physics, far).abs());
        }
        assert!(most > 0.01, "{most}");
        // Nothing falls into the pool for 2.4 seconds.
        let mut calm = start(&pool(vec![cube(1.0, vec3(30.0, 900.0, 0.0))]));
        calm.splash(Vec3::ZERO, 300.0);
        calm.advance(40.0);
        assert!(high(&calm, far).abs() < 2e-3, "{}", high(&calm, far));
    }

    #[test]
    fn a_river_runs_downhill_and_takes_things_along() {
        let mut document = pool(Vec::new());
        document.objects.truncate(2);
        let down = Vec3::Z * -2.0;
        let water = &mut document.objects[0];
        (water.scale, water.rotation, water.current) = (vec3(40.0, 1.0, 6.0), down, 1.0);
        let floor = &mut document.objects[1];
        (floor.scale, floor.rotation) = (vec3(60.0, 1.0, 20.0), down);
        floor.position.y = -1.1;
        document.objects.push(Object {
            scale: Vec3::splat(0.4),
            ..cube(20.0, vec3(-12.0, 1.0, 0.0))
        });
        let mut physics = start(&document);
        physics.advance(6.0);
        let place = physics.place_now(2).unwrap().0;
        assert!(place.x > -6.0 && place.z.abs() < 1.5, "{place}");
        let found = physics.water(vec3(0.0, 0.0, 0.0)).unwrap();
        assert!(found.way.x > 1.0 && found.way.x < 4.5, "{found:?}");
        assert!(found.depth > 0.2 && found.depth < 0.9, "{found:?}");
    }

    #[test]
    fn nobody_finds_water_behind_a_wall_or_below_the_ground() {
        let physics = start(&pool(vec![cube(1.0, vec3(0.0, 5.0, 0.0))]));
        assert!(physics.water(vec3(5.5, 0.0, 0.0)).is_some());
        assert!(physics.water(vec3(6.4, 0.0, 0.0)).is_none());
        assert!(physics.water(vec3(0.0, -4.0, 0.0)).is_none());
        assert!(physics.water(vec3(20.0, 0.0, 0.0)).is_none());
    }

    #[test]
    fn terrains_and_models_are_shores() {
        let mut document = Document::default();
        let water = Vec3::Y * -0.5;
        let size = vec3(60.0, 1.0, 60.0);
        let floating = cube(600.0, vec3(0.0, 90.0, 0.0));
        document.objects = vec![
            thing(Shape::Water, water, size, Body::Fixed),
            Object::new(Shape::Terrain),
            floating,
        ];
        document.objects[0].sway = 0.0;
        // A rock made of triangles that goes through the surface.
        let rock = thing(Shape::Cube, Vec3::ZERO, Vec3::splat(4.0), Body::Fixed);
        let solid = Library::new().solid(Shape::Cube).unwrap();
        document.objects.push(Object {
            mesh: Some(crate::solid::SharedSolid::new(solid)),
            ..rock
        });
        // As high as the middle of the ground that is there.
        let physics = start(&document);
        let places = (-20..20).map(|at| vec3(at as f32, 90.0, at as f32 * 0.7));
        let ground = places.map(|place| physics.ground(place, 200.0, 2).unwrap().0);
        let mut ground: Vec<_> = ground.collect();
        ground.sort_by(f32::total_cmp);
        let level = ground[20];
        document.objects[0].position.y = level;
        document.objects[3].position.y = level + 0.5;
        let physics = start(&document);
        let (mut wet, mut dry) = (0, 0);
        for x in -14..14 {
            for z in -14..14 {
                let place = vec3(x as f32 * 2.0 + 0.3, 89.0, z as f32 * 2.0 + 0.3);
                let (high, _) = physics.ground(place, 200.0, 2).unwrap();
                let deep = level - high;
                let found = physics.water(place.with_y(level));
                if deep > 0.3 {
                    wet += 1;
                    let depth = found.map_or(0.0, |found| found.depth);
                    assert!((depth - deep).abs() < 0.3, "{place}: {depth} {deep}");
                } else if deep < -0.3 {
                    dry += 1;
                    assert!(found.is_none(), "{place}: {found:?} {deep}");
                }
            }
        }
        assert!(wet > 20 && dry > 20, "{wet} {dry}");
        assert!(physics.water(vec3(1.0, level, 1.0)).is_none());
    }

    #[test]
    fn hidden_and_moved_waters_hold_nothing_there() {
        let mut document = pool(vec![cube(600.0, vec3(0.0, 0.0, 0.0))]);
        document.objects[1].soft = 0.01;
        let mut physics = start(&document);
        physics.advance(1.0);
        assert!(physics.water(Vec3::X * 3.0).is_some());
        physics.set_hidden(0, true);
        assert!(physics.water(Vec3::X * 3.0).is_none());
        physics.advance(4.0);
        assert!(physics.place_now(6).unwrap().0.y < -1.4);
        physics.set_hidden(0, false);
        // It rises with the water that a script lifts.
        physics.put(0, (Vec3::Y * 0.5, Quat::IDENTITY));
        physics.advance(12.0);
        let high = physics.place_now(6).unwrap().0.y;
        assert!((high - 0.4).abs() < 0.1, "{high}");
        assert!(physics.show_waters(12.0).headers.is_empty());
    }

    #[test]
    fn things_float_in_every_water_and_calm_ones_rest() {
        let mut document = pool(Vec::new());
        let water = document.objects[0].clone();
        document.objects.clear();
        for index in 0..8 {
            let place = vec3(index as f32 * 40.0, 0.0, 0.0);
            document.objects.push(Object {
                position: place,
                ..water.clone()
            });
            document.objects.push(cube(600.0, place + Vec3::Y));
        }
        // The camera is at the last ones.
        let mut physics = start(&document);
        physics.see(vec3(300.0, 0.0, 0.0));
        physics.advance(12.0);
        for index in 0..8 {
            let high = physics.place_now(index * 2 + 1).unwrap().0.y;
            assert!((high + 0.1).abs() < 0.06, "{index}: {high}");
        }
        let shown = physics.show_waters(12.0);
        let mut moving: Vec<_> = shown.headers.iter().map(|(object, _)| *object).collect();
        moving.sort_unstable();
        assert_eq!(moving, [8, 10, 12, 14]);

        let mut calm = start(&pool(vec![cube(1.0, vec3(30.0, 9000.0, 0.0))]));
        calm.advance(1.0);
        calm.show_waters(1.0);
        let first = calm.show_waters(1.0).number;
        calm.advance(2.0);
        assert_eq!(calm.show_waters(2.0).number, first);
        calm.splash(Vec3::X, 100.0);
        calm.advance(2.1);
        assert_ne!(calm.show_waters(2.1).number, first);
    }

    #[test]
    fn who_walks_into_deep_water_swims() {
        let person = vec3(0.5, 1.8, 0.5);
        let person = thing(Shape::Cube, vec3(0.0, 0.5, 0.0), person, Body::Fixed);
        let mut document = pool(vec![person, cube(1.0, vec3(4.0, 9.0, 4.0))]);
        document.objects[0].sway = 0.0;
        // Something has to be soft, or nobody could walk without a script.
        document.objects[1].soft = 0.01;
        let mut physics = start(&document);
        let mut fall = 0.0;
        for step in 1..300 {
            let (on_floor, _) = physics.walk(6, vec3(1.0, fall, 0.0)).unwrap();
            fall = if on_floor { 0.0 } else { fall - 20.0 * STEP };
            physics.advance(step as f32 * STEP);
        }
        let place = physics.place_now(6).unwrap().0;
        // Most of it is below, and it got ahead half as fast as on land.
        assert!((place.y + 0.58).abs() < 0.15, "{place}");
        assert!(place.x > 1.8 && place.x < 3.2, "{place}");
    }

    #[test]
    fn the_grid_follows_the_camera_over_a_sea() {
        let mut document = pool(vec![cube(600.0, vec3(300.0, 1.0, 0.0))]);
        document.objects[0].scale = vec3(1000.0, 1.0, 1000.0);
        document.objects.truncate(7);
        document.objects.drain(1..6);
        let mut physics = start(&document);
        for step in 0..60 {
            physics.see(vec3(5.0 * step as f32, 2.0, 0.0));
            if step == 57 {
                physics.splash(vec3(300.0, 0.0, 0.0), 200.0);
            }
            physics.advance(step as f32 / 30.0);
        }
        let shown = physics.show_waters(1.9);
        let (_, header) = shown.headers[0];
        assert_eq!((header.count, header.is_all), ([256, 256], 0));
        let middle = header.corner[0] + 32.0;
        assert!((middle - 295.0).abs() < 8.0, "{middle}");
        assert!(shown.columns.iter().any(|column| column[0] as i16 > 0));
        physics.advance(20.0);
        assert!((physics.place_now(1).unwrap().0.y + 0.1).abs() < 0.05);
    }

    #[test]
    #[ignore = "by hand"]
    fn water_is_fast_enough() {
        for (size, name) in [(13.0, "pool"), (64.0, "lake"), (1000.0, "sea")] {
            let things = (0..30).map(|at| {
                cube(
                    600.0,
                    vec3((at % 6) as f32 * 1.5 - 4.0, 1.0 + at as f32 * 0.5, 0.0),
                )
            });
            let mut document = pool(things.collect());
            document.objects[0].scale = vec3(size, 1.0, size);
            let began = std::time::Instant::now();
            let mut physics = start(&document);
            let started = began.elapsed();
            physics.advance(5.0);
            let took = physics.cost();
            let began = std::time::Instant::now();
            let _ = physics.show_waters(4.99);
            println!(
                "{name}: start {started:?}, step {took:?}, show {:?}",
                began.elapsed()
            );
        }
    }
}
