//! Ways around walls for those who walk, such as enemies.
//!
//! The ground is looked at in small columns, only where someone wants to walk, and a search goes from
//! the goal to whoever asks. Everyone with the same goal shares one search, so a crowd costs little more
//! than one. Each step of the game looks at and searches only so much, counted and not timed, so that the
//! result is the same on every computer.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap, HashMap, HashSet},
};

use glam::{IVec2, Vec2, Vec3, ivec2, vec2, vec3};
use rapier3d::{
    parry::{
        bounding_volume::{Aabb, BoundingVolume},
        query::{Ray, intersection_test},
        shape::Capsule,
    },
    prelude::{Collider, PhysicsWorld, Pose, QueryFilter, RigidBodyHandle, Vector},
};

/// How many columns a tile has on each side.
const SIDE: i32 = 32;
/// The most floors above each other. What is below them is left out.
const FLOORS: usize = 15;
/// How high a step can be that is walked over, as in `Physics::walk`.
const STEP_UP: f32 = 0.35;
/// How steep the ground can be: the cosine of 50 degrees, as in `Physics::walk`.
const STEEPEST: f32 = 0.642_787;
/// How far down someone jumps, and how much further they would walk to avoid it, in meters.
const JUMP: f32 = 1.5;
const JUMP_COSTS: f32 = 2.0;
/// How far below a place its floor can be.
const BELOW: f32 = 4.0;
/// How many tiles are looked at and how many columns are searched in each step of the game.
const TILES: u32 = 4;
const SEARCHED: u32 = 6000;
/// A search for a way ends after so many columns: at most, which is about 40 m in all directions.
const MOST_SEARCHED: usize = 150_000;
const MOST_SEARCHES: usize = 32;
const MOST_TILES: usize = 4000;
/// Steps between two looks at what was moved.
const LOOKS: u32 = 10;
/// How many columns someone looks ahead to cut corners, and how many of them can be hidden in a row.
const AHEAD: usize = 64;
const HIDDEN: usize = 8;
/// How long someone who can't get to a place is told so without another search, in steps.
const LOST: u32 = 300;

/// How large someone is who walks, in centimeters: the radius and the height.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Size {
    radius: u32,
    height: u32,
}

impl Size {
    /// Sizes that are almost the same share everything.
    pub fn new(radius: f32, height: f32) -> Self {
        let rounded = |size: f32, to: f32| ((size / to).ceil() * to * 100.0).round() as u32;
        let radius = rounded(radius.clamp(0.05, 20.0) - 0.01, 0.1);
        Self {
            radius,
            height: rounded(height.clamp(0.1, 50.0) - 0.01, 0.25).max(2 * radius),
        }
    }

    /// A little thinner than it is, because it slides along what it touches.
    fn radius(self) -> f32 {
        self.radius as f32 / 100.0 * 0.85
    }

    fn height(self) -> f32 {
        self.height as f32 / 100.0
    }

    /// How wide a column is. No gap that it fits through is missed.
    fn column(self) -> f32 {
        (self.radius as f32 / 100.0 * 0.6).clamp(0.2, 1.0)
    }
}

/// One floor of a column.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
struct Spot {
    x: i32,
    z: i32,
    floor: u8,
}

impl Spot {
    fn column(self) -> IVec2 {
        ivec2(self.x, self.z)
    }
}

/// The floors in a square of columns where someone fits, from the highest to the lowest.
struct Tile {
    /// Where the floors of each column start in `floors`.
    starts: Vec<u32>,
    floors: Vec<f32>,
}

/// A number that can be sorted.
#[derive(Clone, Copy, PartialEq)]
struct Far(f32);

impl Eq for Far {}

