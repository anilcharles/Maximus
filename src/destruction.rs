//! Things that break while a scene plays: a hole in a wall, a corner that falls, a building that collapses.
//!
//! Breakable objects are cut into pieces before the game starts (fracture.rs). Those that stand still and touch
//! each other hold together as one building. A hit or an explosion breaks bonds around it. What hangs on
//! nothing falls as one part. After that, loads.rs finds out which of the other bonds carry too much now, and
//! those break too, until the rest stands. That happens beside the game, and its answer always counts the same
//! number of steps later, so that every computer gets the same result.
//!
//! Until something breaks, an object is drawn and hit as if it was not breakable.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    ops::Range,
    sync::Arc,
    thread::{self, JoinHandle},
};

use glam::{Mat3, Mat4, Quat, Vec3, vec3};
use rapier3d::{
    math::Pose,
    parry::{bounding_volume::BoundingVolume, query},
    prelude::{
        ColliderBuilder, ColliderHandle, ImpulseJointHandle, JointAxis, PhysicsWorld,
        RigidBodyBuilder, RigidBodyHandle, RigidBodyType, Rotation, SphericalJointBuilder, Vector,
    },
};

use crate::{
    breaking_sounds::{Kind as Noises, Noise},
    document::{Body, Document, Library, Object, Rubble, Shape},
    fracture::{At, Breaks, Cut, Patch, REACH, Substance},
    loads::{Bond, Loads, Question},
    particle_settings::{Kind, ParticleSettings, SharedSaid, Timing},
    physics::STEP,
    random::Random,
};

/// The answer about what carries too much counts after so many steps, and one more for so many pieces. Working it
/// out takes longer for a large building, and the game doesn't wait for it.
const LATER: u32 = 2;
const LATER_FOR: u32 = 400;
/// The colors of dust: of concrete, stone and glass, of brick, and of wood.
const DUSTS: [[f32; 3]; 3] = [[0.52, 0.49, 0.45], [0.46, 0.31, 0.25], [0.45, 0.36, 0.25]];
/// A check on a thread of its own, which gives back the loads and the joints that carry too much.
type Checking = JoinHandle<(Loads, Vec<u32>)>;
/// As long as nothing broke, there is no hurry: the first check takes longest.
const UNHURT: u32 = 20;
/// How much stronger parts of concrete are where one stands on the other. Columns have to outlast floors.
const STACKED: f32 = 2.8;
/// Something has to hit this fast to break others, in meters per second, and with this much energy, in joules.
const FAST: f32 = 1.2;
const ENERGY: f32 = 300.0;
/// What explodes when it is hit, does so from this speed on.
const FUSE: f32 = 4.0;
/// The most steel bars that hold on at the same time. Each is a joint.
const MOST_BARS: usize = 300;
/// A part that is this slow for so many steps stays where it is, until something happens near it.
const SLOW: f32 = 0.2;
const SLOW_STEPS: u32 = 75;
/// If a hit is this near, in meters, it can move again.
const NEAR: f32 = 3.0;
/// How many parts can be loose before those at rest have to be still sooner.
const MANY: usize = 1500;
/// Whatever falls this far is gone.
const LOWEST: f32 = -1000.0;
const GONE: u32 = u32::MAX;
/// What is heavier than this, in kilograms, never counts as rubble that can go.
const LARGE: f32 = 8000.0;
/// How many steps rubble takes to shrink away.
const SHRINKS: u32 = 45;
/// So many joules take one health from somebody who is hit.
const HURTS: f32 = 25.0;
/// Steps between two times that somebody is hurt.
const SPARED: u32 = 15;

/// What scripts are told.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Breakage {
    Broke(usize),
    /// Who was hit, for how much, and by which object.
    Hit(usize, f32, usize),
    /// The explosion of an object hurts who is near: which, where, how far it reaches and how much.
    Blast(usize, Vec3, f32, f32),
}

/// How far an explosion can reach, in meters.
pub const RADII: std::ops::RangeInclusive<f32> = 0.0..=50.0;

/// If it can break while a scene plays. What moves by its own rules can't.
pub fn can_break(object: &Object) -> bool {
    let has_inside = object.mesh.is_some()
        || matches!(
            object.shape,
            Shape::Cube | Shape::Sphere | Shape::Torus | Shape::Post | Shape::Rock | Shape::Model
        );
    has_inside
        && object.body != Body::None
        && object.animator.is_none()
        && object.attached.is_none()
}

fn vector(from: Vec3) -> Vector {
    Vector::from_array(from.to_array())
}

fn plain(from: Vector) -> Vec3 {
    Vec3::from_array(from.to_array())
}

fn turn_of(pose: &Pose) -> Quat {
    Quat::from_array(pose.rotation.to_array())
}

struct Piece {
    part: u32,
    /// Where it is in the building, which is where it was at the start.
    middle: Vec3,
    mass: f32,
    chunk: u32,
    collider: Option<ColliderHandle>,
    bonds: Vec<u32>,
}

/// An object that can break.
struct Part {
    object: usize,
    thing: u32,
    cut: Arc<Cut>,
    breaks: Breaks,
    pieces: Range<u32>,
    /// From its own space to that of the building.
    start: Pose,
    /// Nothing of it is missing, and all of it moves together.
    is_whole: bool,
    /// Scripts know that it broke or fell.
    is_told: bool,
    /// Others hit the object itself and not its pieces.
    has_own_collider: bool,
    /// A script moves it, or it is gone. Then it is like any other object.
    is_left: bool,
}

/// A building, or something loose.
struct Thing {
    pieces: Range<u32>,
    bonds: Range<u32>,
    /// What still stands of it. Nothing if it is loose.
    standing: Option<u32>,
    loads: Option<Loads>,
    job: Option<(u32, Checking)>,
    /// What lies on it or hangs from it, evened out, and what that was at the last answer.
    extra: BTreeMap<u32, Vec3>,
    known: BTreeMap<u32, Vec3>,
    /// Something changed since the last answer.
    has_changed: bool,
}

/// Pieces that move together, as one body.
struct Chunk {
    handle: RigidBodyHandle,
    thing: u32,
    pieces: Vec<u32>,
    /// Where it was before the last step.
    before: Pose,
    slow_steps: u32,
    is_resting: bool,
    /// The body belongs to an object, or to a building. Otherwise it goes with its last piece.
    is_lasting: bool,
    /// In which step it came to rest, and began to shrink.
    rests_since: u32,
    shrinks_since: Option<u32>,
    /// Where it lay before it was woken, until it moves away from there.
    lay: Option<([Vec3; 2], Vec3)>,
}

/// Steel bars that still hold two parts together after the concrete broke.
struct Bar {
    joint: ImpulseJointHandle,
    /// The force that tears it, in newtons.
    most: f32,
    pieces: [u32; 2],
    start: Rotation,
}

/// Something that explodes when it is hit.
struct Explosive {
    radius: f32,
    damage: f32,
    is_gone: bool,
}

#[derive(Default)]
pub struct Breaking {
    parts: Vec<Part>,
    of_object: HashMap<usize, u32>,
    things: Vec<Thing>,
    pieces: Vec<Piece>,
    bonds: Vec<Bond>,
    broken: Vec<bool>,
    chunks: Vec<Chunk>,
    of_body: HashMap<RigidBodyHandle, u32>,
    bars: Vec<Bar>,
    explosives: BTreeMap<usize, Explosive>,
    /// Explosions that are still to come in this step.
    waiting: VecDeque<(Vec3, f32)>,
    /// The explosives that go off in a moment, and in which step.
    fuses: Vec<(u32, usize)>,
    /// Where something broke or came to rest, for whoever looks for a way.
    changed: Vec<[Vec3; 2]>,
    /// Where something went away or began to fall, so that what lies there can't stay.
    gone_from: Vec<[Vec3; 2]>,
    /// The last clouds of dust: when, where and how large.
    puffs: VecDeque<(f32, Vec3, f32)>,
    /// What was heard a moment ago, with the step in which it was.
    noises: VecDeque<(u32, Noise)>,
    last_noise: u32,
    news: Vec<Breakage>,
    /// Something may have broken or fallen that scripts don't know about yet.
    has_news: bool,
    /// When somebody was hit last.
    hurt: HashMap<usize, u32>,
    rubble: Rubble,
    /// How fast everything was before the last step.
    speeds: HashMap<RigidBodyHandle, (Vector, Vector)>,
    random: Option<Random>,
    steps: u32,
    /// What the clouds of dust and the flashes know about when to come.
    pub dust: [SharedSaid; 3],
    pub flash: SharedSaid,
}

/// What a collider belongs to: the number of an object, and of a piece of it.
pub fn mark(object: usize, piece: Option<u32>) -> u128 {
    (object as u128 + 1) | (piece.map_or(0, |piece| u128::from(piece) + 1) << 64)
}

fn marked(mark: u128) -> Option<(usize, Option<u32>)> {
    let object = (mark as u64 as usize).checked_sub(1)?;
    Some((object, ((mark >> 64) as u32).checked_sub(1)))
}

/// How something breakable is drawn.
pub struct Look<'a> {
    pub cut: &'a Arc<Cut>,
    pub breaks: &'a Breaks,
    /// The number of its first piece.
    pub first: u32,
}

/// So small that nobody sees it. A size of 0 would be a matrix that nothing can undo.
const TINY: f32 = 1e-4;

fn tiny(place: Vec3) -> Mat4 {
    Mat4::from_scale_rotation_translation(Vec3::splat(TINY), Quat::IDENTITY, place)
}

/// A rectangle with this size in a direction, as a patch.
fn rectangle(middle: Vec3, normal: Vec3, size: Vec3) -> Patch {
    let size = size * (Vec3::ONE - normal.abs());
    let sides = size + normal.abs();
    let area = sides.element_product() * 0.85;
    let spread = Mat3::from_diagonal(size * size) * (area / 12.0);
    Patch {
        area,
        middle,
        normal,
        spread,
    }
}

/// The corners of the box around everything that belongs to a body.
fn box_of(world: &PhysicsWorld, handle: RigidBodyHandle) -> Option<[Vec3; 2]> {
    let own = world.bodies.get(handle)?.colliders().iter();
    let boxes = own.filter_map(|collider| Some(world.colliders.get(*collider)?.compute_aabb()));
    let boxes = boxes.map(|one| [plain(one.mins), plain(one.maxs)]);
    boxes.reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])
}

/// How many objects are one building with this one, without it. Found without playing.
pub fn building(document: &Document, library: &Library, index: usize) -> usize {
    let stands = |object: &Object| {
        object.body == Body::Fixed && !object.hidden && object.breaks.is_some() && can_break(object)
    };
    if !document.objects.get(index).is_some_and(stands) {
        return 0;
    }
    let all = document.objects.iter().enumerate();
    let all = all.filter(|(_, object)| stands(object));
    let all = all.filter_map(|(number, object)| {
        let cut = library.cut(object, &object.breaks?)?;
        let (place, turn) = (object.position, crate::document::turn_of(object.rotation));
        let boxes = cut.fragments.iter().map(|fragment| {
            let at = At {
                fragment,
                place,
                turn,
            };
            let [low, high] = at.corners();
            [low - REACH, high + REACH]
        });
        let boxes: Vec<[Vec3; 2]> = boxes.collect();
        let around = boxes.iter().fold([Vec3::MAX, Vec3::MIN], |around, one| {
            [around[0].min(one[0]), around[1].max(one[1])]
        });
        Some((number, place, turn, cut, boxes, around))
    });
    let all: Vec<_> = all.collect();
    let meets = |a: &[Vec3; 2], b: &[Vec3; 2]| a[0].cmple(b[1]).all() && b[0].cmple(a[1]).all();
    let touches = |a: usize, b: usize| {
        let (one, other) = (&all[a], &all[b]);
        let near = |(number, own): &(usize, &[Vec3; 2])| {
            let others = other.4.iter().enumerate();
            let mut others = others.filter(|(_, theirs)| meets(own, theirs));
            others.any(|(theirs, _)| {
                let a = At {
                    fragment: &one.3.fragments[*number],
                    place: one.1,
                    turn: one.2,
                };
                let b = At {
                    fragment: &other.3.fragments[theirs],
                    place: other.1,
                    turn: other.2,
                };
                a.touch(&b).is_some()
            })
        };
        meets(&one.5, &other.5) && one.4.iter().enumerate().any(|own| near(&own))
    };
    let Some(first) = all.iter().position(|one| one.0 == index) else {
        return 0;
    };
    let mut left: Vec<usize> = (0..all.len()).filter(|one| *one != first).collect();
    let mut line = vec![first];
    let mut count = 0;
    while let Some(own) = line.pop() {
        let found: Vec<usize> = left.extract_if(.., |other| touches(own, *other)).collect();
        count += found.len();
        line.extend(found);
    }
    count
}

impl Breaking {
    /// For a scene where nothing breaks, but something explodes.
    pub fn empty(rubble: Rubble) -> Self {
        Self {
            random: Some(Random::new(11)),
            rubble,
            ..Self::default()
        }
    }

    /// Nothing if nothing in the scene can break or explode. `bodies` are those of the objects.
    pub fn new(
        document: &Document,
        library: &Library,
        world: &mut PhysicsWorld,
        bodies: &[Option<RigidBodyHandle>],
    ) -> Option<Self> {
        let mut new = Self::empty(document.world.rubble);
        library.cuts.start();
        let mut standing = Vec::new();
        for (index, object) in document.objects.iter().enumerate() {
            let Some(handle) = bodies[index] else {
                continue;
            };
            if object.explodes > 0.0 && object.body != Body::None {
                let explosive = Explosive {
                    radius: object.explodes,
                    damage: object.explosion_damage,
                    is_gone: false,
                };
                new.explosives.insert(index, explosive);
            }
            let Some(breaks) = object.breaks.filter(|_| can_break(object)) else {
                continue;
            };
            let body = &world.bodies[handle];
            // What is hidden holds nothing up. Loose things are kept for their copies.
            if object.hidden && !body.is_dynamic() {
                continue;
            }
            if body.is_kinematic() {
                continue;
            }
            let Some(cut) = library.cut(object, &breaks) else {
                continue;
            };
            if body.is_dynamic() {
                new.add_loose(world, index, handle, cut, breaks, object.mass);
            } else {
                standing.push((index, *body.position(), cut, breaks));
            }
        }
        new.add_buildings(world, standing, document);
        (!new.parts.is_empty() || !new.explosives.is_empty()).then_some(new)
    }

    fn add_part(
        &mut self,
        object: usize,
        cut: &Arc<Cut>,
        breaks: Breaks,
        start: Pose,
        density: f32,
    ) -> u32 {
        let number = self.parts.len() as u32;
        let first = self.pieces.len() as u32;
        self.pieces
            .extend(cut.fragments.iter().map(|fragment| Piece {
                part: number,
                middle: plain(start * vector(fragment.middle)),
                mass: (fragment.volume * density).max(1e-3),
                chunk: GONE,
                collider: None,
                bonds: Vec::new(),
            }));
        self.parts.push(Part {
            object,
            thing: 0,
            cut: cut.clone(),
            breaks,
            pieces: first..self.pieces.len() as u32,
            start,
            is_whole: true,
            is_told: false,
            has_own_collider: true,
            is_left: false,
        });
        self.of_object.insert(object, number);
        number
    }

    /// The bonds inside of an object.
    fn inner_bonds(&self, part: u32) -> Vec<Bond> {
        let part = &self.parts[part as usize];
        let (first, breaks) = (part.pieces.start, part.breaks);
        let turn = Mat3::from_quat(turn_of(&part.start));
        let steel = breaks.substance == Substance::Concrete;
        let bonds = part.cut.bonds.iter().map(|(a, b, patch)| {
            let piece = |own: usize| {
                let number = first + own as u32;
                (number, self.pieces[number as usize].middle, breaks)
            };
            let patch = Patch {
                middle: plain(part.start * vector(patch.middle)),
                normal: turn * patch.normal,
                spread: turn * patch.spread * turn.transpose(),
                ..*patch
            };
            Bond::new([piece(*a), piece(*b)], false, &patch, 1.0, steel)
        });
        bonds.collect()
    }

    fn add_loose(
        &mut self,
        world: &PhysicsWorld,
        object: usize,
        handle: RigidBodyHandle,
        cut: Arc<Cut>,
        breaks: Breaks,
        mass: f32,
    ) {
        let density = mass / cut.volume().max(1e-6);
        let part = self.add_part(object, &cut, breaks, Pose::IDENTITY, density);
        let bonds = self.inner_bonds(part);
        let pieces = self.parts[part as usize].pieces.clone();
        let thing = self.add_thing(vec![part], pieces.clone(), bonds);
        let chunk = self.chunks.len() as u32;
        self.chunks.push(Chunk {
            handle,
            thing,
            pieces: pieces.clone().collect(),
            before: *world.bodies[handle].position(),
            slow_steps: 0,
            is_resting: false,
            is_lasting: true,
            rests_since: 0,
            shrinks_since: None,
            lay: None,
        });
        self.of_body.insert(handle, chunk);
        for piece in pieces {
            self.pieces[piece as usize].chunk = chunk;
        }
    }

    fn add_thing(&mut self, parts: Vec<u32>, pieces: Range<u32>, bonds: Vec<Bond>) -> u32 {
        let number = self.things.len() as u32;
        for part in parts {
            self.parts[part as usize].thing = number;
        }
        let first = self.bonds.len() as u32;
        for (bond, own) in (first..).zip(&bonds) {
            for piece in std::iter::once(own.a).chain(own.b) {
                self.pieces[piece as usize].bonds.push(bond);
            }
        }
        self.broken.extend(bonds.iter().map(|_| false));
        self.bonds.extend(bonds);
        self.things.push(Thing {
            pieces,
            bonds: first..self.bonds.len() as u32,
            standing: None,
            loads: None,
            job: None,
            extra: BTreeMap::new(),
            known: BTreeMap::new(),
            has_changed: false,
        });
        number
    }

    /// Everything that stands still, in groups that touch each other.
    fn add_buildings(
        &mut self,
        world: &mut PhysicsWorld,
        objects: Vec<(usize, Pose, Arc<Cut>, Breaks)>,
        document: &Document,
    ) {
        // Which objects touch, by the boxes around their pieces.
        struct Near {
            object: usize,
            fragment: usize,
            corners: [Vec3; 2],
        }
        let at = |object: usize, fragment: usize| {
            let (_, start, cut, _) = &objects[object];
            At {
                fragment: &cut.fragments[fragment],
                place: plain(start.translation),
                turn: turn_of(start),
            }
        };
        let mut all: Vec<Near> = Vec::new();
        for (object, (_, _, cut, _)) in objects.iter().enumerate() {
            all.extend((0..cut.fragments.len()).map(|fragment| {
                let [low, high] = at(object, fragment).corners();
                let corners = [low - REACH, high + REACH];
                Near {
                    object,
                    fragment,
                    corners,
                }
            }));
        }
        all.sort_by(|a, b| a.corners[0].x.total_cmp(&b.corners[0].x));
        let pairs = (0..all.len()).flat_map(|one| {
            let own = &all[one];
            let others = all[one + 1..].iter();
            let others = others.take_while(|other| other.corners[0].x <= own.corners[1].x);
            others.filter_map(move |other| {
                let is_near = own.object != other.object
                    && own.corners[0].cmple(other.corners[1]).all()
                    && other.corners[0].cmple(own.corners[1]).all();
                is_near.then_some((own, other))
            })
        });
        let pairs: Vec<_> = pairs.collect();
        let touches: Vec<_> = {
            let workers = thread::available_parallelism().map_or(4, |count| count.get());
            let share = pairs.len().div_ceil(workers).max(64);
            thread::scope(|scope| {
                let jobs = pairs.chunks(share).map(|pairs| {
                    scope.spawn(move || {
                        let touches = pairs.iter().filter_map(|(a, b)| {
                            let patch =
                                at(a.object, a.fragment).touch(&at(b.object, b.fragment))?;
                            Some(((a.object, a.fragment), (b.object, b.fragment), patch))
                        });
                        touches.collect::<Vec<_>>()
                    })
                });
                let jobs: Vec<_> = jobs.collect();
                let done = jobs.into_iter();
                done.flat_map(|job| job.join().expect("looking for what touches doesn't panic"))
                    .collect()
            })
        };
        // Objects that belong together.
        let mut roots: Vec<usize> = (0..objects.len()).collect();
        fn root(roots: &mut [usize], mut one: usize) -> usize {
            while roots[one] != one {
                roots[one] = roots[roots[one]];
                one = roots[one];
            }
            one
        }
        for ((a, _), (b, _), _) in &touches {
            let (a, b) = (root(&mut roots, *a), root(&mut roots, *b));
            roots[a.max(b)] = a.min(b);
        }
        let mut buildings: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for object in 0..objects.len() {
            buildings
                .entry(root(&mut roots, object))
                .or_default()
                .push(object);
        }
        let mut joints: HashMap<usize, Vec<_>> = HashMap::new();
        for touch in touches {
            joints
                .entry(root(&mut roots, touch.0.0))
                .or_default()
                .push(touch);
        }
        for (number, members) in buildings {
            let first = self.pieces.len() as u32;
            let mut parts = HashMap::new();
            for &member in &members {
                let (object, start, cut, breaks) = &objects[member];
                let density = breaks.substance.traits().density;
                parts.insert(
                    member,
                    self.add_part(*object, cut, *breaks, *start, density),
                );
            }
            let mut numbers: Vec<u32> = parts.values().copied().collect();
            numbers.sort_unstable();
            let mut bonds: Vec<Bond> = Vec::new();
            for &part in &numbers {
                bonds.extend(self.inner_bonds(part));
            }
            for ((a, one), (b, other), patch) in joints.remove(&number).unwrap_or_default() {
                let piece = |object: usize, fragment: usize| {
                    let part = &self.parts[parts[&object] as usize];
                    let number = part.pieces.start + fragment as u32;
                    (number, self.pieces[number as usize].middle, part.breaks)
                };
                let (a, b) = (piece(a, one), piece(b, other));
                let is_concrete = [a.2, b.2]
                    .iter()
                    .all(|one| one.substance == Substance::Concrete);
                let is_stacked = patch.normal.y.abs() > 0.6;
                let strength = match is_stacked {
                    true if is_concrete => STACKED,
                    true => 1.0,
                    false => a.2.joints.min(b.2.joints).max(1e-3),
                };
                let steel = is_concrete && is_stacked;
                bonds.push(Bond::new([a, b], false, &patch, strength, steel));
            }
            let pieces = first..self.pieces.len() as u32;
            bonds.extend(self.ground(world, document, pieces.clone(), &bonds));
            let thing = self.add_thing(numbers, pieces.clone(), bonds);
            let handle = world.bodies.insert(RigidBodyBuilder::fixed());
            let chunk = self.chunks.len() as u32;
            self.chunks.push(Chunk {
                handle,
                thing,
                pieces: pieces.clone().collect(),
                before: Pose::IDENTITY,
                slow_steps: 0,
                is_resting: false,
                is_lasting: true,
                rests_since: 0,
                shrinks_since: None,
                lay: None,
            });
            self.of_body.insert(handle, chunk);
            let own = pieces.clone().map(|piece| {
                let piece = &mut self.pieces[piece as usize];
                piece.chunk = chunk;
                (piece.middle, piece.mass)
            });
            let own: Vec<_> = own.collect();
            let range = self.things[thing as usize].bonds.clone();
            let shifted = self.bonds[range.start as usize..range.end as usize].iter();
            let shifted = shifted.map(|bond| {
                let mut bond = bond.clone();
                bond.a -= pieces.start;
                bond.b = bond.b.map(|b| b - pieces.start);
                bond
            });
            let loads = Loads::new(&own, Arc::new(shifted.collect()));
            let thing = &mut self.things[thing as usize];
            (thing.standing, thing.loads) = (Some(chunk), Some(loads));
            // How it stands at the start is worked out while the game begins.
            thing.has_changed = true;
        }
    }