impl PartialOrd for Far {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Far {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

#[derive(Clone, Copy)]
struct Reached {
    /// How far it is from here to the goal.
    far: f32,
    next: Spot,
    is_done: bool,
}

/// A search from a goal, which goes on for everyone who asks.
struct Search {
    size: Size,
    goal: Spot,
    reached: HashMap<Spot, Reached>,
    open: BinaryHeap<Reverse<(Far, Spot)>>,
    /// Whom `open` is sorted for.
    aim: Spot,
    used: u32,
}

/// What is known about a way.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Route {
    /// Go to this place next, in a straight line.
    Next(Vec3),
    /// It isn't known yet. Ask again in the next step.
    Looking,
    /// There is none, or it is too long.
    None,
}

/// Where something solid is, and the box around it.
type Known = Option<(Pose, Aabb)>;

/// Something that was moved isn't counted as moved before it rests.
#[derive(Default)]
struct Moved {
    /// As the tiles have it.
    known: Known,
    /// As it was at the last look.
    seen: Known,
    /// Around everywhere it was since it left `known`. A tile can have it there.
    passed: Option<Aabb>,
}

#[derive(Default)]
pub struct Routes {
    tiles: BTreeMap<(Size, i32, i32), Tile>,
    searches: Vec<Search>,
    /// Who couldn't get where, and when that was found out.
    lost: Vec<(Size, Spot, Spot, u32)>,
    /// Who walked. Nobody has to go around them, because they will be somewhere else.
    walkers: HashSet<RigidBodyHandle>,
    /// What never rests.
    moving: HashSet<RigidBodyHandle>,
    moved: Vec<Moved>,
    /// Someone asked for a way.
    is_used: bool,
    steps: u32,
    tiles_left: u32,
    searched_left: u32,
}

fn vector(at: Vec3) -> Vector {
    Vector::from_array(at.to_array())
}

impl Routes {
    pub fn walks(&mut self, body: RigidBodyHandle) {
        self.walkers.insert(body);
    }

    pub fn forget(&mut self, body: RigidBodyHandle) {
        self.walkers.remove(&body);
    }

    /// Call before each step. `bodies` are those that scripts can move, and `moving` those that never rest.
    pub fn step(
        &mut self,
        world: &PhysicsWorld,
        bodies: &[Option<RigidBodyHandle>],
        moving: impl Iterator<Item = RigidBodyHandle>,
    ) {
        if self.steps.is_multiple_of(LOOKS) {
            self.moving = moving.collect();
        }
        self.steps += 1;
        self.tiles_left = TILES;
        self.searched_left = SEARCHED;
        if self.is_used && self.steps.is_multiple_of(LOOKS) {
            self.look(world, bodies);
        }
    }

    /// Forgets the ground where something was put, taken away or moved.
    fn look(&mut self, world: &PhysicsWorld, bodies: &[Option<RigidBodyHandle>]) {
        let is_first = self.moved.is_empty();
        self.moved.resize_with(bodies.len(), Moved::default);
        let mut changed = Vec::new();
        for (moved, body) in self.moved.iter_mut().zip(bodies) {
            let now = body.and_then(|body| solid(world, body, &self.walkers, &self.moving));
            let same = |a: &Known, b: &Known| match (a, b) {
                (Some((a, around)), Some((b, other))) => {
                    a == b && around.mins == other.mins && around.maxs == other.maxs
                }
                (a, b) => a.is_none() && b.is_none(),
            };
            if is_first {
                // The tiles until now are from a moment ago.
                let can_move = body.is_some_and(|body| !world.bodies[body].is_fixed());
                changed.extend(now.filter(|_| can_move).map(|(_, around)| around));
                (moved.known, moved.seen) = (now, now);
            } else if !same(&moved.seen, &now) {
                let around = [moved.seen, now, moved.known].into_iter().flatten();
                let around = around.map(|(_, around)| around).chain(moved.passed);
                moved.passed = around.reduce(|a, b| a.merged(&b));
                moved.seen = now;
            } else if let Some(passed) = moved.passed.take() {
                changed.push(passed);
                moved.known = now;
            }
        }
        self.forget_boxes(&changed);
    }

    /// Something else changed in a box with these corners.
    pub fn forget_around(&mut self, [low, high]: [Vec3; 2]) {
        let corners = [low, high].map(|corner| Vector::from_array(corner.to_array()));
        self.forget_boxes(&[Aabb::new(corners[0], corners[1])]);
    }

    fn forget_boxes(&mut self, changed: &[Aabb]) {
        if changed.is_empty() {
            return;
        }
        self.tiles.retain(|&(size, x, z), _| {
            let side = size.column() * SIDE as f32;
            let (low, high) = (vec2(x as f32, z as f32) * side, side);
            !changed.iter().any(|around| {
                let room = size.radius() + size.column();
                around.mins.x - room <= low.x + high
                    && around.maxs.x + room >= low.x
                    && around.mins.z - room <= low.y + high
                    && around.maxs.z + room >= low.y
            })
        });
        self.searches.clear();
        self.lost.clear();
    }