    /// What holds a building: everything that stays where it is and doesn't break. Parts of it that hang on
    /// nothing stand on their lowest pieces.
    fn ground(
        &self,
        world: &PhysicsWorld,
        document: &Document,
        pieces: Range<u32>,
        bonds: &[Bond],
    ) -> Vec<Bond> {
        let holds = world.colliders.iter().filter(|(_, collider)| {
            let object = marked(collider.user_data).map(|(object, _)| object);
            let is_lamp = object
                .and_then(|object| document.objects.get(object))
                .is_some_and(|object| object.shape == Shape::Lamp);
            let is_breakable = object.is_some_and(|object| self.of_object.contains_key(&object));
            let body = collider.parent().map(|body| &world.bodies[body]);
            !collider.is_sensor()
                && !is_lamp
                && !is_breakable
                && body.is_some_and(|body| body.is_fixed() && body.is_enabled())
        });
        // Nothing has been stepped yet, so colliders don't know where they are.
        let holds = holds.filter_map(|(_, collider)| {
            let body = world.bodies[collider.parent()?].position();
            let own = collider
                .position_wrt_parent()
                .copied()
                .unwrap_or(Pose::IDENTITY);
            let place = body * own;
            let around = collider.shape().compute_aabb(&place).loosened(REACH);
            Some((collider.shape(), place, around))
        });
        let holds: Vec<_> = holds.collect();
        let mut found = Vec::new();
        let corners = |piece: u32| {
            let part = &self.parts[self.pieces[piece as usize].part as usize];
            At {
                fragment: &part.cut.fragments[(piece - part.pieces.start) as usize],
                place: plain(part.start.translation),
                turn: turn_of(&part.start),
            }
            .corners()
        };
        let mut hold = |piece: u32, way: Vec3| {
            let own = &self.pieces[piece as usize];
            let [low, high] = corners(piece);
            let end = (low + high) / 2.0 + way * (high - low) / 2.0;
            let patch = rectangle(end, way, high - low);
            let breaks = self.parts[own.part as usize].breaks;
            let same = (piece, own.middle, breaks);
            let steel = breaks.substance == Substance::Concrete;
            let strength = if steel { STACKED } else { 1.0 };
            found.push(Bond::new([same; 2], true, &patch, strength, steel));
        };
        let mut is_held = vec![false; pieces.len()];
        for piece in pieces.clone() {
            let own = &self.pieces[piece as usize];
            let part = &self.parts[own.part as usize];
            let shape = &part.cut.fragments[(piece - part.pieces.start) as usize].shape;
            let around = shape.compute_aabb(&part.start);
            for (other, place, box_around) in &holds {
                // The shape of a piece is a bit smaller than the piece.
                let far = REACH + around.half_extents().max_element() * 0.04;
                if !around.loosened(far).intersects(box_around) {
                    continue;
                }
                let distance = query::distance(&part.start, &**shape, place, *other);
                if distance.is_ok_and(|found| found.distance <= far) {
                    let near = other.project_point(place, vector(own.middle), true);
                    let way = plain(near.point) - own.middle;
                    let size = way.abs();
                    let way = match near.is_inside || size.y >= size.x.max(size.z) * 0.7 {
                        true if near.is_inside || way.y <= 0.0 => Vec3::NEG_Y,
                        true => Vec3::Y,
                        false if size.x > size.z => Vec3::X * way.x.signum(),
                        false => Vec3::Z * way.z.signum(),
                    };
                    hold(piece, way);
                    is_held[(piece - pieces.start) as usize] = true;
                    break;
                }
            }
        }
        // Parts of a model can hang in the air.
        let mut beside: HashMap<u32, Vec<u32>> = HashMap::new();
        for bond in bonds {
            if let Some(b) = bond.b {
                beside.entry(bond.a).or_default().push(b);
                beside.entry(b).or_default().push(bond.a);
            }
        }
        let mut seen = HashSet::new();
        for start in pieces.clone() {
            if !seen.insert(start) {
                continue;
            }
            let mut all = vec![start];
            let mut next = 0;
            while let Some(piece) = all.get(next).copied() {
                next += 1;
                for &other in beside.get(&piece).into_iter().flatten() {
                    if seen.insert(other) {
                        all.push(other);
                    }
                }
            }
            if !all
                .iter()
                .any(|piece| is_held[(piece - pieces.start) as usize])
            {
                let low = |piece: &u32| corners(*piece)[0].y;
                let lowest = all.iter().map(low).fold(f32::INFINITY, f32::min);
                for &piece in all.iter().filter(|piece| low(piece) < lowest + 0.1) {
                    hold(piece, Vec3::NEG_Y);
                }
            }
        }
        found
    }

    fn part_of(&self, object: usize) -> Option<&Part> {
        let part = &self.parts[*self.of_object.get(&object)? as usize];
        (!part.is_left).then_some(part)
    }