    /// Where someone has to go next to get from one place to another. Both can be above the floor.
    pub fn find(&mut self, world: &PhysicsWorld, size: Size, from: Vec3, to: Vec3) -> Route {
        // Far from the middle, columns can't be told apart.
        if !from.is_finite() || !to.is_finite() || from.abs().max(to.abs()).max_element() > 1e5 {
            return Route::None;
        }
        self.is_used = true;
        let mut ground = Ground {
            tiles: &mut self.tiles,
            left: &mut self.tiles_left,
            world,
            walkers: &self.walkers,
            moving: &self.moving,
            size,
        };
        let Ok(start) = ground.spot(from) else {
            return Route::Looking;
        };
        let Ok(goal) = ground.spot(to) else {
            return Route::Looking;
        };
        let (Some(start), Some(goal)) = (start, goal) else {
            return Route::None;
        };
        if start == goal {
            return Route::Next(to);
        }
        match ground.is_straight(start, goal) {
            Err(Unknown) => return Route::Looking,
            Ok(true) => return Route::Next(to),
            Ok(false) => {}
        }
        // From far away, the way to where the goal was a moment ago starts the same.
        let between = |a: Spot, b: Spot| (a.column() - b.column()).as_vec2().length();
        let near = (between(start, goal) * 0.1).min(2.0 / size.column());
        let fits = |search: &Search| {
            search.size == size
                && between(search.goal, goal) <= near
                && (search.goal == goal
                    || ground.height(search.goal).is_some_and(|height| {
                        ground
                            .height(goal)
                            .is_some_and(|goal| (goal - height).abs() < 1.0)
                    }))
        };
        let steps = self.steps;
        (self.lost).retain(|(.., since)| steps.saturating_sub(*since) < LOST);
        let is_lost = |&(other, from, to, _): &(Size, Spot, Spot, u32)| {
            other == size && from == start && between(to, goal) <= near
        };
        if self.lost.iter().any(is_lost) {
            return Route::None;
        }
        let place = match self.searches.iter().position(fits) {
            Some(place) => place,
            None => {
                if self.searches.len() >= MOST_SEARCHES {
                    let oldest = (0..self.searches.len()).min_by_key(|&i| self.searches[i].used);
                    self.searches.swap_remove(oldest.unwrap_or(0));
                }
                self.searches.push(Search::new(size, goal, start));
                self.searches.len() - 1
            }
        };
        let search = &mut self.searches[place];
        search.used = steps;
        match search.reach(start, &mut ground, &mut self.searched_left) {
            Err(Unknown) => return Route::Looking,
            Ok(false) => {
                // One that became too large says nothing about others, who may be close to the goal.
                if search.reached.len() > MOST_SEARCHED {
                    self.searches.swap_remove(place);
                    self.lost.push((size, start, goal, steps));
                }
                return Route::None;
            }
            Ok(true) => {}
        }
        // The last place on the way that can be seen from here.
        let mut best = search.reached[&start].next;
        let mut next = best;
        let mut hidden = 0;
        for _ in 0..AHEAD {
            if next == search.goal {
                break;
            }
            next = search.reached[&next].next;
            match ground.is_straight(start, next) {
                Ok(true) => (best, hidden) = (next, 0),
                // A corner hides the rest, but a step can hide a place for a moment only.
                Ok(false) if hidden < HIDDEN => hidden += 1,
                Ok(false) | Err(Unknown) => break,
            }
        }
        match ground.place(best) {
            Some(place) => Route::Next(place),
            None => Route::Looking,
        }
    }

    /// Keeps memory small in a large world. Call it after `find`.
    pub fn tidy(&mut self) {
        if self.tiles.len() > MOST_TILES {
            self.tiles.clear();
            self.searches.clear();
        }
    }
}

/// A body if it stands in the way.
fn solid(
    world: &PhysicsWorld,
    body: RigidBodyHandle,
    walkers: &HashSet<RigidBodyHandle>,
    moving: &HashSet<RigidBodyHandle>,
) -> Known {
    let own = world.bodies.get(body)?;
    if !own.is_enabled() || own.is_dynamic() || walkers.contains(&body) || moving.contains(&body) {
        return None;
    }
    let colliders = own.colliders().iter();
    let colliders = colliders.map(|&collider| &world.colliders[collider]);
    let boxes = colliders
        .filter(|collider| !collider.is_sensor())
        .map(Collider::compute_aabb);
    let around = boxes.reduce(|a, b| a.merged(&b))?;
    Some((*own.position(), around))
}

/// A tile that nobody looked at yet, and no time left for it in this step.
struct Unknown;

/// The ground for someone of a certain size.
struct Ground<'a> {
    tiles: &'a mut BTreeMap<(Size, i32, i32), Tile>,
    left: &'a mut u32,
    world: &'a PhysicsWorld,
    walkers: &'a HashSet<RigidBodyHandle>,
    moving: &'a HashSet<RigidBodyHandle>,
    size: Size,
}

impl Ground<'_> {
    fn key(&self, column: IVec2) -> (Size, i32, i32) {
        let tile = column.div_euclid(IVec2::splat(SIDE));
        (self.size, tile.x, tile.y)
    }

    fn known(&self, column: IVec2) -> Option<&[f32]> {
        let tile = self.tiles.get(&self.key(column))?;
        let own = column.rem_euclid(IVec2::splat(SIDE));
        let place = (own.y * SIDE + own.x) as usize;
        Some(&tile.floors[tile.starts[place] as usize..tile.starts[place + 1] as usize])
    }

    /// The heights of the floors of a column, after looking at its tile if that is new.
    fn floors(&mut self, column: IVec2) -> Result<&[f32], Unknown> {
        let key = self.key(column);
        if !self.tiles.contains_key(&key) {
            if *self.left == 0 {
                return Err(Unknown);
            }
            *self.left -= 1;
            let tile = self.look(ivec2(key.1, key.2));
            self.tiles.insert(key, tile);
        }
        self.known(column).ok_or(Unknown)
    }

    fn height(&self, spot: Spot) -> Option<f32> {
        let floors = self.known(spot.column())?;
        floors.get(spot.floor as usize).copied()
    }

    fn middle(&self, column: IVec2) -> Vec2 {
        (column.as_vec2() + 0.5) * self.size.column()
    }

    fn place(&self, spot: Spot) -> Option<Vec3> {
        let at = self.middle(spot.column());
        Some(vec3(at.x, self.height(spot)?, at.y))
    }

    /// The free spot nearest to a place, on the floor that is below it.
    fn spot(&mut self, at: Vec3) -> Result<Option<Spot>, Unknown> {
        let own = (vec2(at.x, at.z) / self.size.column()).floor().as_ivec2();
        // Someone at a wall is in a column where only a thinner one would fit.
        let around = (self.size.radius() / self.size.column()).ceil() as i32 + 2;
        let mut best: Option<(f32, Spot)> = None;
        let below = |&height: &f32| height <= at.y + STEP_UP && height > at.y - BELOW;
        if let Some(floor) = self.floors(own)?.iter().position(below) {
            let (x, z, floor) = (own.x, own.y, floor as u8);
            return Ok(Some(Spot { x, z, floor }));
        }
        for z in -around..=around {
            for x in -around..=around {
                let column = own + ivec2(x, z);
                let far = self.middle(column).distance_squared(vec2(at.x, at.z));
                if best.is_some_and(|(best, _)| best <= far) {
                    continue;
                }
                let floors = self.floors(column)?;
                if let Some(floor) = floors.iter().position(below) {
                    let (x, z, floor) = (column.x, column.y, floor as u8);
                    best = Some((far, Spot { x, z, floor }));
                }
            }
        }
        Ok(best.map(|(_, spot)| spot))
    }

    /// How much higher the next column can be on ground that isn't too steep.
    fn climb(&self, across: f32) -> f32 {
        let steepest = (1.0 - STEEPEST * STEEPEST).sqrt() / STEEPEST;
        STEP_UP.max(self.size.column() * across * steepest) + 0.01
    }

    /// The floor of a neighboring column that someone walks onto from this height.
    fn beside(&mut self, height: f32, column: IVec2) -> Result<Option<(u8, f32)>, Unknown> {
        let climb = self.climb(1.0);
        let floors = self.floors(column)?.iter().enumerate();
        let near = floors.map(|(floor, &other)| (floor as u8, other));
        let near = near.filter(|(_, other)| (other - height).abs() <= climb);
        Ok(near.min_by(|a, b| (a.1 - height).abs().total_cmp(&(b.1 - height).abs())))
    }

    /// If someone can walk from one spot to another without turning.
    fn is_straight(&mut self, from: Spot, to: Spot) -> Result<bool, Unknown> {
        let (Some(mut height), Some(goal)) = (self.height(from), self.height(to)) else {
            return Err(Unknown);
        };
        let (start, way) = (from.column(), to.column() - from.column());
        // Both columns at every corner that the line goes past.
        let steps = way.abs().max_element() * 2;
        let mut last = start;
        for step in 1..=steps {
            let at = start.as_vec2() + way.as_vec2() * (step as f32 / steps as f32);
            let column = at.round().as_ivec2();
            if column == last {
                continue;
            }
            if column.x != last.x && column.y != last.y {
                for side in [ivec2(column.x, last.y), ivec2(last.x, column.y)] {
                    if self.beside(height, side)?.is_none() {
                        return Ok(false);
                    }
                }
            }
            match self.beside(height, column)? {
                Some((_, next)) => height = next,
                None => return Ok(false),
            }
            last = column;
        }
        Ok((height - goal).abs() < 0.01)
    }

    /// If nothing is between two columns, as high above a floor as a knee.
    fn is_open(&self, from: IVec2, to: IVec2, floor: f32) -> bool {
        let [from, to] = [from, to].map(|column| {
            let at = self.middle(column);
            vec3(at.x, floor + STEP_UP, at.y)
        });
        let counts = |_, collider: &Collider| self.counts(collider);
        let filter = QueryFilter::default().exclude_sensors().predicate(&counts);
        let queries = self.world.query_pipeline_with_filter(filter);
        let ray = Ray::new(vector(from), vector(to - from));
        queries.cast_ray(&ray, 1.0, true).is_none()
    }

    fn counts(&self, collider: &Collider) -> bool {
        let body = collider.parent();
        body.is_none_or(|body| solid(self.world, body, self.walkers, self.moving).is_some())
    }

    /// Looks at all columns of a tile.
    fn look(&self, tile: IVec2) -> Tile {
        let column = self.size.column();
        let (radius, height) = (self.size.radius(), self.size.height());
        let low = tile.as_vec2() * SIDE as f32 * column - radius;
        let high = (tile + 1).as_vec2() * SIDE as f32 * column + radius;
        let around = Aabb::new(
            Vector::new(low.x, -1e6, low.y),
            Vector::new(high.x, 1e6, high.y),
        );
        let counts = |_, collider: &Collider| {
            let body = collider.parent();
            body.is_none_or(|body| solid(self.world, body, self.walkers, self.moving).is_some())
        };
        let filter = QueryFilter::default().exclude_sensors().predicate(&counts);
        let queries = self.world.query_pipeline_with_filter(filter);
        // Without the query pipeline's own places, which are those of the last step.
        let solids: Vec<_> = queries
            .intersect_aabb_conservative(around)
            .map(|(_, collider)| (collider, collider.compute_aabb()))
            .collect();
        // Upright, and high enough above the floor to go over steps and up slopes.
        let lifted = STEP_UP.min(height * 0.25);
        let half = ((height - lifted) / 2.0 - radius).max(0.0);
        let body = Capsule::new_y(half, radius);
        let middle = lifted + half + radius;

        let mut found = Tile {
            starts: vec![0],
            floors: Vec::new(),
        };
        let mut floors = Vec::new();
        for z in 0..SIDE {
            for x in 0..SIDE {
                let at = self.middle(tile * SIDE + ivec2(x, z));
                floors.clear();
                for (collider, around) in &solids {
                    let is_above = around.mins.x <= at.x
                        && around.maxs.x >= at.x
                        && around.mins.z <= at.y
                        && around.maxs.z >= at.y;
                    if is_above {
                        surfaces(collider, around, at, &mut floors);
                    }
                }
                floors.sort_unstable_by(|a, b| b.total_cmp(a));
                floors.dedup_by(|a, b| (*a - *b).abs() < 0.02);
                let start = found.floors.len();
                for &floor in &floors {
                    let place = vec3(at.x, floor + middle, at.y);
                    let is_free = !solids.iter().any(|(collider, around)| {
                        let apart = around.mins.x > place.x + radius
                            || around.maxs.x < place.x - radius
                            || around.mins.z > place.z + radius
                            || around.maxs.z < place.z - radius
                            || around.mins.y > floor + height
                            || around.maxs.y < floor + lifted;
                        !apart && {
                            let own = Pose::from_translation(vector(place));
                            let hit = intersection_test(
                                collider.position(),
                                collider.shape(),
                                &own,
                                &body,
                            );
                            hit.is_ok_and(|hit| hit.intersecting)
                        }
                    });
                    if is_free && found.floors.len() - start < FLOORS {
                        found.floors.push(floor);
                    }
                }
                found.starts.push(found.floors.len() as u32);
            }
        }
        found
    }
}