    /// What is drawn for an object that can break.
    pub fn look(&self, object: usize) -> Option<Look<'_>> {
        let part = self.part_of(object)?;
        Some(Look {
            cut: &part.cut,
            breaks: &part.breaks,
            first: part.pieces.start,
        })
    }

    fn chunk_pose(&self, world: &PhysicsWorld, chunk: u32, between: f32) -> Pose {
        let chunk = &self.chunks[chunk as usize];
        let now = world.bodies[chunk.handle].position();
        match between >= 1.0 || chunk.before == *now {
            true => *now,
            false => Pose::from_parts(
                chunk.before.translation.lerp(now.translation, between),
                chunk.before.rotation.slerp(now.rotation, between),
            ),
        }
    }

    /// Where a whole object is, at its size. `between` is which part of the last step has passed. Nothing if it
    /// is like any other object.
    pub fn object_place(
        &self,
        world: &PhysicsWorld,
        object: usize,
        scale: Vec3,
        between: f32,
    ) -> Option<Mat4> {
        let Some(part) = self.part_of(object) else {
            return self.is_gone(object).then(|| tiny(Vec3::ZERO));
        };
        if !part.is_whole {
            return Some(tiny(plain(part.start.translation)));
        }
        let chunk = self.pieces[part.pieces.start as usize].chunk;
        let place = self.chunk_pose(world, chunk, between) * part.start;
        Some(Mat4::from_scale_rotation_translation(
            scale,
            turn_of(&place),
            plain(place.translation),
        ))
    }

    /// The same for one of its pieces.
    pub fn piece_place(&self, world: &PhysicsWorld, piece: u32, between: f32) -> Mat4 {
        let own = &self.pieces[piece as usize];
        let part = &self.parts[own.part as usize];
        if part.is_whole || part.is_left || own.chunk == GONE {
            return tiny(own.middle);
        }
        let place = self.chunk_pose(world, own.chunk, between) * part.start;
        let (turn, place) = (turn_of(&place), plain(place.translation));
        let shown = Mat4::from_rotation_translation(turn, place - turn * part.cut.shift);
        let Some(since) = self.chunks[own.chunk as usize].shrinks_since else {
            return shown;
        };
        let size = 1.0 - ((self.steps - since) as f32 + between) / SHRINKS as f32;
        let middle = plain(self.chunk_pose(world, own.chunk, between) * vector(own.middle));
        Mat4::from_translation(middle)
            * Mat4::from_scale(Vec3::splat(size.max(TINY)))
            * Mat4::from_translation(-middle)
            * shown
    }

    /// Where an object is that stood still and broke or fell, for scripts.
    pub fn place_now(&self, world: &PhysicsWorld, object: usize) -> Option<(Vec3, Quat)> {
        let part = self.part_of(object)?;
        self.things[part.thing as usize].standing?;
        let mut pieces = part
            .pieces
            .clone()
            .map(|piece| &self.pieces[piece as usize]);
        let piece = pieces.find(|piece| piece.chunk != GONE)?;
        let place = self.chunk_pose(world, piece.chunk, 1.0);
        let turn = turn_of(&(place * part.start));
        let point = match part.is_whole {
            true => part.start.translation,
            false => vector(piece.middle),
        };
        Some((plain(place * point), turn))
    }

    /// The dust of what breaks in its colors, and the flashes of explosions, each with when it comes.
    pub fn clouds(&self) -> Vec<(Object, SharedSaid)> {
        let dust = DUSTS.iter().zip(&self.dust).map(|(color, said)| {
            let dust = Object {
                name: "Dust of what breaks".into(),
                color: *color,
                power: 0.35,
                reach: 3.0,
                particles: Some(ParticleSettings {
                    timing: Timing::Script,
                    burst: 22.0,
                    lifetime: 1.5,
                    spread: 1.0,
                    size: 1.5,
                    drag: 2.2,
                    swirl: 0.5,
                    weight: 0.03,
                    end_size: 2.4,
                    ..ParticleSettings::new(Kind::Smoke)
                }),
                ..Object::new(Shape::Smoke)
            };
            (dust, said.clone())
        });
        let flash = Object {
            name: "Flash of an explosion".into(),
            power: 1.0,
            reach: 1.5,
            particles: Some(ParticleSettings {
                timing: Timing::Script,
                burst: 60.0,
                lifetime: 0.6,
                spread: 1.0,
                size: 1.5,
                drag: 3.0,
                light: 400.0,
                ..ParticleSettings::new(Kind::Fire)
            }),
            ..Object::new(Shape::Fire)
        };
        dust.chain([(flash, self.flash.clone())]).collect()
    }

    /// What was heard in the last moments, the oldest first.
    pub fn noises(&self) -> impl Iterator<Item = &Noise> {
        self.noises.iter().map(|(_, noise)| noise)
    }

    /// What scripts don't know yet.
    pub fn take_news(&mut self) -> Vec<Breakage> {
        std::mem::take(&mut self.news)
    }

    /// How much of the building that it belongs to still stands, from 0 to 1. Something loose is there as a
    /// whole or not at all.
    pub fn standing(&self, object: usize) -> f32 {
        let Some(part) = self.part_of(object) else {
            return if self.is_gone(object) { 0.0 } else { 1.0 };
        };
        let thing = &self.things[part.thing as usize];
        match thing.standing {
            Some(chunk) => {
                self.chunks[chunk as usize].pieces.len() as f32 / thing.pieces.len().max(1) as f32
            }
            None => f32::from(u8::from(part.is_whole)),
        }
    }

    /// It came off a building, or a part of it did.
    fn has_fallen(&self, part: &Part) -> bool {
        let standing = self.things[part.thing as usize].standing;
        standing.is_some_and(|standing| {
            !part.is_whole || self.pieces[part.pieces.start as usize].chunk != standing
        })
    }

    fn tell(&mut self) {
        if !std::mem::take(&mut self.has_news) {
            return;
        }
        for number in 0..self.parts.len() {
            let part = &self.parts[number];
            if !part.is_told && !part.is_left && (!part.is_whole || self.has_fallen(part)) {
                self.news.push(Breakage::Broke(part.object));
                self.parts[number].is_told = true;
            }
        }
    }

    /// Something that is heard. Many at the same place and time sound like one.
    fn sounds(&mut self, kind: Noises, at: Vec3, loud: f32) {
        let loud = loud.min(1.0);
        let (apart, far) = match kind {
            Noises::Rumbles => (150, 40.0),
            Noises::Explosion => (2, 2.0),
            _ => (8, 7.0),
        };
        let now = self.steps;
        self.noises.retain(|(when, _)| now - when < 180);
        let mut known = self.noises.iter().rev();
        let is_heard = known.any(|(when, noise)| {
            noise.kind == kind
                && now - when < apart
                && noise.at.distance(at) < far
                && noise.loud >= loud * 0.5
        });
        if loud < 0.04 || is_heard || !self.rubble.sounds {
            return;
        }
        self.last_noise += 1;
        let (number, pitch) = (self.last_noise, 0.88 + 0.26 * self.chance());
        // Something large sounds deeper.
        let pitch = pitch * (1.15 - 0.3 * loud);
        let noise = Noise {
            number,
            kind,
            at,
            loud,
            pitch,
        };
        self.noises.push_back((now, noise));
    }

    /// If something of an object came off, or if it exploded.
    pub fn is_broken(&self, object: usize) -> bool {
        (self.part_of(object)).is_some_and(|part| !part.is_whole || self.has_fallen(part))
            || self.explosives.get(&object).is_some_and(|one| one.is_gone)
    }

    /// If it can explode, or did.
    pub fn is_explosive(&self, object: usize) -> bool {
        self.explosives.contains_key(&object)
    }

    fn is_gone(&self, object: usize) -> bool {
        self.explosives.get(&object).is_some_and(|one| one.is_gone)
    }

    /// The corners of boxes in which something broke or came to rest since the last call.
    pub fn take_changed(&mut self) -> Vec<[Vec3; 2]> {
        std::mem::take(&mut self.changed)
    }

    /// How many pieces there are, and how many of them no longer belong to what stands.
    pub fn count(&self) -> [usize; 2] {
        let standing: HashSet<u32> = self
            .things
            .iter()
            .filter_map(|thing| thing.standing)
            .collect();
        let pieces = self.things.iter().filter(|thing| thing.standing.is_some());
        let pieces = pieces.flat_map(|thing| thing.pieces.clone());
        let is_left = |piece: &u32| {
            let part = self.pieces[*piece as usize].part;
            self.parts[part as usize].is_left
        };
        let pieces: Vec<u32> = pieces.filter(|piece| !is_left(piece)).collect();
        let fallen = pieces.iter().filter(|piece| {
            let chunk = self.pieces[**piece as usize].chunk;
            !standing.contains(&chunk)
        });
        [pieces.len(), fallen.count()]
    }

    /// From now on a script moves it, so it is an object like any other, and what held on to it has to do
    /// without it. Nothing happens if it broke already.
    pub fn leave(&mut self, world: &mut PhysicsWorld, object: usize) {
        if self.part_of(object).is_some_and(|part| part.is_whole) {
            self.take_away(world, object);
        }
    }

    /// The object is gone or hidden, with all its pieces. Shown again, it is whole.
    pub fn take_away(&mut self, world: &mut PhysicsWorld, object: usize) {
        let Some(part) = self.part_of(object) else {
            return;
        };
        let (number, pieces) = (self.of_object[&object], part.pieces.clone());
        let mut touched: Vec<u32> = Vec::new();
        let chunk = self
            .chunks
            .get(self.pieces[pieces.start as usize].chunk as usize);
        let corners = world.colliders.iter().filter(|(_, collider)| {
            marked(collider.user_data).is_some_and(|(own, _)| own == object)
        });
        let corners = corners.map(|(_, collider)| collider.compute_aabb());
        let corners: Vec<_> = corners
            .map(|one| [plain(one.mins), plain(one.maxs)])
            .collect();
        if chunk.is_some() {
            self.gone_from.extend(corners);
        }
        for piece in pieces {
            touched.extend(self.take_piece(world, piece));
        }
        let part = &mut self.parts[number as usize];
        part.is_left = true;
        if !std::mem::replace(&mut part.has_own_collider, true) {
            let own = world.colliders.iter();
            let own =
                own.filter(|(_, collider)| marked(collider.user_data) == Some((object, None)));
            let own: Vec<ColliderHandle> = own.map(|(handle, _)| handle).collect();
            for handle in own {
                world.colliders[handle].set_enabled(true);
            }
        }
        touched.sort_unstable();
        touched.dedup();
        for chunk in touched {
            self.split(world, chunk, &[]);
        }
    }

    /// Takes a piece out of everything. Returns what it was part of.
    fn take_piece(&mut self, world: &mut PhysicsWorld, piece: u32) -> Option<u32> {
        let own = &mut self.pieces[piece as usize];
        let number = std::mem::replace(&mut own.chunk, GONE);
        if let Some(collider) = own.collider.take() {
            world.remove_collider(collider);
        }
        for &bond in &own.bonds {
            self.broken[bond as usize] = true;
        }
        let chunk = self.chunks.get_mut(number as usize)?;
        chunk.pieces.retain(|other| *other != piece);
        if chunk.pieces.is_empty() && !chunk.is_lasting {
            world.remove_body(chunk.handle);
            self.of_body.remove(&chunk.handle);
            return None;
        }
        Some(number)
    }

    /// It is shown again, so it can explode again.
    pub fn bring_back(&mut self, object: usize) {
        if let Some(explosive) = self.explosives.get_mut(&object) {
            explosive.is_gone = false;
        }
    }

    /// Another one of something loose, as new.
    pub fn copy(
        &mut self,
        world: &mut PhysicsWorld,
        from: usize,
        to: usize,
        handle: RigidBodyHandle,
    ) {
        self.of_object.remove(&to);
        self.explosives.remove(&to);
        if let Some(explosive) = self.explosives.get(&from) {
            let (radius, damage) = (explosive.radius, explosive.damage);
            let explosive = Explosive {
                radius,
                damage,
                is_gone: false,
            };
            self.explosives.insert(to, explosive);
        }
        let Some(part) = self
            .of_object
            .get(&from)
            .map(|part| &self.parts[*part as usize])
        else {
            return;
        };
        // One that stands still holds on to nothing, and no one waits until it does.
        if self.things[part.thing as usize].standing.is_none() && !part.is_left {
            let (cut, breaks) = (part.cut.clone(), part.breaks);
            let pieces = part.pieces.clone();
            let mass = pieces.map(|piece| self.pieces[piece as usize].mass).sum();
            self.add_loose(world, to, handle, cut, breaks, mass);
        }
    }

    /// Call before each step of the physics.
    pub fn start_step(&mut self, world: &PhysicsWorld) {
        for chunk in &mut self.chunks {
            if let Some(body) = world.bodies.get(chunk.handle) {
                chunk.before = *body.position();
            }
        }
        self.speeds.clear();
        let active = world.active_bodies();
        let active = active.map(|(handle, body)| (handle, (body.linvel(), body.angvel())));
        self.speeds.extend(active);
    }

    /// Call after it. `time` is that of the game.
    pub fn end_step(&mut self, world: &mut PhysicsWorld, time: f32) {
        self.steps += 1;
        let now = self.steps;
        let due = self.fuses.extract_if(.., |(when, _)| *when <= now);
        for (_, object) in due.collect::<Vec<_>>() {
            self.set_off(world, object);
        }
        if now == 1 {
            // How strong a building has to be to stand is found out while it is whole.
            self.check_loads(world, BTreeMap::new(), time);
        }
        let pushes = self.hit(world, time);
        self.tear_bars(world);
        while let Some((at, radius)) = self.waiting.pop_front() {
            self.blow_up(world, at, radius, time);
        }
        self.check_loads(world, pushes, time);
        self.rest(world);
        self.shrink(world);
        self.let_fall(world);
        self.tell();
    }

    /// The piece of an object that is nearest to a place.
    fn nearest_piece(&self, world: &PhysicsWorld, object: usize, at: Vec3) -> Option<u32> {
        let part = self.part_of(object)?;
        let chunk = self.pieces[part.pieces.start as usize].chunk;
        if chunk == GONE {
            return None;
        }
        let at = plain(
            self.chunk_pose(world, chunk, 1.0)
                .inverse_transform_point(vector(at)),
        );
        part.pieces.clone().min_by(|a, b| {
            let far = |piece: &u32| self.pieces[*piece as usize].middle.distance_squared(at);
            far(a).total_cmp(&far(b))
        })
    }

    /// What was hit hard breaks. Returns what lies on the buildings, with its weight.
    fn hit(&mut self, world: &mut PhysicsWorld, time: f32) -> BTreeMap<u32, Vec3> {
        struct Hit {
            sides: [Option<(usize, Option<u32>)>; 2],
            energy: f32,
            speed: f32,
            at: Vec3,
        }
        let mut hits = Vec::new();
        let mut hurts = Vec::new();
        let mut lying = Vec::new();
        let counts = |mark: Option<(usize, Option<u32>)>| {
            mark.is_some_and(|(object, _)| {
                self.of_object.contains_key(&object) || self.explosives.contains_key(&object)
            })
        };
        for pair in world.contact_pairs() {
            let colliders = [pair.collider1, pair.collider2];
            let colliders = colliders.map(|one| world.colliders.get(one));
            let [Some(one), Some(other)] = colliders else {
                continue;
            };
            let sides = [marked(one.user_data), marked(other.user_data)];
            if !pair.has_any_active_contact() || !sides.iter().any(|side| counts(*side)) {
                continue;
            }
            let impulse = pair.total_impulse();
            let size = impulse.length();
            if size < 0.5 {
                continue;
            }
            let manifolds = pair.solver_manifolds();
            let Some(manifold) = manifolds.iter().find(|one| !one.points.is_empty()) else {
                continue;
            };
            let point = manifold.points[0].local_p1;
            let point = manifold.subshape_pos1().map_or(point, |own| own * point);
            let at = *one.position() * point;
            let speed = |collider: &rapier3d::prelude::Collider| {
                let known = collider.parent().and_then(|body| {
                    let (along, turning) = self.speeds.get(&body)?;
                    let middle = world.bodies[body].center_of_mass();
                    Some(*along + turning.cross(at - middle))
                });
                known.unwrap_or(Vector::ZERO)
            };
            let speed = (speed(one) - speed(other)).dot(impulse / size).abs();
            let at = plain(at);
            for (side, collider, sign) in [(sides[0], one, -1.0), (sides[1], other, 1.0)] {
                let is_still = collider
                    .parent()
                    .is_some_and(|body| world.bodies[body].is_fixed());
                if let Some(side) = side.filter(|_| is_still && size > 1.0) {
                    lying.push((side, at, plain(impulse) * sign / STEP));
                }
            }
            if speed >= FAST {
                for (side, other, collider) in
                    [(sides[0], sides[1], other), (sides[1], sides[0], one)]
                {
                    // Who walks is hit by what flies, and not by what they walk against.
                    let (Some((who, _)), Some((by, _))) = (side, other) else {
                        continue;
                    };
                    let flies = (collider.parent())
                        .and_then(|body| self.speeds.get(&body))
                        .is_some_and(|(along, _)| along.length() > 2.5);
                    if flies && !self.of_object.contains_key(&who) {
                        hurts.push((who, 0.5 * size * speed / HURTS, by));
                    }
                }
                hits.push(Hit {
                    sides,
                    energy: 0.5 * size * speed,
                    speed,
                    at,
                });
            }
        }
        let mut pushes = BTreeMap::new();
        for ((object, piece), at, push) in lying {
            if let Some(piece) = piece.or_else(|| self.nearest_piece(world, object, at)) {
                *pushes.entry(piece).or_insert(Vec3::ZERO) += push;
            }
        }
        for (who, damage, by) in hurts {
            let now = self.steps;
            let is_spared = self.hurt.get(&who).is_some_and(|when| now - when < SPARED);
            if damage >= 3.0 && !is_spared {
                self.hurt.insert(who, now);
                self.news.push(Breakage::Hit(who, damage.round(), by));
            }
        }
        let mut cuts: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for hit in hits {
            if hit.energy > 1500.0 {
                self.sounds(Noises::Lands, hit.at, (hit.energy / 250_000.0).sqrt());
            }
            for (object, piece) in hit.sides.into_iter().flatten() {
                if hit.speed > FUSE {
                    self.set_off(world, object);
                }
                let mut left = hit.energy * 0.5;
                let Some(part) = self.part_of(object) else {
                    continue;
                };
                // A window takes less than a wall.
                let tough = part.breaks.substance.traits().tough * part.breaks.strength;
                if left < ENERGY.min(tough * 0.05) {
                    continue;
                }
                let piece = piece.or_else(|| self.nearest_piece(world, object, hit.at));
                let Some(first) = piece else {
                    continue;
                };
                let of = part.breaks.substance;
                self.puff(
                    time,
                    hit.at,
                    (hit.energy / 60_000.0).sqrt().min(hit.energy / 20_000.0),
                    of,
                );
                self.sounds(
                    Noises::Breaks(of),
                    hit.at,
                    (hit.energy / 30_000.0).sqrt().max(0.12),
                );
                // From the hit outwards, and not everything: that leaves larger parts whole.
                let mut seen = HashSet::from([first]);
                let mut line = VecDeque::from([first]);
                while let Some(piece) = line.pop_front() {
                    if seen.len() > 200 || left <= 0.0 {
                        break;
                    }
                    for place in 0..self.pieces[piece as usize].bonds.len() {
                        let number = self.pieces[piece as usize].bonds[place];
                        let bond = &self.bonds[number as usize];
                        let Some(other) = bond.b.filter(|_| !self.broken[number as usize]) else {
                            continue;
                        };
                        let other = if bond.a == piece { other } else { bond.a };
                        let cost = bond.tough;
                        if cost < left && self.chance() < 0.62 {
                            self.broken[number as usize] = true;
                            left -= cost;
                            let chunk = self.pieces[piece as usize].chunk;
                            cuts.entry(chunk).or_default().push(number);
                        }
                        if seen.insert(other) {
                            line.push_back(other);
                        }
                    }
                }
            }
        }
        for (chunk, cut) in cuts {
            self.wake_near_bonds(world, &cut);
            self.split(world, chunk, &cut);
        }
        pushes
    }

    fn chance(&mut self) -> f32 {
        self.random.as_mut().map_or(0.5, Random::unit)
    }

    /// A cloud of dust. 1 is a large one.
    fn puff(&mut self, time: f32, at: Vec3, size: f32, of: Substance) {
        // Glass has no dust worth seeing.
        if size < 0.05 || of == Substance::Glass {
            return;
        }
        let size = (0.4 + size).min(4.5);
        self.puffs.retain(|(when, ..)| time - when < 1.5);
        // Only so many clouds are seen at once, so the small ones of a collapse make room for the large ones.
        if self.puffs.len() > 24 && size < 0.5 + (self.puffs.len() - 24) as f32 * 0.06 {
            return;
        }
        // Clouds on top of each other look like one.
        let mut known = self.puffs.iter().rev();
        if known.any(|(when, place, large)| {
            time - when < 0.3 && *large >= size && place.distance(at) < size
        }) {
            return;
        }
        self.puffs.push_back((time, at, size));
        let place = Mat4::from_scale_rotation_translation(Vec3::splat(size), Quat::IDENTITY, at);
        let mut said = self.dust[match of {
            Substance::Brick => 1,
            Substance::Wood => 2,
            _ => 0,
        }]
        .write()
        .unwrap_or_else(|broken| broken.into_inner());
        said.burst(f64::from(time), place);
    }

    /// Lets an explosive go off in this step. False if it isn't one, or is gone.
    pub fn set_off(&mut self, world: &mut PhysicsWorld, object: usize) -> bool {
        let Some(radius) = self.explosives.get(&object).filter(|one| !one.is_gone) else {
            return false;
        };
        let (radius, damage) = (radius.radius, radius.damage);
        let pieces = self.part_of(object).map(|part| part.pieces.clone());
        let pieces = pieces.filter(|pieces| pieces.len() > 1);
        // The middle of what is left of it.
        let own = world.colliders.iter().filter(|(_, collider)| {
            marked(collider.user_data).is_some_and(|(own, _)| own == object)
                && collider.is_enabled()
        });
        let own = own.map(|(_, collider)| {
            let around = collider.shape().compute_aabb(collider.position());
            (plain(around.center()), collider.parent())
        });
        let own: Vec<_> = own.collect();
        if own.is_empty() {
            return false;
        }
        let at = own.iter().map(|(at, _)| *at).sum::<Vec3>() / own.len() as f32;
        if let Some(pieces) = pieces {
            // It bursts into its pieces.
            let mut cuts: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
            for piece in pieces {
                let own = &self.pieces[piece as usize];
                for &bond in own.bonds.iter().filter(|_| own.chunk != GONE) {
                    if !std::mem::replace(&mut self.broken[bond as usize], true) {
                        cuts.entry(own.chunk).or_default().push(bond);
                    }
                }
            }
            for (chunk, cut) in cuts {
                self.split(world, chunk, &cut);
            }
        } else {
            if self.part_of(object).is_some() {
                self.take_away(world, object);
            }
            for body in own.iter().filter_map(|(_, body)| *body) {
                world.bodies[body].set_enabled(false);
            }
        }
        if let Some(explosive) = self.explosives.get_mut(&object) {
            explosive.is_gone = true;
        }
        if self.part_of(object).is_none() {
            self.news.push(Breakage::Broke(object));
        }
        if damage > 0.0 {
            self.news.push(Breakage::Blast(object, at, radius, damage));
        }
        self.waiting.push_back((at, radius));
        true
    }

    /// An explosion, which breaks what is as near as `radius`. It counts at the end of the next step.
    pub fn explode(&mut self, at: Vec3, radius: f32) {
        // Scripts could ask for thousands.
        if self.waiting.len() < 64 && at.is_finite() && radius > 0.0 {
            self.waiting.push_back((at, radius.min(*RADII.end())));
        }
    }

    fn blow_up(&mut self, world: &mut PhysicsWorld, at: Vec3, radius: f32, time: f32) {
        // Everything in this ball is at least shaken. It breaks up to about half of it.
        let size = radius / 2.0;
        self.wake(world, at, radius + NEAR);
        let mut near: BTreeMap<u32, Vec<(u32, f32, Vec3)>> = BTreeMap::new();
        for (number, chunk) in self.chunks.iter().enumerate() {
            if chunk.pieces.is_empty() || !world.bodies[chunk.handle].is_enabled() {
                continue;
            }
            let place = world.bodies[chunk.handle].position();
            let local = plain(place.inverse_transform_point(vector(at)));
            for &piece in &chunk.pieces {
                let own = &self.pieces[piece as usize];
                // A large piece is as near as its surface.
                let wide = (own.mass / 2000.0).cbrt() * 0.4;
                let far = (own.middle.distance(local) - wide).max(0.0);
                if far < radius {
                    let middle = plain(*place * vector(own.middle));
                    near.entry(number as u32)
                        .or_default()
                        .push((piece, far, middle));
                }
            }
        }
        let others: Vec<usize> = (self.explosives.iter())
            .filter(|(_, explosive)| !explosive.is_gone)
            .map(|(object, _)| *object)
            .collect();
        // What broke, and where that was first.
        let mut broke: BTreeMap<Substance, Vec3> = BTreeMap::new();
        for (chunk, pieces) in near {
            let mut cut = Vec::new();
            for &(piece, far, middle) in &pieces {
                let part = &self.parts[self.pieces[piece as usize].part as usize];
                let of = part.breaks.substance;
                let strength = part.breaks.strength.sqrt() * of.withstands();
                for place in 0..self.pieces[piece as usize].bonds.len() {
                    let bond = self.pieces[piece as usize].bonds[place];
                    if !self.broken[bond as usize] && self.chance() < 1.6 - far * strength / size {
                        self.broken[bond as usize] = true;
                        cut.push(bond);
                        broke.entry(of).or_insert(middle);
                    }
                }
            }
            // What is right where it explodes turns into dust and crumbs.
            for &(piece, far, _) in &pieces {
                if far < size * 0.6 && self.chance() < 0.5 {
                    self.crush(world, piece);
                }
            }
            self.split(world, chunk, &cut);
            let mut counts: HashMap<u32, usize> = HashMap::new();
            for (piece, ..) in &pieces {
                *counts
                    .entry(self.pieces[*piece as usize].chunk)
                    .or_default() += 1;
            }
            for (piece, far, middle) in pieces {
                let own = &self.pieces[piece as usize];
                if own.chunk == GONE {
                    continue;
                }
                let body = &mut world.bodies[self.chunks[own.chunk as usize].handle];
                if !body.is_dynamic() {
                    continue;
                }
                let way = (middle - at).normalize_or_zero() + Vec3::Y * 0.3;
                let speed = 11.0 / (1.0 + own.mass / 500.0) / (counts[&own.chunk] as f32).sqrt();
                let push = way * (1.0 - far / radius) * speed * own.mass;
                body.apply_impulse_at_point(vector(push), vector(middle), true);
            }
        }
        // Everything else that is loose flies away too.
        let bodies: Vec<_> = (world.bodies.iter())
            .filter(|(handle, body)| body.is_dynamic() && !self.of_body.contains_key(handle))
            .map(|(handle, _)| handle)
            .collect();
        for handle in bodies {
            let body = &mut world.bodies[handle];
            let way = plain(body.center_of_mass()) - at;
            let far = way.length();
            if far < radius {
                let speed = 12.0 * (1.0 - far / radius) / (1.0 + body.mass() / 300.0);
                let push = (way.normalize_or_zero() + Vec3::Y * 0.3) * speed * body.mass();
                body.apply_impulse(vector(push), true);
            }
        }
        for object in others {
            let far = world.colliders.iter().filter(|(_, collider)| {
                marked(collider.user_data).is_some_and(|(own, _)| own == object)
            });
            let far = far.map(|(_, collider)| plain(collider.position().translation).distance(at));
            let far = far.fold(f32::INFINITY, f32::min);
            // One after the other, as it reaches them.
            if far < radius && !self.fuses.iter().any(|(_, known)| *known == object) {
                let later = 3.0 + 6.0 * far / radius + 4.0 * self.chance();
                self.fuses.push((self.steps + later as u32, object));
            }
        }
        self.puff(time, at, radius / 3.0, Substance::Concrete);
        for (of, place) in broke {
            self.puff(time, place, radius / 5.0, of);
            self.sounds(Noises::Breaks(of), place, 0.3 + radius / 12.0);
        }
        self.sounds(Noises::Explosion, at, 0.35 + radius / 10.0);
        let size = Vec3::splat(radius * 0.3);
        let place = Mat4::from_scale_rotation_translation(size, Quat::IDENTITY, at);
        let mut flash = self
            .flash
            .write()
            .unwrap_or_else(|broken| broken.into_inner());
        flash.burst(f64::from(time), place);
    }

    /// Nothing is left of a piece.
    fn crush(&mut self, world: &mut PhysicsWorld, piece: u32) {
        self.take_piece(world, piece);
        self.open(world, self.pieces[piece as usize].part);
    }

    /// From now on, an object is made of its pieces for all others that hit it.
    fn give_colliders(&mut self, world: &mut PhysicsWorld, part: u32) {
        let own = &mut self.parts[part as usize];
        if !std::mem::take(&mut own.has_own_collider) {
            return;
        }
        let object = own.object;
        let old = world.colliders.iter().filter(|(_, collider)| {
            marked(collider.user_data) == Some((object, None)) && collider.is_enabled()
        });
        let old: Vec<ColliderHandle> = old.map(|(handle, _)| handle).collect();
        // A script can look for it, so the body stays.
        for handle in old {
            world.colliders[handle].set_enabled(false);
        }
        let own = &self.parts[part as usize];
        for piece in own.pieces.clone() {
            let chunk = self.pieces[piece as usize].chunk;
            if chunk == GONE {
                continue;
            }
            let fragment = &own.cut.fragments[(piece - own.pieces.start) as usize];
            let collider = ColliderBuilder::new(fragment.shape.clone())
                .position(own.start)
                .mass(self.pieces[piece as usize].mass)
                .friction(0.75)
                .restitution(0.02)
                .user_data(mark(object, Some(piece)));
            let body = self.chunks[chunk as usize].handle;
            let handle = world.insert_collider(collider, Some(body));
            self.pieces[piece as usize].collider = Some(handle);
        }
    }

    /// An object is no longer whole, so its pieces are seen.
    fn open(&mut self, world: &mut PhysicsWorld, part: u32) {
        self.give_colliders(world, part);
        let own = &mut self.parts[part as usize];
        own.is_whole = false;
        self.has_news = true;
        let own = &self.parts[part as usize];
        let pieces = own.pieces.clone();
        let middles = pieces.map(|piece| self.pieces[piece as usize].middle);
        let corners = middles.fold([Vec3::MAX, Vec3::MIN], |[low, high], middle| {
            [low.min(middle), high.max(middle)]
        });
        self.changed.push(corners);
    }

    /// Makes bodies of their own of what no longer hangs together. `cut` are the bonds that just broke.
    fn split(&mut self, world: &mut PhysicsWorld, chunk: u32, cut: &[u32]) {
        if chunk == GONE {
            return;
        }
        let own = &self.chunks[chunk as usize];
        let thing = own.thing;
        let stands = self.things[thing as usize].standing == Some(chunk);
        self.things[thing as usize].has_changed |= stands;
        // What still hangs together, and if something holds it.
        let mut groups: Vec<(Vec<u32>, bool)> = Vec::new();
        let mut seen = HashSet::with_capacity(own.pieces.len());
        for &start in &own.pieces {
            if !seen.insert(start) {
                continue;
            }
            let (mut all, mut is_held, mut next) = (vec![start], false, 0);
            while let Some(piece) = all.get(next).copied() {
                next += 1;
                for &number in &self.pieces[piece as usize].bonds {
                    if self.broken[number as usize] {
                        continue;
                    }
                    let bond = &self.bonds[number as usize];
                    let Some(b) = bond.b else {
                        is_held = true;
                        continue;
                    };
                    let other = if bond.a == piece { b } else { bond.a };
                    if seen.insert(other) {
                        all.push(other);
                    }
                }
            }
            groups.push((all, is_held && stands));
        }
        let handle = own.handle;
        // The largest part of something loose stays the same body.
        let stays = match stands {
            true => None,
            false => {
                (0..groups.len()).max_by_key(|group| (groups[*group].0.len(), usize::MAX - group))
            }
        };
        let leaves = |(place, group): (usize, &(Vec<u32>, bool))| !group.1 && Some(place) != stays;
        let leaving = groups.iter().enumerate().filter(|one| leaves(*one));
        let leaving: Vec<Vec<u32>> = leaving.map(|(_, group)| group.0.clone()).collect();
        if leaving.is_empty() {
            return;
        }
        let old = &world.bodies[handle];
        let (place, middle) = (*old.position(), old.center_of_mass());
        let after = (old.linvel(), old.angvel());
        // What breaks something doesn't stop as if it had hit a wall.
        let before = self.speeds.get(&handle).copied().unwrap_or(after);
        let along = before.0 * 0.7 + after.0 * 0.3;
        let turning = before.1 * 0.7 + after.1 * 0.3;
        let mut opened = Vec::new();
        self.has_news = true;
        let weight = |group: &Vec<u32>| -> f32 {
            group
                .iter()
                .map(|piece| self.pieces[*piece as usize].mass)
                .sum()
        };
        let falls: f32 = leaving.iter().map(weight).sum();
        if stands && falls > LARGE {
            let first = self.pieces[leaving[0][0] as usize].middle;
            let at = plain(place * vector(first));
            self.sounds(Noises::Rumbles, at, (falls / 150_000.0).sqrt());
        }
        // What lay on it falls too.
        for group in &leaving {
            let middles = group.iter().map(|piece| {
                let piece = &self.pieces[*piece as usize];
                let size = (piece.mass / 1000.0).cbrt().max(0.3);
                (plain(place * vector(piece.middle)), size)
            });
            let corners = middles.fold([Vec3::MAX, Vec3::MIN], |[low, high], (at, size)| {
                [low.min(at - size), high.max(at + size)]
            });
            self.gone_from.push(corners);
            self.changed.push(corners);
        }
        for group in leaving {
            let body = RigidBodyBuilder::dynamic()
                .pose(place)
                .linear_damping(0.02)
                .angular_damping(0.15);
            let new = world.bodies.insert(body);
            let number = self.chunks.len() as u32;
            for &piece in &group {
                self.pieces[piece as usize].chunk = number;
            }
            let mut parts: Vec<u32> = (group.iter())
                .map(|piece| self.pieces[*piece as usize].part)
                .collect();
            parts.sort_unstable();
            parts.dedup();
            self.chunks.push(Chunk {
                handle: new,
                thing,
                pieces: group,
                before: place,
                slow_steps: 0,
                is_resting: false,
                is_lasting: false,
                rests_since: 0,
                shrinks_since: None,
                lay: None,
            });
            self.of_body.insert(new, number);
            opened.extend(parts);
        }
        let moved: Vec<u32> = (self.chunks[chunk as usize].pieces.iter())
            .filter(|piece| self.pieces[**piece as usize].chunk != chunk)
            .copied()
            .collect();
        let pieces = &self.pieces;
        let stays = |piece: &u32| pieces[*piece as usize].chunk == chunk;
        self.chunks[chunk as usize].pieces.retain(stays);
        opened.sort_unstable();
        opened.dedup();
        for part in opened {
            let pieces = self.parts[part as usize].pieces.clone();
            let first = self.pieces[pieces.start as usize].chunk;
            let mut pieces = pieces.map(|piece| self.pieces[piece as usize].chunk);
            match pieces.all(|chunk| chunk == first) {
                // It falls as it is.
                true => self.give_colliders(world, part),
                false => self.open(world, part),
            }
        }
        let first_new = self.chunks.len() as u32;
        let mut bodies: Vec<u32> = moved
            .iter()
            .map(|piece| self.pieces[*piece as usize].chunk)
            .collect();
        bodies.sort_unstable();
        bodies.dedup();
        for piece in moved {
            let own = &self.pieces[piece as usize];
            if let Some(collider) = own.collider {
                let body = self.chunks[own.chunk as usize].handle;
                world
                    .colliders
                    .set_parent(collider, Some(body), &mut world.bodies);
                let start = self.parts[own.part as usize].start;
                world.colliders[collider].set_position_wrt_parent(start);
            }
        }
        if !stands {
            bodies.push(chunk);
        }
        for number in bodies.into_iter().filter(|number| *number < first_new) {
            let handle = self.chunks[number as usize].handle;
            let body = &mut world.bodies[handle];
            body.recompute_mass_properties_from_colliders(&world.colliders);
            let arm = body.center_of_mass() - middle;
            if body.is_dynamic() {
                body.set_linvel(along + turning.cross(arm), true);
                body.set_angvel(turning, true);
            }
        }
        self.hang(world, cut);
    }

    /// Steel holds on where concrete broke.
    fn hang(&mut self, world: &mut PhysicsWorld, cut: &[u32]) {
        let mut counts: HashMap<[u32; 2], u32> = HashMap::new();
        for &number in cut {
            let bond = &self.bonds[number as usize];
            let Some(b) = bond.b.filter(|_| bond.steel) else {
                continue;
            };
            let chunks = [bond.a, b].map(|piece| self.pieces[piece as usize].chunk);
            if chunks[0] == chunks[1] || chunks.contains(&GONE) || self.bars.len() >= MOST_BARS {
                continue;
            }
            let count = counts.entry([chunks[0].min(chunks[1]), chunks[0].max(chunks[1])]);
            let count = count.or_default();
            *count += 1;
            if *count > 4 {
                continue;
            }
            // 0.4% of the concrete is steel, which takes 400 newtons for each square millimeter. Bending it takes
            // force too, so it is a hinge with friction.
            let most = bond.area * 0.004 * 4e8;
            let at = vector(bond.middle);
            let joint = SphericalJointBuilder::new()
                .local_anchor1(at)
                .local_anchor2(at)
                .contacts_enabled(false);
            let mut joint = joint.build();
            for axis in [JointAxis::AngX, JointAxis::AngY, JointAxis::AngZ] {
                joint.data.set_motor_velocity(axis, 0.0, 1e7);
                joint.data.set_motor_max_force(axis, most * 0.05);
            }
            let [one, other] = chunks.map(|chunk| self.chunks[chunk as usize].handle);
            let start = world.bodies[one].rotation().inverse() * *world.bodies[other].rotation();
            self.bars.push(Bar {
                joint: world.insert_impulse_joint(one, other, joint),
                most,
                pieces: [bond.a, b],
                start,
            });
        }
    }

    /// Steel that was pulled or bent too far lets go. What still hangs from a building pulls at it.
    fn tear_bars(&mut self, world: &mut PhysicsWorld) {
        let mut pulls = Vec::new();
        let bars = std::mem::take(&mut self.bars);
        let (pieces, chunks) = (&self.pieces, &self.chunks);
        let kept = bars.into_iter().filter(|bar| {
            let Some(joint) = world.impulse_joints.get(bar.joint) else {
                return false;
            };
            let force =
                vec3(joint.impulses[0], joint.impulses[1], joint.impulses[2]).length() / STEP;
            let bodies = [joint.body1(), joint.body2()];
            let [one, other] = bodies.map(|body| *world.bodies[body].rotation());
            let turned = bar.start.inverse() * (one.inverse() * other);
            let still_there = bar.pieces.iter().zip(bodies).all(|(piece, body)| {
                let chunk = pieces[*piece as usize].chunk;
                chunk != GONE && chunks[chunk as usize].handle == body
            });
            let rests = bodies.iter().all(|body| world.bodies[*body].is_fixed());
            if force > bar.most || turned.to_axis_angle().1.abs() > 1.25 || !still_there || rests {
                world.remove_impulse_joint(bar.joint);
                return false;
            }
            for (piece, body) in bar.pieces.iter().zip(bodies) {
                if world.bodies[body].is_fixed() {
                    pulls.push((*piece, Vec3::NEG_Y * force));
                }
            }
            true
        });
        self.bars = kept.collect();
        for (piece, pull) in pulls {
            self.push_on(piece, pull);
        }
    }

    fn push_on(&mut self, piece: u32, push: Vec3) {
        let part = self.pieces[piece as usize].part;
        let thing = &mut self.things[self.parts[part as usize].thing as usize];
        if thing.standing == Some(self.pieces[piece as usize].chunk) {
            *thing.extra.entry(piece).or_default() += push * 0.2;
        }
    }

    /// Asks what the buildings that changed can't carry any more, and breaks that once it is known.
    fn check_loads(&mut self, world: &mut PhysicsWorld, pushes: BTreeMap<u32, Vec3>, time: f32) {
        for (piece, push) in pushes {
            self.push_on(piece, push);
        }
        for number in 0..self.things.len() {
            let thing = &mut self.things[number];
            let Some(standing) = thing.standing else {
                continue;
            };
            if let Some((_, job)) = thing.job.take_if(|(when, _)| *when <= self.steps) {
                let (loads, over) = job.join().expect("working out loads doesn't panic");
                thing.loads = Some(loads);
                let first = thing.bonds.start;
                let over = over.into_iter().map(|bond| first + bond);
                let cut: Vec<u32> = over.filter(|bond| !self.broken[*bond as usize]).collect();
                if !cut.is_empty() {
                    thing.has_changed = true;
                    for &bond in &cut {
                        self.broken[bond as usize] = true;
                    }
                    // All along the crack.
                    let size = 0.1 + cut.len() as f32 / 40.0;
                    for &bond in cut.iter().step_by(cut.len().div_ceil(12)) {
                        let bond = &self.bonds[bond as usize];
                        let of = self.pieces[bond.a as usize].part;
                        let of = self.parts[of as usize].breaks.substance;
                        let middle = bond.middle;
                        self.puff(time, middle, size, of);
                        self.sounds(Noises::Breaks(of), middle, 0.15 + cut.len() as f32 / 60.0);
                    }
                    self.wake_near_bonds(world, &cut);
                    self.split(world, standing, &cut);
                }
            }
            let thing = &mut self.things[number];
            // What lies on it trembles, so it is evened out.
            thing.extra.values_mut().for_each(|push| *push *= 0.8);
            thing.extra.retain(|_, push| push.length() > 50.0);
            if thing.job.is_some() || thing.loads.is_none() {
                continue;
            }
            let own = self.chunks[standing as usize].pieces.iter();
            let weight: f32 = own
                .map(|piece| self.pieces[*piece as usize].mass * 9.81)
                .sum();
            let none = Vec3::ZERO;
            let more = thing.extra.iter();
            let more =
                more.map(|(piece, push)| push.distance(*thing.known.get(piece).unwrap_or(&none)));
            let less = thing
                .known
                .iter()
                .filter(|(piece, _)| !thing.extra.contains_key(piece));
            let changed: f32 = more.chain(less.map(|(_, push)| push.length())).sum();
            if !thing.has_changed && changed <= 0.03 * weight {
                continue;
            }
            thing.has_changed = false;
            thing.known.clone_from(&thing.extra);
            let pieces = thing.pieces.clone();
            let held = pieces
                .clone()
                .map(|piece| self.pieces[piece as usize].chunk == standing);
            let extra = pieces.map(|piece| thing.extra.get(&piece).copied().unwrap_or_default());
            let bonds = thing.bonds.start as usize..thing.bonds.end as usize;
            let question = Question {
                broken: self.broken[bonds].to_vec(),
                held: held.collect(),
                extra: extra.collect(),
            };
            let is_whole = !question.broken.contains(&true);
            if let Some(mut loads) = thing.loads.take() {
                let job = thread::spawn(move || {
                    let over = loads.answer(&question);
                    (loads, over)
                });
                let mut later =
                    LATER + self.chunks[standing as usize].pieces.len() as u32 / LATER_FOR;
                if is_whole {
                    later += UNHURT;
                }
                thing.job = Some((self.steps + later, job));
            }
        }
    }

    /// What lies still is no work for the physics any more. What fell out of the world is gone.
    fn rest(&mut self, world: &mut PhysicsWorld) {
        let loose =
            |chunk: &&mut Chunk| !chunk.is_resting && !chunk.is_lasting && !chunk.pieces.is_empty();
        let count = self.chunks.iter_mut().filter(loose).count();
        let hurry = if count > MANY { 3 } else { 1 };
        let mut lost = Vec::new();
        for chunk in self.chunks.iter_mut().filter(loose) {
            let Some(body) = world.bodies.get_mut(chunk.handle) else {
                continue;
            };
            if body.translation().y < LOWEST {
                lost.extend(chunk.pieces.iter().copied());
                continue;
            }
            // Once it moved away, what lay on it follows.
            if let Some((corners, _)) =
                (chunk.lay).take_if(|(_, at)| at.distance(plain(body.center_of_mass())) > 0.08)
            {
                self.gone_from.push(corners);
            }
            let is_slow = body.is_sleeping()
                || body.linvel().length() < SLOW && body.angvel().length() < 2.0 * SLOW;
            chunk.slow_steps = if is_slow { chunk.slow_steps + hurry } else { 0 };
            if chunk.slow_steps > SLOW_STEPS {
                (chunk.is_resting, chunk.rests_since) = (true, self.steps);
                body.set_body_type(RigidBodyType::Fixed, false);
                chunk.lay = None;
                let handle = chunk.handle;
                self.changed.extend(box_of(world, handle));
            }
        }
        for piece in lost {
            self.take_piece(world, piece);
        }
    }

    /// Lets the oldest rubble go when there is too much of it, or when its time is over.
    fn shrink(&mut self, world: &mut PhysicsWorld) {
        let Rubble { stays, most, .. } = self.rubble;
        let now = self.steps;
        // Nobody sees it a moment later.
        if now.is_multiple_of(10) {
            let small = |chunk: &Chunk| {
                let weight = |piece: &u32| self.pieces[*piece as usize].mass;
                chunk.is_resting
                    && !chunk.is_lasting
                    && chunk.shrinks_since.is_none()
                    && chunk.pieces.iter().map(weight).sum::<f32>() < LARGE
            };
            let chunks = self.chunks.iter().enumerate();
            let mut lie: Vec<_> = chunks
                .filter(|(_, chunk)| small(chunk))
                .map(|(number, chunk)| (chunk.rests_since, number, chunk.pieces.len()))
                .collect();
            lie.sort_unstable();
            let mut count: usize = lie.iter().map(|(.., pieces)| pieces).sum();
            for (since, number, pieces) in lie {
                let is_over = stays > 0.0 && (now - since) as f32 * STEP > stays;
                if !is_over && count as f32 <= most {
                    break;
                }
                count -= pieces;
                let chunk = &mut self.chunks[number];
                chunk.shrinks_since = Some(now);
                let corners = box_of(world, chunk.handle);
                self.changed.extend(corners);
                self.gone_from.extend(corners);
                if let Some(body) = world.bodies.get_mut(chunk.handle) {
                    body.set_enabled(false);
                }
            }
        }
        let gone = self.chunks.iter().filter(|chunk| {
            chunk
                .shrinks_since
                .is_some_and(|since| now - since >= SHRINKS)
        });
        let gone: Vec<u32> = gone
            .flat_map(|chunk| chunk.pieces.iter().copied())
            .collect();
        for piece in gone {
            self.take_piece(world, piece);
        }
    }

    fn wake_near_bonds(&mut self, world: &mut PhysicsWorld, cut: &[u32]) {
        let mut known = HashSet::new();
        for &bond in cut {
            let bond = &self.bonds[bond as usize];
            let chunk = self.pieces[bond.a as usize].chunk;
            if chunk == GONE {
                continue;
            }
            let at =
                world.bodies[self.chunks[chunk as usize].handle].position() * vector(bond.middle);
            let at = plain(at);
            if known.insert((at / NEAR).round().as_ivec3()) {
                self.wake(world, at, NEAR);
            }
        }
    }

    /// Wakes what lay on something that is gone.
    fn let_fall(&mut self, world: &mut PhysicsWorld) {
        let gone = std::mem::take(&mut self.gone_from);
        if gone.is_empty() {
            return;
        }
        let meets = |corners: [Vec3; 2]| {
            gone.iter().any(|[low, high]| {
                corners[0].cmple(*high + 0.15).all() && corners[1].cmpge(*low - 0.15).all()
            })
        };
        let lies = |chunk: &&mut Chunk| chunk.is_resting && chunk.shrinks_since.is_none();
        for chunk in self.chunks.iter_mut().filter(lies) {
            let Some(corners) = box_of(world, chunk.handle).filter(|corners| meets(*corners))
            else {
                continue;
            };
            let body = &mut world.bodies[chunk.handle];
            body.set_body_type(RigidBodyType::Dynamic, true);
            chunk.lay = Some((corners, plain(body.center_of_mass())));
            (chunk.is_resting, chunk.slow_steps) = (false, 0);
        }
        // Crates and the like.
        let sleeping = world
            .bodies
            .iter()
            .filter(|(_, body)| body.is_dynamic() && body.is_sleeping());
        let sleeping: Vec<_> = sleeping.map(|(handle, _)| handle).collect();
        for handle in sleeping {
            if box_of(world, handle).is_some_and(meets) {
                world.bodies[handle].wake_up(true);
            }
        }
    }

    /// Lets rubble move again that is as near as `far`.
    pub fn wake(&mut self, world: &mut PhysicsWorld, at: Vec3, far: f32) {
        let lies = |chunk: &&mut Chunk| chunk.is_resting && chunk.shrinks_since.is_none();
        for chunk in self.chunks.iter_mut().filter(lies) {
            let body = &world.bodies[chunk.handle];
            let size = (body.mass() / 2000.0).max(0.0).cbrt();
            if plain(body.center_of_mass()).distance(at) < far + size {
                let middle = plain(body.center_of_mass());
                let corners = box_of(world, chunk.handle);
                chunk.lay = corners.map(|corners| (corners, middle));
                let body = &mut world.bodies[chunk.handle];
                body.set_body_type(RigidBodyType::Dynamic, true);
                (chunk.is_resting, chunk.slow_steps) = (false, 0);
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::physics::Physics;

    /// A house of concrete columns and floors with brick walls in between. Returns it and its columns.
    pub fn house(storeys: usize, bays: [usize; 2]) -> Document {
        let (wide, deep, high) = (4.0, 4.5, 3.2);
        let mut document = Document::default();
        document.objects.clear();
        let mut add = |name: String, at: Vec3, size: Vec3, substance: Option<Substance>| {
            document.objects.push(Object {
                name,
                position: at,
                scale: size,
                breaks: substance.map(|substance| Breaks {
                    substance,
                    ..Breaks::default()
                }),
                ..Object::new(Shape::Cube)
            });
        };
        add(
            "Ground".into(),
            Vec3::NEG_Y * 0.5,
            vec3(200.0, 1.0, 200.0),
            None,
        );
        let (x, z) = (|x: usize| x as f32 * wide, |z: usize| z as f32 * deep);
        for storey in 0..storeys {
            let low = storey as f32 * high;
            let tall = high - 0.25;
            for (i, k) in (0..=bays[0]).flat_map(|i| (0..=bays[1]).map(move |k| (i, k))) {
                let at = vec3(x(i), low + tall / 2.0, z(k));
                let name = format!("Column {storey} {i} {k}");
                add(name, at, vec3(0.4, tall, 0.4), Some(Substance::Concrete));
            }
            for (i, k) in (0..bays[0]).flat_map(|i| (0..bays[1]).map(move |k| (i, k))) {
                let at = vec3(x(i) + wide / 2.0, low + high - 0.125, z(k) + deep / 2.0);
                let name = format!("Floor {storey} {i} {k}");
                add(name, at, vec3(wide, 0.25, deep), Some(Substance::Concrete));
            }
            for i in 0..bays[0] {
                for k in [0, bays[1]] {
                    let at = vec3(x(i) + wide / 2.0, low + tall / 2.0, z(k));
                    let name = format!("Wall {storey} {i} {k}");
                    add(
                        name,
                        at,
                        vec3(wide - 0.4, tall, 0.2),
                        Some(Substance::Brick),
                    );
                }
            }
            for k in 0..bays[1] {
                for i in [0, bays[0]] {
                    let at = vec3(x(i), low + tall / 2.0, z(k) + deep / 2.0);
                    let name = format!("Side {storey} {i} {k}");
                    add(
                        name,
                        at,
                        vec3(0.2, tall, deep - 0.4),
                        Some(Substance::Brick),
                    );
                }
            }
        }
        document
    }

    fn fallen(physics: &Physics) -> [usize; 2] {
        physics.breaking().unwrap().count()
    }

    fn start(document: &Document) -> Physics {
        Physics::new(document, &Library::new()).unwrap()
    }

    #[test]
    fn a_house_stands_until_it_is_hit_and_falls_without_its_columns() {
        let document = house(1, [2, 1]);
        let mut physics = start(&document);
        physics.advance(1.0);
        let [all, gone] = fallen(&physics);
        assert!(all > 150 && gone == 0, "{gone} of {all} fell by themselves");
        // A hole next to a column.
        physics.explode(vec3(4.0, 1.4, 4.5), 3.0);
        physics.advance(2.5);
        let [_, hole] = fallen(&physics);
        assert!(hole > 2 && hole < all / 3, "{hole} of {all}");
        let broken: Vec<_> = (0..document.objects.len())
            .filter(|index| physics.is_broken(*index))
            .collect();
        assert!(!broken.is_empty() && !broken.contains(&0));
        let whole = document
            .objects
            .iter()
            .position(|one| one.name == "Column 0 0 0");
        assert!(!physics.is_broken(whole.unwrap()));
        for x in 0..3 {
            physics.explode(vec3(x as f32 * 4.0, 1.4, 2.25), 9.0);
        }
        physics.advance(6.0);
        let [_, gone] = fallen(&physics);
        assert!(gone > all * 9 / 10, "{gone} of {all}");
        // What fell lies on the ground, and is no work any more.
        let breaking = physics.breaking().unwrap();
        for piece in &breaking.pieces {
            if let Some(chunk) = breaking.chunks.get(piece.chunk as usize) {
                let at = physics.places(&[chunk.handle])[0];
                let middle = at.0 + at.1 * piece.middle;
                assert!(middle.y > -0.1 && middle.y < 4.0, "{middle}");
            }
        }
    }

    #[test]
    fn the_same_happens_every_time() {
        let document = house(1, [1, 1]);
        let places = || {
            let mut physics = start(&document);
            physics.advance(0.5);
            physics.explode(vec3(0.0, 1.0, 0.0), 6.0);
            physics.advance(2.0);
            let breaking = physics.breaking().unwrap();
            let handles: Vec<_> = breaking.chunks.iter().map(|chunk| chunk.handle).collect();
            physics.places(&handles)
        };
        assert_eq!(places(), places());
    }

    #[test]
    fn loose_things_break_when_they_hit_hard_and_scripts_still_find_them() {
        let vase = |name: &str, high: f32| Object {
            name: name.into(),
            position: vec3(high, high, 0.0),
            body: Body::Moving,
            mass: 20.0,
            breaks: Some(Breaks {
                substance: Substance::Glass,
                ..Breaks::default()
            }),
            ..Object::new(Shape::Cube)
        };
        let mut document = Document::default();
        document.objects = vec![
            Object {
                scale: Vec3::splat(40.0),
                ..Object::new(Shape::Plane)
            },
            vase("Low", 0.52),
            vase("High", 9.0),
        ];
        let mut physics = start(&document);
        physics.advance(0.2);
        // A copy is whole, and breaks like the one it is from.
        physics.copy(2, 3);
        physics.advance(3.0);
        assert!(!physics.is_broken(1) && physics.is_broken(2) && physics.is_broken(3));
        assert!(physics.place_now(2).unwrap().0.y < 1.5);
        let look = physics.breaking().unwrap().look(2).unwrap();
        let first = look.first;
        let size = |physics: &Physics, piece| {
            let world = physics.placed_piece(piece).unwrap();
            world.start
        };
        assert!(size(&physics, first).is_finite());
        physics.set_hidden(2, true);
        assert!(physics.breaking().unwrap().look(2).is_none());
        physics.remove(3);
        physics.advance(3.5);
        // Shown again, it is whole.
        physics.set_hidden(2, false);
        assert!(!physics.is_broken(2));
    }

    #[test]
    fn nothing_breaks_by_itself_in_the_example() {
        let text = include_str!("../docs/demolition.json");
        let document = Document::parse(text).unwrap();
        let mut physics = start(&document);
        physics.advance(0.6);
        assert!((0..document.objects.len()).all(|index| !physics.is_broken(index)));
        assert_eq!(fallen(&physics)[1], 0);
    }

    #[test]
    fn explosives_set_each_other_off() {
        let barrel = |x: f32| Object {
            position: vec3(x, 0.5, 0.0),
            body: Body::Moving,
            mass: 50.0,
            explodes: 4.0,
            ..Object::new(Shape::Cube)
        };
        let mut document = Document::default();
        let ground = Object {
            scale: Vec3::splat(80.0),
            ..Object::new(Shape::Plane)
        };
        document.objects = vec![ground, barrel(0.0), barrel(3.0), barrel(6.0), barrel(20.0)];
        let mut physics = start(&document);
        physics.advance(1.0);
        assert!((1..5).all(|index| !physics.is_broken(index)));
        assert!(physics.set_off(1));
        physics.advance(2.0);
        let gone = [1, 2, 3, 4].map(|index| physics.is_broken(index));
        assert_eq!(gone, [true, true, true, false]);
        assert!(!physics.set_off(1));
        let blasts = physics.take_news().into_iter();
        let blasts = blasts.filter(|one| matches!(one, Breakage::Blast(..)));
        assert_eq!(blasts.count(), 3);
        // Shown again, it is as new.
        physics.set_hidden(1, true);
        physics.set_hidden(1, false);
        physics.advance(2.1);
        assert!(!physics.is_broken(1) && physics.set_off(1));
    }

    #[test]
    fn a_collapse_is_heard_and_told_and_its_rubble_goes_away() {
        let mut document = house(1, [1, 1]);
        document.world.rubble.stays = 1.0;
        let roof = document
            .objects
            .iter()
            .position(|one| one.name.starts_with("Floor"));
        let roof = roof.unwrap();
        let others = building(&document, &Library::new(), roof);
        assert_eq!(others, document.objects.len() - 2);
        assert_eq!(building(&document, &Library::new(), 0), 0);
        let mut physics = start(&document);
        physics.advance(0.5);
        assert!(physics.take_news().is_empty() && physics.standing(roof) == 1.0);
        assert_eq!(physics.breaking().unwrap().noises().count(), 0);
        for x in [0.0, 4.0] {
            physics.explode(vec3(x, 1.4, 2.25), 8.0);
        }
        physics.advance(1.0);
        let kinds: Vec<_> = (physics.breaking().unwrap().noises())
            .map(|noise| noise.kind)
            .collect();
        assert!(kinds.contains(&Noises::Explosion) && kinds.contains(&Noises::Rumbles));
        assert!(
            kinds.contains(&Noises::Breaks(Substance::Concrete)),
            "{kinds:?}"
        );
        assert!(kinds.len() < 60, "{}", kinds.len());
        let news = physics.take_news();
        let told = news.iter().filter(|one| **one == Breakage::Broke(roof));
        assert_eq!(told.count(), 1);
        assert!(physics.is_broken(roof) && physics.standing(roof) < 0.3);
        let left = |physics: &Physics| {
            let pieces = physics.breaking().unwrap().pieces.iter();
            pieces.filter(|piece| piece.chunk != GONE).count()
        };
        let before = left(&physics);
        physics.advance(9.0);
        assert!(
            left(&physics) < before / 3,
            "{} of {before}",
            left(&physics)
        );
    }

    #[test]
    fn nothing_stays_in_the_air_when_what_it_lay_on_goes() {
        let mut document = Document::default();
        let ground = Object {
            scale: Vec3::splat(80.0),
            ..Object::new(Shape::Plane)
        };
        let stone = |name: &str, y: f32, size: Vec3| Object {
            name: name.into(),
            position: vec3(0.0, y, 0.0),
            scale: size,
            body: Body::Moving,
            mass: 1000.0,
            breaks: Some(Breaks::default()),
            ..Object::new(Shape::Cube)
        };
        let low = stone("Low", 0.5, vec3(2.0, 1.0, 2.0));
        document.objects = vec![ground, low, stone("High", 1.2, vec3(1.0, 0.4, 1.0))];
        let mut physics = start(&document);
        physics.advance(4.0);
        // As if it was rubble that came to rest.
        physics.breaking_mut().unwrap().chunks[1].is_lasting = false;
        physics.advance(8.0);
        let high = |physics: &Physics| physics.place_now(2).unwrap().0.y;
        assert!((high(&physics) - 1.2).abs() < 0.1, "{}", high(&physics));
        assert!(physics.breaking().unwrap().chunks[1].is_resting);
        physics.set_hidden(1, true);
        physics.advance(11.0);
        assert!(high(&physics) < 0.4, "{}", high(&physics));
    }

    #[test]
    fn a_building_that_is_hit_at_once_falls_too() {
        let document = house(1, [1, 1]);
        let mut physics = start(&document);
        for x in [0.0, 4.0] {
            physics.explode(vec3(x, 1.4, 2.25), 7.0);
        }
        physics.advance(4.0);
        let [all, gone] = fallen(&physics);
        assert!(gone > all / 2, "{gone} of {all}");
    }

    #[test]
    fn what_a_script_moves_leaves_the_building() {
        let document = house(1, [1, 1]);
        let mut physics = start(&document);
        physics.advance(0.2);
        let wall = document
            .objects
            .iter()
            .position(|one| one.name == "Wall 0 0 0");
        let wall = wall.unwrap();
        physics.put(wall, (vec3(0.0, 30.0, 0.0), Quat::IDENTITY));
        physics.advance(1.0);
        assert!(physics.breaking().unwrap().look(wall).is_none());
        assert!((physics.place_now(wall).unwrap().0.y - 30.0).abs() < 1e-3);
        assert_eq!(fallen(&physics)[1], 0);
    }

    #[test]
    fn pieces_are_in_the_scene_from_the_start_and_seen_once_it_broke() {
        let document = house(1, [1, 1]);
        let library = Library::new();
        let mut physics = Physics::new(&document, &library).unwrap();
        let moves = crate::animation::Moves::Game;
        let mut scene = library.scene_in_play(&document, moves, Some(&physics), None);
        let meshes = scene.meshes.len();
        let seen = |scene: &crate::scene::Scene, time: f32| {
            let size = |object: &crate::scene::Object| object.transform_at(time).x_axis.length();
            scene
                .objects
                .iter()
                .filter(|object| size(object) > 0.01)
                .count()
        };
        physics.advance(0.5);
        physics.place(&mut scene, 0.5);
        assert_eq!(seen(&scene, 0.5), document.objects.len());
        physics.explode(vec3(0.0, 1.0, 0.0), 6.0);
        physics.advance(1.0);
        physics.place(&mut scene, 1.0);
        assert!(seen(&scene, 1.0) > document.objects.len() + 20);
        assert_eq!(scene.meshes.len(), meshes);
        assert_eq!(scene.emitters.len(), 4);
    }
}