/// Adds the heights at which a line down through something meets ground that isn't too steep.
fn surfaces(collider: &Collider, around: &Aabb, at: Vec2, floors: &mut Vec<f32>) {
    /// No more layers of one thing are looked at.
    const MOST: usize = 24;
    let (shape, pose) = (collider.shape(), collider.position());
    let mut top = around.maxs.y + 0.1;
    for _ in 0..MOST {
        let ray = Ray::new(Vector::new(at.x, top, at.y), Vector::new(0.0, -1.0, 0.0));
        let far = top - around.mins.y + 0.1;
        let Some(hit) = shape.cast_ray_and_get_normal(pose, &ray, far, false) else {
            return;
        };
        top -= hit.time_of_impact;
        // Triangles have two sides, and the line also meets the lower one of a ceiling.
        if hit.normal.y.abs() >= STEEPEST {
            floors.push(top);
        }
        if shape.is_convex() {
            return;
        }
        top -= 0.02;
    }
}

impl Search {
    fn new(size: Size, goal: Spot, aim: Spot) -> Self {
        let first = Reached {
            far: 0.0,
            next: goal,
            is_done: false,
        };
        Self {
            size,
            goal,
            reached: HashMap::from([(goal, first)]),
            open: BinaryHeap::from([Reverse((Far(0.0), goal))]),
            aim,
            used: 0,
        }
    }

    /// How far it is at least, in columns.
    fn guess(from: Spot, to: Spot) -> f32 {
        let way = (from.column() - to.column()).abs();
        let (long, short) = (way.max_element() as f32, way.min_element() as f32);
        long + short * (std::f32::consts::SQRT_2 - 1.0)
    }

    /// Goes on until the way from `start` is known. False if there is none.
    fn reach(&mut self, start: Spot, ground: &mut Ground, left: &mut u32) -> Result<bool, Unknown> {
        if self
            .reached
            .get(&start)
            .is_some_and(|reached| reached.is_done)
        {
            return Ok(true);
        }
        if self.aim != start {
            // What is done stays right, whomever the search is for.
            self.aim = start;
            let open = std::mem::take(&mut self.open).into_iter();
            let open = open.filter(|Reverse((_, spot))| !self.reached[spot].is_done);
            let open = open.map(|Reverse((_, spot))| spot).collect::<HashSet<_>>();
            self.open = open
                .into_iter()
                .map(|spot| {
                    Reverse((
                        Far(self.reached[&spot].far + Self::guess(spot, start)),
                        spot,
                    ))
                })
                .collect();
        }
        while let Some(&Reverse((_, spot))) = self.open.peek() {
            let own = self.reached[&spot];
            if own.is_done {
                self.open.pop();
                continue;
            }
            if self.reached.len() > MOST_SEARCHED {
                return Ok(false);
            }
            if *left == 0 {
                return Err(Unknown);
            }
            *left -= 1;
            // It stays in `open` if a tile around it isn't known yet.
            self.spread(spot, own.far, ground)?;
            self.reached
                .entry(spot)
                .and_modify(|own| own.is_done = true);
            if spot == start {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Looks from where one can get to a spot.
    fn spread(&mut self, spot: Spot, far: f32, ground: &mut Ground) -> Result<(), Unknown> {
        let height = ground.height(spot).ok_or(Unknown)?;
        let own = spot.column();
        let mut free = [false; 4];
        let sides = [ivec2(1, 0), ivec2(0, 1), ivec2(-1, 0), ivec2(0, -1)];
        let column = ground.size.column();
        for (side, free) in sides.into_iter().zip(&mut free) {
            let beside = ground.beside(height, own + side)?;
            if let Some((floor, _)) = beside {
                *free = true;
                self.add(own + side, floor, far + 1.0, spot);
            }
            // From a ledge. Nobody fits right below its edge, so that is a few columns away.
            let (climb, wide) = (ground.climb(1.0), ground.size.radius() / column);
            for away in 1..=wide.ceil() as i32 + 1 {
                let edge = own + side * away;
                let floors = ground.floors(edge)?.iter().enumerate();
                let ledge = floors.filter(|(_, other)| {
                    let higher = **other - height;
                    higher > climb && higher <= JUMP
                });
                let ledge = ledge
                    .map(|(floor, &other)| (floor as u8, other))
                    .next_back();
                let Some((floor, other)) = ledge else {
                    continue;
                };
                // The ledge doesn't go on above this spot, and has no railing.
                if ground.beside(other, own)?.is_none() && ground.is_open(edge, own, other) {
                    let down = (other - height + JUMP_COSTS) / column;
                    self.add(edge, floor, far + away as f32 + down, spot);
                }
                break;
            }
        }
        for (place, corner) in [ivec2(1, 1), ivec2(-1, 1), ivec2(-1, -1), ivec2(1, -1)]
            .into_iter()
            .enumerate()
        {
            if free[place]
                && free[(place + 1) % 4]
                && let Some((floor, _)) = ground.beside(height, own + corner)?
            {
                let far = far + std::f32::consts::SQRT_2;
                self.add(own + corner, floor, far, spot);
            }
        }
        Ok(())
    }

    fn add(&mut self, column: IVec2, floor: u8, far: f32, next: Spot) {
        let spot = Spot {
            x: column.x,
            z: column.y,
            floor,
        };
        let known = self.reached.get(&spot);
        if known.is_none_or(|known| !known.is_done && known.far > far) {
            let is_done = false;
            self.reached.insert(spot, Reached { far, next, is_done });
            let order = Far(far + Self::guess(spot, self.aim));
            self.open.push(Reverse((order, spot)));
        }
    }
}

#[cfg(test)]
mod tests {
    use rapier3d::prelude::{ColliderBuilder, RigidBodyBuilder};

    use super::*;

    fn world(boxes: &[(Vec3, Vec3)]) -> PhysicsWorld {
        let mut world = PhysicsWorld::new();
        for (at, size) in boxes {
            let body = RigidBodyBuilder::fixed().translation(vector(*at));
            let body = world.bodies.insert(body);
            let half = *size / 2.0;
            let collider = ColliderBuilder::cuboid(half.x, half.y, half.z);
            (world.colliders).insert_with_parent(collider, body, &mut world.bodies);
        }
        world.step();
        world
    }

    const FLOOR: (Vec3, Vec3) = (Vec3::new(0.0, -0.5, 0.0), Vec3::new(40.0, 1.0, 40.0));

    /// All places on the way, or nothing if there is none.
    fn way(world: &PhysicsWorld, size: Size, from: Vec3, to: Vec3) -> Option<Vec<Vec3>> {
        let mut routes = Routes::default();
        let (mut at, mut way) = (from, Vec::new());
        for _ in 0..500 {
            routes.step(world, &[], std::iter::empty());
            match routes.find(world, size, at, to) {
                Route::Next(next) => {
                    way.push(next);
                    at = next + Vec3::Y * 0.1;
                    if next == to {
                        return Some(way);
                    }
                }
                Route::Looking => {}
                Route::None => return None,
            }
        }
        panic!("it never arrives: {way:?}");
    }

    #[test]
    fn a_way_goes_around_walls_and_through_gaps() {
        let size = Size::new(0.3, 1.8);
        let (from, to) = (vec3(0.0, 0.9, -8.0), vec3(0.0, 0.9, 8.0));
        assert_eq!(way(&world(&[FLOOR]), size, from, to), Some(vec![to]));

        let wall = (vec3(0.0, 2.0, 0.0), vec3(12.0, 4.0, 0.5));
        let around = way(&world(&[FLOOR, wall]), size, from, to).unwrap();
        assert!(around.len() >= 2, "{around:?}");
        assert!(around.iter().any(|at| at.x.abs() > 6.2), "{around:?}");
        let mut long = around[0].distance(from);
        long += around
            .windows(2)
            .map(|two| two[0].distance(two[1]))
            .sum::<f32>();
        assert!(long < 21.5, "{long} {around:?}");

        // A door, which is too narrow for someone larger.
        let left = (vec3(-10.5, 2.0, 0.0), vec3(20.0, 4.0, 0.5));
        let right = (vec3(10.4, 2.0, 0.0), vec3(20.0, 4.0, 0.5));
        let door = world(&[FLOOR, left, right]);
        let through = way(&door, size, from, to).unwrap();
        assert!(through.iter().all(|at| at.x.abs() < 1.0), "{through:?}");
        assert_eq!(way(&door, Size::new(0.8, 1.8), from, to), None);
    }

    #[test]
    fn a_way_goes_up_stairs_and_under_bridges() {
        let size = Size::new(0.3, 1.8);
        let mut boxes = vec![FLOOR, (vec3(0.0, 2.9, 8.0), vec3(6.0, 0.2, 6.0))];
        // Ten steps of 0.3 m up to the side of a platform.
        boxes.extend((0..10).map(|step| {
            let high = (step + 1) as f32 * 0.3;
            let at = vec3(-6.8 + step as f32 * 0.4, high / 2.0, 8.0);
            (at, vec3(0.4, high, 1.5))
        }));
        let stairs = world(&boxes);
        let (from, above) = (vec3(0.0, 0.9, -8.0), vec3(0.0, 3.9, 8.0));
        let up = way(&stairs, size, from, above).unwrap();
        assert!(up.iter().any(|at| at.x < -5.0), "{up:?}");
        let below = vec3(0.0, 0.9, 8.0);
        assert_eq!(way(&stairs, size, from, below), Some(vec![below]));
        // Without the stairs nobody gets there, and too deep to jump is no way down.
        let platform = world(&boxes[..2]);
        assert_eq!(way(&platform, size, from, above), None);
        assert_eq!(way(&platform, size, above, from), None);
        let low = world(&[FLOOR, (vec3(0.0, 0.5, 8.0), vec3(6.0, 1.0, 6.0))]);
        let (on, off) = (vec3(0.0, 1.9, 8.0), vec3(0.0, 0.9, -8.0));
        assert!(way(&low, size, on, off).is_some());
        assert_eq!(way(&low, size, off, on), None);
        // Nobody jumps over a railing.
        let rails = [(0.0, 3.0), (0.0, -3.0), (3.0, 0.0), (-3.0, 0.0)].map(|(x, z): (f32, f32)| {
            let long = vec3(z.abs() * 2.0, 1.0, x.abs() * 2.0).max(Vec3::splat(0.05));
            (vec3(x, 1.5, 8.0 + z), long)
        });
        let mut boxes = vec![FLOOR, (vec3(0.0, 0.5, 8.0), vec3(6.0, 1.0, 6.0))];
        boxes.extend(rails);
        assert_eq!(way(&world(&boxes), size, on, off), None);
    }

    #[test]
    fn someone_locked_up_hides_no_way_from_others() {
        let floor = (vec3(0.0, -0.5, 0.0), vec3(300.0, 1.0, 300.0));
        let pen = [(0.0, 2.0), (0.0, -2.0), (2.0, 0.0), (-2.0, 0.0)].map(|(x, z): (f32, f32)| {
            let long = vec3(z.abs() * 2.0, 3.0, x.abs() * 2.0).max(Vec3::splat(0.3));
            (vec3(40.0 + x, 1.5, z), long)
        });
        let mut boxes = vec![floor, (vec3(-15.0, 1.5, 0.0), vec3(0.5, 3.0, 12.0))];
        boxes.extend(pen);
        let world = world(&boxes);
        let (size, goal) = (Size::new(0.3, 1.8), vec3(0.0, 0.9, 0.0));
        let mut routes = Routes::default();
        let mut ask = |from: Vec3, most: usize| {
            for _ in 0..most {
                routes.step(&world, &[], std::iter::empty());
                match routes.find(&world, size, from, goal) {
                    Route::Looking => {}
                    known => return known,
                }
            }
            Route::Looking
        };
        assert_eq!(ask(vec3(40.0, 0.9, 0.0), 2000), Route::None);
        let other = ask(vec3(-30.0, 0.9, 0.0), 100);
        assert!(matches!(other, Route::Next(_)), "{other:?}");
        assert_eq!(ask(vec3(40.0, 0.9, 0.0), 1), Route::None);
    }

    #[test]
    fn gates_that_shut_again_or_shrink_are_noticed() {
        let size = Size::new(0.3, 1.8);
        let (from, to) = (vec3(0.0, 0.9, -8.0), vec3(0.0, 0.9, 8.0));
        let mut world = world(&[FLOOR, (vec3(0.0, 2.0, 0.0), vec3(40.0, 4.0, 0.5))]);
        let gate = world.bodies.iter().nth(1).unwrap().0;
        let bodies = [Some(gate)];
        let mut routes = Routes::default();
        let mut ask = |world: &PhysicsWorld, steps: usize| {
            let mut last = Route::Looking;
            for _ in 0..steps {
                routes.step(world, &bodies, std::iter::empty());
                last = routes.find(world, size, from, to);
            }
            last
        };
        assert_eq!(ask(&world, 100), Route::None);
        // Up for a moment that is too short to rest, while someone looks at the ground.
        let body = &mut world.bodies[gate];
        body.set_translation(vector(vec3(0.0, 9.0, 0.0)), true);
        world.step();
        ask(&world, 12);
        let body = &mut world.bodies[gate];
        body.set_translation(vector(vec3(0.0, 2.0, 0.0)), true);
        world.step();
        assert_eq!(ask(&world, 200), Route::None);
        let collider = world.bodies[gate].colliders()[0];
        world.colliders[collider].set_shape(rapier3d::prelude::SharedShape::cuboid(0.1, 0.1, 0.1));
        world.step();
        assert!(matches!(ask(&world, 200), Route::Next(_)));
    }
}
