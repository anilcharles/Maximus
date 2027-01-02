//! Objects that fall and collide while a scene plays, with the library Rapier.

use std::{
    collections::{BTreeMap, HashMap},
    f32::consts::TAU,
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use glam::{Mat4, Quat, Vec3, vec3};
use rapier3d::{
    control::{
        CharacterAutostep, CharacterLength, EffectiveCharacterMovement,
        KinematicCharacterController,
    },
    parry::{
        query::ShapeCastOptions,
        shape::{self, ConvexPolyhedron, TriMesh},
    },
    prelude::{
        ActiveCollisionTypes, CoefficientCombineRule, Collider, ColliderBuilder, Group,
        InteractionGroups, InteractionTestMode, PhysicsWorld, Pose, QueryFilter, QueryPipeline,
        Ray, RigidBodyBuilder, RigidBodyHandle, RigidBodySet, RigidBodyType, Rotation, SharedShape,
        Vector,
    },
};

use crate::{
    animation::{Animated, Moves, Property},
    destruction::{self, Breakage, Breaking},
    document::{Body, Document, Library, Object, Rubble, Shape},
    game::Game,
    limbs::Limbs,
    ragdoll::{LIMBS, Ragdoll},
    routes::{Route, Routes, Size},
    scene::{Motion, Placed, Scene},
    solid::SharedSolid,
    sound_walls::{Piece, Solids},
    surfaces::SoundsLike,
    terrain::SharedTerrain,
};

/// Steps are always this long, so that a slow computer gets the same result as a fast one.
pub const STEP: f32 = 1.0 / 60.0;
static STARTS: AtomicU64 = AtomicU64::new(0);
/// Half of how thick a plane is, downwards from what is seen.
const PLANE: f32 = 0.05;
/// How far the surface that others collide with can be from the one that is seen.
const SMOOTHED: f32 = 0.01;

/// Two objects that touch count as apart after this many steps, so that something that trembles
/// doesn't touch again and again.
const APART: u32 = 6;
/// Whatever a script moves further in one step was put there. It didn't go through what is between.
const JUMP: f32 = 1.0;

/// How far what walks stays away from everything else.
const GAP: f32 = 0.02;
/// How high and how deep a step is that it can go up, in meters.
const STEP_HEIGHT: f32 = 0.35;
const STEP_WIDTH: f32 = 0.2;

/// From this number on, what is placed in the scene is no object but a piece of one.
const PIECES: usize = 1 << 32;

/// Something that falls, or that a script moves.
struct Falling {
    handle: RigidBodyHandle,
    scale: Vec3,
    /// Where it was before the last step.
    before: (Vec3, Quat),
}

/// Something fixed that turns or goes in a circle, and pushes others away.
#[derive(Clone)]
struct Pushing {
    handle: RigidBodyHandle,
    object: Object,
    animated: Option<Animated>,
}

impl Pushing {
    fn place_at(&self, time: f32) -> (Vec3, Quat) {
        let transform = match &self.animated {
            Some(animated) => animated.at(time).transform_at(time),
            None => self.object.transform_at(time),
        };
        let (_, turn, position) = transform.to_scale_rotation_translation();
        (position, turn)
    }
}

/// A world in which objects fall, push each other and are found by rays, for one run of a scene. Objects
/// are known by their place in the list of the document. What generators place comes after those.
pub struct Physics {
    world: PhysicsWorld,
    /// For each object of the document, if it falls.
    falling: Vec<Option<Falling>>,
    pushing: Vec<Pushing>,
    /// For each object of the document, if scripts run. Also for those that nothing collides with.
    bodies: Vec<Option<RigidBodyHandle>>,
    scales: Vec<Vec3>,
    /// The pairs of objects that touched in one of the last steps, and in which.
    touching: HashMap<(usize, usize), u32>,
    /// Those that began to touch in the last step, and those that something walked into.
    touched: Vec<(usize, usize)>,
    walked_into: Vec<(usize, usize)>,
    steps: u32,
    /// How far the world is. Never before the moment that is shown.
    time: f32,
    /// How long one step takes, evened out.
    cost: Duration,
    /// A new one for every start.
    number: u64,
    surfaces: HashMap<RigidBodyHandle, SoundsLike>,
    routes: Routes,
    /// The bodies that nothing holds up, by the object that they belong to.
    lying: BTreeMap<usize, Ragdoll>,
    /// What can break or explode, if anything can.
    breaking: Option<Box<Breaking>>,
    /// What happens to rubble, for explosions in a scene where nothing breaks.
    rubble: Rubble,
}

/// How much higher the step is that something would stand on a little further ahead, if there is one and
/// room for it.
fn step_up(
    queries: &QueryPipeline,
    shape: &dyn shape::Shape,
    from: &Pose,
    ahead: Vector,
) -> Option<f32> {
    let (from, turn) = (from.translation, from.rotation);
    let cast = |from: Vector, way: Vector, far: f32| {
        let options = ShapeCastOptions {
            target_distance: GAP,
            stop_at_penetration: false,
            max_time_of_impact: far,
            compute_impact_geometry_on_penetration: true,
        };
        let from = Pose::from_parts(from, turn);
        queries.cast_shape(&from, way, shape, options)
    };
    let (high, far) = (STEP_HEIGHT + GAP, STEP_WIDTH + GAP);
    let (up, ahead) = (Vector::new(0.0, 1.0, 0.0), ahead.normalize());
    let above = from + up * high;
    if cast(from, up, high).is_some() || cast(above, ahead, far).is_some() {
        return None;
    }
    let (_, hit) = cast(above + ahead * far, -up, high)?;
    let is_floor = hit.normal1.y > 50_f32.to_radians().cos();
    is_floor.then_some(high - hit.time_of_impact)
}

/// Where something lies on something else.
pub struct Contact {
    pub object: usize,
    pub ground: usize,
    pub points: Vec<Vec3>,
    /// Of a ball.
    pub radius: Option<f32>,
    pub has_corners: bool,
    pub turn: Quat,
}

/// A body that lies or falls.
pub struct Lies {
    pub object: usize,
    /// Where its limbs are.
    pub places: Vec<(Vec3, Quat)>,
    pub lowest: f32,
}

/// Everything but what lies around.
const STANDING: InteractionGroups = InteractionGroups::new(
    Group::ALL,
    Group::ALL.difference(LIMBS),
    InteractionTestMode::And,
);

fn is_limb(collider: &Collider) -> bool {
    collider.collision_groups().memberships == LIMBS
}

impl Physics {
    /// Nothing if no object moves and none has a script or a sound, because then nothing can happen.
    pub fn new(document: &Document, library: &Library) -> Option<Self> {
        let falls = |object: &Object| {
            object.body == Body::Moving
                && object.attached.is_none()
                && !object.hidden
                && !matches!(
                    object.shape,
                    Shape::Grass
                        | Shape::Decal
                        | Shape::Water
                        | Shape::Smoke
                        | Shape::Dust
                        | Shape::Sparks
                        | Shape::Fire
                        | Shape::Rain
                        | Shape::Snow
                        | Shape::Camera
                        | Shape::Sun
                        | Shape::Sky
                        | Shape::Generator
                        | Shape::Terrain
                        | Shape::Volume
                        | Shape::Sound
                )
        };
        // Walls muffle sounds, so those have to know what is where too.
        let heard = |object: &Object| object.sounds().next().is_some();
        // What walks over soft ground has to find it.
        let soft = document
            .objects
            .iter()
            .any(|object| object.softness() > 0.0);
        let breaks = |object: &Object| {
            object.body != Body::None
                && (object.explodes > 0.0
                    || object.breaks.is_some() && destruction::can_break(object))
        };
        let scripted = soft
            || document.has_running_scripts()
            || (document.objects.iter()).any(|object| heard(object) || breaks(object));
        if !scripted && !document.objects.iter().any(falls) {
            return None;
        }
        let mut world = PhysicsWorld::new();
        world.gravity = Vector::new(0.0, -9.81, 0.0);
        world.integration_parameters.dt = STEP;
        let mut falling = Vec::new();
        let mut pushing = Vec::new();
        let mut hulls = Hulls::default();
        let made = library.all_made(document);
        let made = made.iter().flat_map(|made| &made.objects);
        let mut surfaces = HashMap::new();
        let mut bodies = vec![None; document.objects.len()];
        let count = if scripted { bodies.len() } else { 0 };
        for (index, object) in document.objects.iter().chain(made).enumerate() {
            falling.push(None);
            // A script can find, move and touch everything that has a place in the list.
            let is_scripted = index < count;
            let is_missing =
                object.hidden || object.body == Body::None || object.attached.is_some();
            if is_missing && !is_scripted {
                continue;
            }
            let rounded;
            let object = match index < document.objects.len() {
                true => object,
                false => {
                    rounded = with_rounded_size(object);
                    &rounded
                }
            };
            // Keys can say that it starts somewhere else.
            let object = &document.posed(object, Moves::Game, 0.0);
            let mut collider = collider(object, library, &mut hulls);
            if let Some(collider) = collider.as_mut().filter(|_| object.softness() > 0.0) {
                // What stands on it is a bit lower than the surface that is seen.
                let down =
                    object.turn().inverse() * Vec3::NEG_Y * object.softness() * crate::tracks::SUNK;
                collider.position.translation += Vector::from_array(down.to_array());
            }
            if collider.is_none() && !is_scripted {
                continue;
            }
            // A terrain never falls. It only moves with keys and scripts.
            let is_held = is_scripted && library.hold(document, object).is_some();
            let moves = object.body == Body::Moving
                && !is_held
                && object.shape != Shape::Terrain
                && collider.is_some();
            let animated = Animated::new(document, object, Moves::Game)
                .filter(|animated| animated.changes(&[Property::Location, Property::Rotation]));
            let pushes = animated.is_some() || object.motion().is_some();
            let place = (object.position, object.turn());
            let body = if moves {
                // Small, fast things would otherwise go through thin ones.
                RigidBodyBuilder::dynamic().ccd_enabled(true)
            } else if pushes {
                RigidBodyBuilder::kinematic_position_based()
            } else {
                RigidBodyBuilder::fixed()
            };
            let body = body.pose(pose(place)).enabled(!object.hidden);
            let handle = world.bodies.insert(body);
            if is_scripted {
                bodies[index] = Some(handle);
            }
            if let Some(collider) = collider {
                surfaces.insert(handle, SoundsLike::of(document, object));
                let collider = match moves {
                    true => collider.mass(object.mass),
                    false => collider,
                };
                let mut collider = collider
                    .friction(0.6)
                    .restitution(object.bounce)
                    .restitution_combine_rule(CoefficientCombineRule::Max);
                if is_scripted {
                    // Without a body nothing is stopped, but scripts hear of it.
                    let kinds = ActiveCollisionTypes::all() - ActiveCollisionTypes::FIXED_FIXED;
                    collider = (collider.user_data(index as u128 + 1))
                        .sensor(object.body == Body::None || is_held)
                        .active_collision_types(kinds);
                }
                (world.colliders).insert_with_parent(collider, handle, &mut world.bodies);
            }
            if moves {
                *falling.last_mut()? = Some(Falling {
                    handle,
                    scale: object.scale,
                    before: place,
                });
            } else if pushes {
                pushing.push(Pushing {
                    handle,
                    object: object.clone(),
                    animated,
                });
            }
        }
        if scripted {
            // Nothing moves yet, but the first step of a script can already look around.
            world.integration_parameters.dt = 0.0;
            world.step();
            world.integration_parameters.dt = STEP;
        }
        let breaking = match document.objects.iter().any(breaks) {
            true => Breaking::new(document, library, &mut world, &bodies).map(Box::new),
            false => None,
        };
        let is_needed = scripted || falling.iter().any(Option::is_some);
        is_needed.then_some(Self {
            world,
            falling,
            pushing,
            bodies: if scripted { bodies } else { Vec::new() },
            scales: document.objects.iter().map(|object| object.scale).collect(),
            touching: HashMap::new(),
            touched: Vec::new(),
            walked_into: Vec::new(),
            steps: 0,
            time: 0.0,
            cost: Duration::ZERO,
            number: STARTS.fetch_add(1, Ordering::Relaxed),
            surfaces,
            routes: Routes::default(),
            lying: BTreeMap::new(),
            breaking,
            rubble: document.world.rubble,
        })
    }

    /// Something is in a hand now, or no longer, and then it is solid again and falls if it should.
    /// While it is held, it goes through others, but scripts hear whom it touches.
    pub fn hold(&mut self, index: usize, is_held: bool, body: Body) {
        let Some(handle) = self.handle(index) else {
            return;
        };
        if is_held {
            self.take_over(index);
            self.leave(index);
        }
        let falls = body == Body::Moving && !is_held;
        let own = &mut self.world.bodies[handle];
        own.set_body_type(
            match falls {
                true => RigidBodyType::Dynamic,
                false => RigidBodyType::KinematicPositionBased,
            },
            true,
        );
        for collider in own.colliders().to_vec() {
            self.world.colliders[collider].set_sensor(is_held || body == Body::None);
        }
    }

    /// Goes on until `time`, in seconds since the start.
    pub fn advance(&mut self, time: f32) {
        while self.time < time {
            self.start_step();
            self.end_step();
        }
    }

    fn start_step(&mut self) {
        for falling in self.falling.iter_mut().flatten() {
            falling.before = place_of(&self.world.bodies, falling.handle);
        }
        if let Some(breaking) = &mut self.breaking {
            breaking.start_step(&self.world);
        }
        // What an animation moves, or what turns or circles all the time, is no wall.
        let moving = self.pushing.iter().map(|pushing| pushing.handle);
        self.routes.step(&self.world, &self.bodies, moving);
    }

    fn end_step(&mut self) {
        let start = Instant::now();
        for pushing in &self.pushing {
            let next = pose(pushing.place_at(self.time + STEP));
            self.world.bodies[pushing.handle].set_next_kinematic_position(next);
        }
        self.world.step();
        for body in self.lying.values_mut() {
            body.settle(&mut self.world);
        }
        self.time += STEP;
        if let Some(breaking) = &mut self.breaking {
            breaking.end_step(&mut self.world, self.time);
            for around in breaking.take_changed() {
                self.routes.forget_around(around);
            }
        }
        let took = start.elapsed();
        self.cost = match self.cost {
            Duration::ZERO => took,
            known => (known * 19 + took) / 20,
        };
    }

    /// How long one step takes.
    pub fn cost(&self) -> Duration {
        self.cost
    }

    /// How far a moment is between the last two steps, so that things move evenly at every frame rate.
    fn part(&self, time: f32) -> f32 {
        1.0 - ((self.time - time) / STEP).clamp(0.0, 1.0)
    }

    /// Where an object is at a moment that `advance` has reached, if it falls.
    fn place_at(&self, index: usize, time: f32) -> Option<(Vec3, Quat)> {
        let falling = self.falling.get(index)?.as_ref()?;
        let (position, turn) = place_of(&self.world.bodies, falling.handle);
        let part = self.part(time);
        let (last, last_turn) = falling.before;
        if falling.before == (position, turn) {
            // Without rounding, so that something at rest doesn't seem to move.
            return Some(falling.before);
        }
        Some((last.lerp(position, part), last_turn.slerp(turn, part)))
    }

    pub fn position_at(&self, index: usize, time: f32) -> Option<Vec3> {
        self.place_at(index, time).map(|(position, _)| position)
    }

    /// The same for everything that scripts know, whether it moves or not.
    pub fn shown_at(&self, index: usize, time: f32) -> Option<Vec3> {
        let still = || Some(self.place_now(index)?.0);
        self.position_at(index, time).or_else(still)
    }

    /// Where an object is at the start, if it falls. `place` moves it on from there.
    pub fn placed(&self, index: usize) -> Option<Box<Placed>> {
        if let Some(breaking) = &self.breaking
            && (breaking.look(index).is_some() || breaking.is_explosive(index))
        {
            let (start, _) = self.place_now(index)?;
            return Some(Box::new(Placed::new(index, start, self.shown(index, 0.0)?)));
        }
        let (position, turn) = self.place_at(index, 0.0)?;
        let scale = self.falling[index].as_ref()?.scale;
        let place = Mat4::from_scale_rotation_translation(scale, turn, position);
        Some(Box::new(Placed::new(index, position, place)))
    }

    /// Where an object is that physics moves, at its size. Nearly nothing is left of its size once it broke.
    fn shown(&self, index: usize, time: f32) -> Option<Mat4> {
        // Its size when the game began, which keys can change.
        let own = self.falling.get(index).and_then(|falling| falling.as_ref());
        let scale = own.map_or_else(|| self.scale(index), |falling| falling.scale);
        if let Some(breaking) = &self.breaking
            && let Some(place) = breaking.object_place(&self.world, index, scale, self.part(time))
        {
            return Some(place);
        }
        let still = || self.place_now(index);
        let (position, turn) = self.place_at(index, time).or_else(still)?;
        Some(Mat4::from_scale_rotation_translation(scale, turn, position))
    }

    /// What can break, if anything can.
    pub fn breaking(&self) -> Option<&Breaking> {
        self.breaking.as_deref()
    }

    #[cfg(test)]
    pub fn breaking_mut(&mut self) -> Option<&mut Breaking> {
        self.breaking.as_deref_mut()
    }

    /// Where a piece of something breakable is, for the scene. Before it broke, it is too small to be seen.
    pub fn placed_piece(&self, piece: u32) -> Option<Box<Placed>> {
        let breaking = self.breaking.as_ref()?;
        let place = breaking.piece_place(&self.world, piece, self.part(0.0));
        let start = place.w_axis.truncate();
        Some(Box::new(Placed::new(PIECES + piece as usize, start, place)))
    }

    /// An explosion that breaks and pushes away what is as near as `radius`, at the end of this step.
    pub fn explode(&mut self, at: Vec3, radius: f32) {
        let rubble = self.rubble;
        let breaking = self
            .breaking
            .get_or_insert_with(|| Box::new(Breaking::empty(rubble)));
        breaking.explode(at, radius);
    }

    /// Lets something explosive go off. False if it isn't, or if it did before.
    pub fn set_off(&mut self, index: usize) -> bool {
        let world = &mut self.world;
        (self.breaking.as_mut()).is_some_and(|breaking| breaking.set_off(world, index))
    }

    /// What broke and who was hit since the last call, for scripts.
    pub fn take_news(&mut self) -> Vec<Breakage> {
        (self.breaking.as_mut()).map_or_else(Vec::new, |breaking| breaking.take_news())
    }

    /// How much of its building still stands, from 0 to 1.
    pub fn standing(&self, index: usize) -> f32 {
        (self.breaking.as_ref()).map_or(1.0, |breaking| breaking.standing(index))
    }

    pub fn is_broken(&self, index: usize) -> bool {
        (self.breaking.as_ref()).is_some_and(|breaking| breaking.is_broken(index))
    }

    /// From now on it can't break, unless it did already.
    fn leave(&mut self, index: usize) {
        if let Some(breaking) = &mut self.breaking {
            breaking.leave(&mut self.world, index);
        }
    }

    /// Where things that fall lie on others, or roll over them, after the last step. Not for what rests.
    pub fn contacts(&self) -> Vec<Contact> {
        let world = &self.world;
        let index = |collider: &Collider| (collider.user_data as usize).checked_sub(1);
        let mut found = Vec::new();
        for pair in (world.contact_pairs()).filter(|pair| pair.has_any_active_contact()) {
            let colliders = [pair.collider1, pair.collider2].map(|one| world.colliders.get(one));
            let [Some(a), Some(b)] = colliders else {
                continue;
            };
            // On the second of them, in the world.
            let points = pair.manifolds().iter().flat_map(|one| {
                let place = b.position() * one.subshape_pos2().copied().unwrap_or_default();
                let near = one.points.iter().filter(|point| point.dist < 0.02);
                near.map(move |point| place * point.local_p2)
            });
            let points: Vec<_> = points
                .map(|point| Vec3::from_array(point.to_array()))
                .collect();
            for (own, other) in [(a, b), (b, a)] {
                let body = own.parent().and_then(|body| world.bodies.get(body));
                let Some(body) = body.filter(|body| body.is_dynamic() && !body.is_sleeping())
                else {
                    continue;
                };
                let (Some(object), Some(ground)) = (index(own), index(other)) else {
                    continue;
                };
                found.push(Contact {
                    object,
                    ground,
                    points: points.clone(),
                    radius: own.shape().as_ball().map(|ball| ball.radius),
                    has_corners: own.shape().as_cuboid().is_some(),
                    turn: place_from(body.position()).1,
                });
            }
        }
        found
    }

    /// Notes which objects began to touch in the last step.
    fn find_touched(&mut self) {
        self.steps += 1;
        let index = |collider: &Collider| (collider.user_data as usize).checked_sub(1);
        let pair = |a: &Collider, b: &Collider| {
            let (a, b) = (index(a)?, index(b)?);
            Some((a.min(b), a.max(b)))
        };
        let world = &self.world;
        let contacts = world
            .contact_pairs()
            .filter(|pair| pair.has_any_active_contact());
        let contacts = contacts.filter_map(|contact| {
            let colliders = &world.colliders;
            pair(
                colliders.get(contact.collider1)?,
                colliders.get(contact.collider2)?,
            )
        });
        let inside = world.intersection_pairs().filter(|(.., inside)| *inside);
        let inside = inside.filter_map(|(_, a, _, b, _)| pair(a, b));
        let walked = self.walked_into.drain(..);
        self.touched.clear();
        for pair in contacts.chain(inside).chain(walked) {
            if self.touching.insert(pair, self.steps).is_none() {
                self.touched.push(pair);
            }
        }
        let now = self.steps;
        self.touching.retain(|_, last| *last + APART > now);
        // The same order every time.
        self.touched.sort_unstable();
    }

    /// The pairs that began to touch in the last step, the lower number first.
    pub fn touched(&self) -> &[(usize, usize)] {
        &self.touched
    }

    fn handle(&self, index: usize) -> Option<RigidBodyHandle> {
        // Without scripts, only what falls is known by its place in the list.
        let falls = || Some(self.falling.get(index)?.as_ref()?.handle);
        self.bodies.get(index).copied().flatten().or_else(falls)
    }

    /// Where an object is after the last step, or where a script just put it.
    pub fn place_now(&self, index: usize) -> Option<(Vec3, Quat)> {
        let breaking = self.breaking.as_ref();
        if let Some(place) = breaking.and_then(|one| one.place_now(&self.world, index)) {
            return Some(place);
        }
        let body = &self.world.bodies[self.handle(index)?];
        let pose = match body.is_kinematic() {
            true => body.next_position(),
            false => body.position(),
        };
        Some(place_from(pose))
    }

    /// Lets a script move something. Returns true if that didn't move by itself before, so the scene
    /// has to know.
    fn take_over(&mut self, index: usize) -> Option<bool> {
        let handle = self.handle(index)?;
        if self.falling[index].is_some() {
            return Some(false);
        }
        self.leave(index);
        self.pushing.retain(|pushing| pushing.handle != handle);
        let body = &mut self.world.bodies[handle];
        if body.is_fixed() {
            body.set_body_type(RigidBodyType::KinematicPositionBased, true);
        }
        self.falling[index] = Some(Falling {
            handle,
            scale: self.scales[index],
            before: place_from(body.position()),
        });
        Some(true)
    }

    /// Puts an object somewhere. Returns what `take_over` does.
    pub fn put(&mut self, index: usize, place: (Vec3, Quat)) -> Option<bool> {
        let is_new = self.take_over(index)?;
        let falling = self.falling[index].as_mut()?;
        let body = &mut self.world.bodies[falling.handle];
        let is_far = place_from(body.position()).0.distance(place.0) > JUMP;
        if body.is_kinematic() && !is_far {
            // On its way, it pushes what is loose.
            body.set_next_kinematic_position(pose(place));
        } else {
            body.set_position(pose(place), true);
            falling.before = place;
        }
        Some(is_new)
    }

    /// In meters per second.
    pub fn velocity(&self, index: usize) -> Vec3 {
        let handle = self.handle(index);
        handle.map_or(Vec3::ZERO, |handle| {
            Vec3::from_array(self.world.bodies[handle].linvel().to_array())
        })
    }

    fn falling_body(&mut self, index: usize) -> Option<&mut rapier3d::prelude::RigidBody> {
        let handle = self.handle(index)?;
        let body = &mut self.world.bodies[handle];
        body.is_dynamic().then_some(body)
    }

    pub fn set_velocity(&mut self, index: usize, velocity: Vec3) {
        if let Some(body) = self.falling_body(index) {
            body.set_linvel(Vector::from_array(velocity.to_array()), true);
        }
    }

    /// A short hit, in kilograms times meters per second: heavy things get slower than light ones. Does
    /// nothing to what can't fall.
    pub fn push(&mut self, index: usize, push: Vec3) {
        if let Some(body) = self.lying.get(&index) {
            body.push(&mut self.world, push);
            return;
        }
        if let Some(body) = self.falling_body(index) {
            body.apply_impulse(Vector::from_array(push.to_array()), true);
        }
    }

    /// Moves something for one step so that it slides along what is in the way. Returns if it stands
    /// on something, and what `take_over` does.
    pub fn walk(&mut self, index: usize, velocity: Vec3) -> Option<(bool, bool)> {
        let is_new = self.take_over(index)?;
        let handle = self.handle(index)?;
        let body = &mut self.world.bodies[handle];
        if body.is_dynamic() {
            body.set_body_type(RigidBodyType::KinematicPositionBased, true);
        }
        let from = *body.next_position();
        self.routes.walks(handle);
        let way = Vector::from_array((velocity * STEP).to_array());
        let collider = body.colliders().first().copied();
        let shape = collider.map(|collider| &self.world.colliders[collider]);
        let Some(collider) = shape.filter(|collider| !collider.is_sensor()) else {
            let to = Pose::from_parts(from.translation + way, from.rotation);
            self.world.bodies[handle].set_next_kinematic_position(to);
            return Some((false, is_new));
        };
        let mut groups = collider.collision_groups();
        groups.filter -= LIMBS;
        let (shape, mass) = (collider.shared_shape().clone(), 60.0);
        let own = collider
            .position_wrt_parent()
            .copied()
            .unwrap_or(Pose::IDENTITY);
        // Something round goes over small steps and along walls without getting stuck, and the real
        // shape can be one that can't be swept.
        let around = shape.compute_local_aabb();
        let (half, middle) = (around.half_extents(), around.center());
        let own = own * Pose::from_translation(middle);
        let radius = half.x.min(half.z);
        let shape = match half.y > radius {
            true => SharedShape::capsule_y(half.y - radius, radius),
            false => SharedShape::cuboid(half.x, half.y, half.z),
        };
        let walker = KinematicCharacterController {
            offset: CharacterLength::Absolute(GAP),
            autostep: Some(CharacterAutostep {
                max_height: CharacterLength::Absolute(STEP_HEIGHT),
                min_width: CharacterLength::Absolute(STEP_WIDTH),
                include_dynamic_bodies: false,
            }),
            snap_to_ground: Some(CharacterLength::Absolute(0.25)),
            max_slope_climb_angle: 50_f32.to_radians(),
            min_slope_slide_angle: 50_f32.to_radians(),
            ..KinematicCharacterController::default()
        };
        let mut hits = Vec::new();
        let filter = || {
            let filter = QueryFilter::default().exclude_sensors();
            filter.exclude_rigid_body(handle).groups(groups)
        };
        let world = &mut self.world;
        let queries = world.query_pipeline_with_filter(filter());
        let start = from * own;
        let mut moved =
            walker.move_shape(STEP, &queries, &*shape, &start, way, |hit| hits.push(hit));
        // The way down that keeps it on the floor takes from the way ahead: it slides back on a slope, gets
        // stuck at stairs when it is slow, and stops for good on a level floor whose normal is rounded to a
        // bit less than 1. Along the floor it goes as far as it should, and it snaps to the floor anyway.
        let level = way.with_y(0.0);
        let missing = |moved: &EffectiveCharacterMovement| {
            (moved.translation.with_y(0.0) - level).length() / level.length()
        };
        if way.y < 0.0 && level.length() > 1e-5 && missing(&moved) > 0.01 {
            let normals = hits.iter().map(|hit| hit.hit.normal1);
            let floor = normals.filter(|normal| normal.y > walker.max_slope_climb_angle.cos());
            if let Some(floor) = floor.max_by(|a, b| a.y.total_cmp(&b.y)) {
                let along = level.with_y(-floor.dot(level) / floor.y);
                let mut others = Vec::new();
                let other = walker.move_shape(STEP, &queries, &*shape, &start, along, |hit| {
                    others.push(hit);
                });
                if other.grounded && missing(&other) < missing(&moved) {
                    (moved, hits) = (other, others);
                }
            }
            // Rapier only gets those up a step that reach far enough onto it at once. Others slide off its
            // edge again, so they stay as high as the step until they are on it.
            let filter = QueryFilter::exclude_dynamic().exclude_sensors();
            let filter = filter.exclude_rigid_body(handle).groups(groups);
            let fixed = world.query_pipeline_with_filter(filter);
            if missing(&moved) > 0.3
                && let Some(up) = step_up(&fixed, &*shape, &start, level)
            {
                // What is loose counts here, so that nobody goes into it.
                let options = ShapeCastOptions {
                    target_distance: GAP / 2.0,
                    max_time_of_impact: 1.0,
                    ..ShapeCastOptions::default()
                };
                let all = world.query_pipeline_with_filter(QueryFilter {
                    groups: Some(groups),
                    ..QueryFilter::default()
                        .exclude_sensors()
                        .exclude_rigid_body(handle)
                });
                let higher = Pose::from_translation(Vector::new(0.0, up, 0.0)) * start;
                if all.cast_shape(&higher, level, &*shape, options).is_none() {
                    moved.translation = level.with_y(up);
                    moved.grounded = true;
                }
            }
        }
        let mut queries = world.broad_phase.as_query_pipeline_mut(
            world.narrow_phase.query_dispatcher(),
            &mut world.bodies,
            &mut world.colliders,
            filter(),
        );
        walker.solve_character_collision_impulses(STEP, &mut queries, &*shape, mass, &hits);
        let to = Pose::from_parts(from.translation + moved.translation, from.rotation);
        world.bodies[handle].set_next_kinematic_position(to);
        for hit in hits {
            let other = world
                .colliders
                .get(hit.handle)
                .map(|hit| hit.user_data as usize);
            if let Some(other) = other.and_then(|other| other.checked_sub(1)) {
                self.walked_into.push((index.min(other), index.max(other)));
            }
        }
        Some((moved.grounded, is_new))
    }

    /// How high the floor is that an object stands on: where its lowest point is, or would be if it stood.
    /// What walks stays a little above the floor.
    pub fn floor_of(&self, index: usize, walks: bool) -> Option<f32> {
        let (at, _) = self.place_now(index)?;
        let body = &self.world.bodies[self.handle(index)?];
        let collider = &self.world.colliders[*body.colliders().first()?];
        let around = collider.shape().compute_local_aabb();
        let own = collider.position_wrt_parent();
        let middle = own.map_or(0.0, |own| own.translation.y) + around.center().y;
        let gap = if walks { GAP } else { 0.0 };
        Some(at.y + middle - around.half_extents().y - gap)
    }

    /// How high the first thing is that a ray down hits, and which way it looks. Crowds and bodies don't
    /// count, and neither does anything that the ray starts in.
    pub fn ground(&self, from: Vec3, far: f32, without: usize) -> Option<(f32, Vec3)> {
        let ray = Ray::new(
            Vector::from_array(from.to_array()),
            Vector::new(0.0, -1.0, 0.0),
        );
        let mut groups = STANDING;
        groups.filter -= Group::GROUP_2;
        let mut filter = QueryFilter::default().exclude_sensors().groups(groups);
        if let Some(own) = self.handle(without) {
            filter = filter.exclude_rigid_body(own);
        }
        let queries = self.world.query_pipeline_with_filter(filter);
        let (_, hit) = queries.cast_ray_and_get_normal(&ray, far, true)?;
        let normal = Vec3::from_array(hit.normal.to_array());
        let is_inside = hit.time_of_impact <= 0.0;
        (!is_inside && normal.is_finite()).then_some((from.y - hit.time_of_impact, normal))
    }

    /// Nothing holds an object up any more: its limbs fall from where they are now, with the speed that they
    /// had since `before`. Returns what `take_over` does.
    pub fn collapse(
        &mut self,
        index: usize,
        limbs: &Limbs,
        [places, before]: [&[(Vec3, Quat)]; 2],
        size: f32,
    ) -> Option<bool> {
        if self.lying.contains_key(&index) {
            return Some(false);
        }
        let is_new = self.take_over(index)?;
        let handle = self.handle(index)?;
        let falls = self.world.bodies[handle].is_dynamic();
        self.set_solid(index, false);
        let mut body = Ragdoll::new(&mut self.world, limbs, places, before, size);
        body.falls = falls;
        self.lying.insert(index, body);
        Some(is_new)
    }

    /// Takes the limbs away again, and the object is solid as before.
    pub fn get_up(&mut self, index: usize) -> bool {
        let Some(body) = self.lying.remove(&index) else {
            return false;
        };
        let falls = body.falls;
        body.remove(&mut self.world);
        self.set_solid(index, true);
        if falls && let Some(handle) = self.handle(index) {
            self.world.bodies[handle].set_body_type(RigidBodyType::Dynamic, true);
        }
        true
    }

    pub fn is_lying(&self, index: usize) -> bool {
        self.lying.contains_key(&index)
    }

    /// Everything that lies or falls.
    pub fn all_lying(&self) -> Vec<Lies> {
        let all = self.lying.iter().map(|(&index, body)| {
            let places = body.places(&self.world);
            Lies {
                object: index,
                lowest: body.lowest(&places),
                places,
            }
        });
        all.collect()
    }

    /// Another object has the body from now on.
    pub fn give_body(&mut self, from: usize, to: usize) {
        if let Some(body) = self.lying.remove(&from) {
            self.take_over(to);
            self.set_solid(to, false);
            self.lying.insert(to, body);
        }
    }

    /// Lets an object go where its body lies. Call it after a step.
    pub fn lay(&mut self, index: usize, position: Vec3) {
        if let Some(handle) = self.handle(index) {
            let body = &mut self.world.bodies[handle];
            let to = Pose::from_parts(Vector::from_array(position.to_array()), *body.rotation());
            body.set_position(to, false);
            if body.is_kinematic() {
                body.set_next_kinematic_position(to);
            }
        }
    }

    fn set_solid(&mut self, index: usize, is_solid: bool) {
        let Some(handle) = self.handle(index) else {
            return;
        };
        let body = &mut self.world.bodies[handle];
        if body.is_dynamic() {
            body.set_body_type(RigidBodyType::KinematicPositionBased, true);
        }
        for collider in body.colliders().to_vec() {
            self.world.colliders[collider].set_enabled(is_solid);
        }
    }

    /// Where something that walks has to go next to get to a place without bumping into what stands
    /// around.
    pub fn way(&mut self, index: usize, to: Vec3) -> Route {
        let Some((at, _)) = self.place_now(index) else {
            return Route::None;
        };
        let Some(handle) = self.handle(index) else {
            return Route::None;
        };
        // Nobody is in their own way.
        self.routes.walks(handle);
        let body = &self.world.bodies[handle];
        let collider = body.colliders().first();
        let collider = collider.map(|&collider| &self.world.colliders[collider]);
        let (size, feet) = match collider {
            Some(collider) => {
                let around = collider.shape().compute_local_aabb();
                let own = collider.position_wrt_parent();
                let middle = own.map_or(0.0, |own| own.translation.y) + around.center().y;
                let half = around.half_extents();
                let size = Size::new(half.x.min(half.z), half.y * 2.0);
                (size, half.y - middle)
            }
            None => (Size::new(0.3, 1.0), 0.0),
        };
        let from = at - Vec3::Y * (feet - 0.1);
        let route = self.routes.find(&self.world, size, from, to);
        self.routes.tidy();
        match route {
            // As high above the floor as it is itself.
            Route::Next(next) if next != to => Route::Next(next + Vec3::Y * feet),
            route => route,
        }
    }

    /// Others of the crowd no longer stop it. Game scripts keep them apart, and in a large crowd
    /// looking for every touch would take most of the time.
    pub fn join_crowd(&mut self, index: usize) {
        let Some(handle) = self.handle(index) else {
            return;
        };
        let crowd = Group::GROUP_2;
        let groups = InteractionGroups::new(crowd, !crowd, InteractionTestMode::And);
        for collider in self.world.bodies[handle].colliders().to_vec() {
            self.world.colliders[collider].set_collision_groups(groups);
        }
    }

    pub fn scale(&self, index: usize) -> Vec3 {
        self.scales.get(index).copied().unwrap_or(Vec3::ONE)
    }

    /// Makes something larger or smaller while the game runs. Returns what `take_over` does.
    pub fn set_scale(&mut self, index: usize, scale: Vec3) -> Option<bool> {
        let is_new = self.take_over(index)?;
        self.leave(index);
        // Nothing can grow back from nothing.
        let scale = scale.map(|side| side.abs().max(1e-3));
        let by = scale / self.scales[index].map(|side| side.abs().max(1e-3));
        self.scales[index] = scale;
        let falling = self.falling[index].as_mut()?;
        falling.scale = scale;
        let colliders = self.world.bodies[falling.handle].colliders().to_vec();
        for collider in colliders {
            let collider = &mut self.world.colliders[collider];
            let by = Vector::from_array(by.to_array());
            if let Some(shape) = collider.shape().scale_dyn(by, 12) {
                collider.set_shape(SharedShape(shape.into()));
            }
            if let Some(own) = collider.position_wrt_parent().copied() {
                let place = Pose::from_parts(own.translation * by, own.rotation);
                collider.set_position_wrt_parent(place);
            }
        }
        Some(is_new)
    }

    /// Nothing touches it then, and it stays where it is.
    pub fn set_hidden(&mut self, index: usize, hidden: bool) {
        if let Some(breaking) = self.breaking.as_mut().filter(|_| hidden) {
            breaking.take_away(&mut self.world, index);
        } else if let Some(breaking) = &mut self.breaking {
            breaking.bring_back(index);
        }
        if let Some(handle) = self.handle(index) {
            self.world.bodies[handle].set_enabled(!hidden);
            self.touching.retain(|(a, b), _| *a != index && *b != index);
        }
    }

    pub fn is_hidden(&self, index: usize) -> bool {
        let handle = self.handle(index);
        handle.is_some_and(|handle| !self.world.bodies[handle].is_enabled())
    }

    pub fn remove(&mut self, index: usize) {
        if let Some(breaking) = &mut self.breaking {
            breaking.take_away(&mut self.world, index);
        }
        if let Some(handle) = self.bodies.get_mut(index).and_then(Option::take) {
            self.world.remove_body_with_colliders(handle, true);
            self.routes.forget(handle);
            self.surfaces.remove(&handle);
            if let Some(body) = self.lying.remove(&index) {
                body.remove(&mut self.world);
            }
            self.falling[index] = None;
            self.pushing.retain(|pushing| pushing.handle != handle);
            self.touching.retain(|(a, b), _| *a != index && *b != index);
        }
    }

    /// Adds another one of an object at a place of the document's list: behind the last one, or where
    /// one was that is gone.
    pub fn copy(&mut self, index: usize, to: usize) {
        if to >= self.bodies.len() {
            self.bodies.push(None);
            self.scales.push(Vec3::ONE);
            // What generators place comes after the objects of the document.
            self.falling.insert(to, None);
        }
        self.scales[to] = self.scales[index];
        let (Some(from), Some(place)) = (self.handle(index), self.place_now(index)) else {
            return;
        };
        let body = &self.world.bodies[from];
        let colliders = body.colliders().iter();
        let colliders = colliders.map(|&collider| self.world.colliders[collider].clone());
        // One that broke is whole again as a copy.
        let is_broken = self.is_broken(index);
        let colliders = colliders.filter(|one| one.user_data == destruction::mark(index, None));
        let colliders: Vec<_> = colliders.collect();
        // The copy of someone who lies stands.
        let lies = self.lying.get(&index);
        let kind = match lies.is_some_and(|lies| lies.falls) {
            true => RigidBodyType::Dynamic,
            false => body.body_type(),
        };
        let copy = RigidBodyBuilder::new(kind)
            .pose(pose(place))
            .linvel(body.linvel())
            .angvel(body.angvel())
            .ccd_enabled(body.is_ccd_enabled());
        let handle = self.world.bodies.insert(copy);
        for mut collider in colliders {
            collider.user_data = to as u128 + 1;
            if lies.is_some() || is_broken {
                collider.set_enabled(true);
            }
            self.world.insert_collider(collider, Some(handle));
        }
        self.bodies[to] = Some(handle);
        if let Some(like) = self.surfaces.get(&from) {
            self.surfaces.insert(handle, *like);
        }
        self.falling[to] = self.falling[index].is_some().then_some(Falling {
            handle,
            scale: self.scales[index],
            before: place,
        });
        let pushing = self.pushing.iter().find(|pushing| pushing.handle == from);
        if let Some(pushing) = pushing.cloned() {
            self.pushing.push(Pushing { handle, ..pushing });
        }
        if let Some(breaking) = &mut self.breaking {
            breaking.copy(&mut self.world, index, to, handle);
        }
    }

    /// The first object that a ray hits, where, which way its surface looks, and how far that is.
    /// Things that generators place count as nothing in particular, and have no index.
    pub fn ray(
        &self,
        from: Vec3,
        way: Vec3,
        far: f32,
        without: Option<usize>,
    ) -> Option<(Option<usize>, Vec3, f32)> {
        let ray = Ray::new(
            Vector::from_array(from.to_array()),
            Vector::from_array(way.to_array()),
        );
        let mut filter = QueryFilter::default().exclude_sensors().groups(STANDING);
        if let Some(own) = without.and_then(|index| self.handle(index)) {
            filter = filter.exclude_rigid_body(own);
        }
        let queries = self.world.query_pipeline_with_filter(filter);
        let (collider, hit) = queries.cast_ray_and_get_normal(&ray, far, true)?;
        let index = (self.world.colliders[collider].user_data as usize).checked_sub(1);
        // Some models give a normal that is no number.
        let normal = Vec3::from_array(hit.normal.to_array());
        let normal = match normal.is_finite() {
            true => normal,
            false => -way.normalize_or_zero(),
        };
        Some((index, normal, hit.time_of_impact))
    }

    /// Changes when something solid comes, goes, gets another shape or starts to move. `without` doesn't count.
    pub fn looks_of_solids(&self, without: Option<usize>) -> u64 {
        let mut looks = DefaultHasher::new();
        (self.number, without).hash(&mut looks);
        let colliders = self.world.colliders.iter();
        for (handle, collider) in colliders.filter(|(_, collider)| !is_limb(collider)) {
            let body = collider.parent().map(|body| &self.world.bodies[body]);
            let moves = body.is_some_and(|body| !body.is_fixed());
            let is_there = body.is_none_or(|body| body.is_enabled()) && !collider.is_sensor();
            let shape = Arc::as_ptr(&collider.shared_shape().0).cast::<u8>();
            (handle, moves, is_there, shape).hash(&mut looks);
        }
        looks.finish()
    }

    /// Everything solid, for sounds that come back from it. At most so many of them can move.
    pub fn solids(&self, without: Option<usize>, most: usize) -> Solids {
        let without = without.and_then(|index| self.handle(index));
        let mut solids = Solids::default();
        for (handle, body) in self.world.bodies.iter() {
            if !body.is_enabled() || Some(handle) == without {
                continue;
            }
            // Pieces sound like the object that they are from.
            let like = |collider: &Collider| {
                let index = (collider.user_data as usize).checked_sub(1);
                let own = index.and_then(|index| self.bodies.get(index).copied().flatten());
                let own = own.and_then(|own| self.surfaces.get(&own));
                own.or(self.surfaces.get(&handle))
                    .copied()
                    .unwrap_or_default()
            };
            let colliders = body.colliders().iter();
            let colliders = colliders.map(|&collider| &self.world.colliders[collider]);
            let pieces = colliders
                .filter(|collider| {
                    !collider.is_sensor() && collider.is_enabled() && !is_limb(collider)
                })
                .map(|collider| Piece {
                    shape: collider.shared_shape().clone(),
                    pose: match body.is_fixed() {
                        true => *collider.position(),
                        false => collider
                            .position_wrt_parent()
                            .copied()
                            .unwrap_or(Pose::IDENTITY),
                    },
                    surface: like(collider).surface(),
                });
            if body.is_fixed() {
                solids.still.extend(pieces);
            } else if solids.moving.len() < most {
                let pieces: Vec<_> = pieces.collect();
                if !pieces.is_empty() {
                    solids.moving.push((handle, pieces));
                }
            }
        }
        solids
    }

    /// Where bodies are now. Those that are gone are far away.
    pub fn places(&self, bodies: &[RigidBodyHandle]) -> Vec<(Vec3, Quat)> {
        let place = |handle: &RigidBodyHandle| match self.world.bodies.get(*handle) {
            Some(body) => place_from(body.position()),
            None => (Vec3::splat(1e6), Quat::IDENTITY),
        };
        bodies.iter().map(place).collect()
    }

    /// A place on the side of an object that is turned to `to`, for a sound that comes from inside of it.
    pub fn outside_of(&self, index: usize, place: Vec3, to: Vec3) -> Vec3 {
        /// How far from its surface, in meters.
        const GAP: f32 = 0.1;
        let way = place - to;
        let (Some(own), Some(way_to)) = (self.handle(index), way.try_normalize()) else {
            return place;
        };
        let ray = Ray::new(
            Vector::from_array(to.to_array()),
            Vector::from_array(way_to.to_array()),
        );
        let is_own = |_, collider: &Collider| collider.parent() == Some(own);
        let filter = QueryFilter::default().exclude_sensors().predicate(&is_own);
        let queries = self.world.query_pipeline_with_filter(filter);
        match queries.cast_ray(&ray, way.length(), true) {
            Some((_, far)) => to + way_to * (far - GAP).max(0.0),
            None => place,
        }
    }

    /// Moves everything that falls to where it is now. Call for every frame, after `advance`.
    pub fn place(&self, scene: &mut Scene, time: f32) {
        let objects = scene.objects.iter_mut().map(|object| &mut object.motion);
        let lights = scene.lights.iter_mut().map(|light| &mut light.motion);
        let emitters = (scene.emitters.iter_mut()).map(|emitter| &mut emitter.source.motion);
        for motion in objects.chain(lights).chain(emitters) {
            let Some(placed) = motion.as_mut().and_then(Motion::placed_mut) else {
                continue;
            };
            let place = match placed.object.checked_sub(PIECES) {
                Some(piece) => (self.breaking.as_ref()).map(|breaking| {
                    breaking.piece_place(&self.world, piece as u32, self.part(time))
                }),
                None => self.shown(placed.object, time),
            };
            if let Some(place) = place {
                placed.add(time, place);
            }
        }
    }
}

/// Goes on until `time` with everything that moves: what falls, and the scripts if there are any.
pub fn advance(physics: &mut Option<Physics>, game: &mut Option<Game>, time: f32) {
    let Some(game) = game else {
        if let Some(physics) = physics {
            physics.advance(time);
        }
        return;
    };
    while !game.has_ended() && physics.as_ref().is_some_and(|physics| physics.time < time) {
        if let Some(physics) = physics {
            physics.start_step();
        }
        game.step(physics);
        if let Some(physics) = physics {
            physics.end_step();
            physics.find_touched();
            game.follow(physics);
        }
        game.touch(physics);
    }
}

// Rapier uses another version of glam.
fn pose((position, turn): (Vec3, Quat)) -> Pose {
    let turn = Rotation::from_array(turn.to_array());
    Pose::from_parts(Vector::from_array(position.to_array()), turn)
}

fn place_of(bodies: &RigidBodySet, handle: RigidBodyHandle) -> (Vec3, Quat) {
    place_from(bodies[handle].position())
}

fn place_from(pose: &Pose) -> (Vec3, Quat) {
    (
        Vec3::from_array(pose.translation.to_array()),
        Quat::from_array(pose.rotation.to_array()),
    )
}

/// Each size of a mesh needs its own triangles, so the thousands of sizes that a generator makes
/// become a few. None is off by more than 3%.
fn with_rounded_size(object: &Object) -> Object {
    let round = |side: f32| ((side.log2() * 12.0).round() / 12.0).exp2();
    Object {
        scale: object.scale.map(round),
        ..object.clone()
    }
}

/// The middle of a box around an object, and half of its size. A flat one gets some thickness.
fn box_around(object: &Object, library: &Library) -> (Vector, Vec3) {
    let [low, high] = library.corners(object).map(|corner| corner * object.scale);
    let half = ((high - low) / 2.0).max(Vec3::splat(PLANE / 2.0));
    (Vector::from_array(((low + high) / 2.0).to_array()), half)
}

/// What an object collides with. Simpler than what is seen.
fn collider(object: &Object, library: &Library, hulls: &mut Hulls) -> Option<ColliderBuilder> {
    let scale = object.scale;
    // Its triangles, so that a room is empty inside. Rapier can't let that fall.
    let shape = match object.mesh {
        // One that was edited can look like anything.
        Some(_) => Shape::Model,
        None => object.shape,
    };
    // A character is about as thick everywhere, whatever it does with its arms.
    if object.animator.is_some() && library.cast(object).is_some_and(|cast| cast.rig.bends) {
        let (middle, half) = box_around(object, library);
        let radius = half.x.min(half.z);
        let around = match half.y > radius {
            true => ColliderBuilder::capsule_y(half.y - radius, radius),
            false => ColliderBuilder::cuboid(half.x, half.y, half.z),
        };
        return Some(around.translation(middle));
    }
    if shape == Shape::Model
        && object.body == Body::Fixed
        && let Some(surface) = hulls.surface(object, library)
    {
        return Some(surface);
    }
    Some(match shape {
        Shape::Plane => ColliderBuilder::cuboid(scale.x / 2.0, PLANE, scale.z / 2.0)
            .translation(Vector::new(0.0, -PLANE, 0.0)),
        Shape::Cube => ColliderBuilder::cuboid(scale.x / 2.0, scale.y / 2.0, scale.z / 2.0),
        Shape::Lamp if object.is_rectangular_lamp() => {
            ColliderBuilder::cuboid(scale.x / 2.0, scale.y / 2.0, PLANE)
                .translation(Vector::new(0.0, 0.0, PLANE))
        }
        Shape::Sphere | Shape::Lamp if is_even(scale) => ColliderBuilder::ball(scale.x),
        // Short pieces, so that the hole stays open.
        Shape::Torus => {
            const PIECES: usize = 16;
            let end = |piece: usize| {
                let (sin, cos) = (piece as f32 / PIECES as f32 * TAU).sin_cos();
                let out = vec3(cos, 0.0, sin);
                (0..8).map(move |side| {
                    let (sin, cos) = (side as f32 / 8.0 * TAU).sin_cos();
                    out + (out * cos + Vec3::Y * sin) * 0.25
                })
            };
            let pieces = || {
                let pieces = (0..PIECES).map(|piece| end(piece).chain(end(piece + 1)).collect());
                pieces.collect()
            };
            let pieces = hulls.get(object, pieces)?;
            let pieces = pieces.into_iter().map(|piece| (Pose::IDENTITY, piece));
            ColliderBuilder::compound(pieces.collect())
        }
        // Only the trunk: whatever flies into the leaves goes through them.
        Shape::Tree => {
            let ring = |height: f32, radius: f32| {
                (0..10).map(move |side| {
                    let (sin, cos) = (side as f32 / 10.0 * TAU).sin_cos();
                    vec3(cos * radius, height, sin * radius)
                })
            };
            let points = || vec![ring(0.0, 0.2).chain(ring(4.6, 0.07)).collect()];
            ColliderBuilder::new(hulls.get(object, points)?.pop()?)
        }
        Shape::Grass
        | Shape::Decal
        | Shape::Water
        | Shape::Smoke
        | Shape::Dust
        | Shape::Sparks
        | Shape::Fire
        | Shape::Rain
        | Shape::Snow
        | Shape::Camera
        | Shape::Sun
        | Shape::Sky
        | Shape::Generator
        | Shape::Volume
        | Shape::Sound => return None,
        Shape::Terrain => return hulls.surface(object, library),
        Shape::Sphere | Shape::Lamp | Shape::Post | Shape::Rock | Shape::Model => {
            let points = || {
                let points = library.outer_points(object);
                // Every one of a few points matters, but not every one of hundreds.
                let some = points.iter().step_by(1 + points.len() / 100);
                vec![some.copied().collect()]
            };
            match hulls.get(object, points) {
                Some(mut hull) => ColliderBuilder::new(hull.pop()?),
                // A flat model, or one whose file is missing.
                None => {
                    let (middle, half) = box_around(object, library);
                    ColliderBuilder::cuboid(half.x, half.y, half.z).translation(middle)
                }
            }
        }
    })
}

fn is_even(scale: Vec3) -> bool {
    scale.max_element() - scale.min_element() < 1e-3 * scale.max_element()
}

/// The shapes that are known already. Making one takes a moment, and a scene can have thousands of
/// the same.
#[derive(Default)]
struct Hulls {
    /// Without dents, at a scale of 1.
    hulls: Vec<(Look, Vec<ConvexPolyhedron>)>,
    scaled_hulls: BySize<Vec<SharedShape>>,
    /// At a scale of 1. One that is made larger needs more detail, so there is one for each
    /// doubling of the size.
    surfaces: Vec<(Look, f32, TriMesh)>,
    scaled_surfaces: BySize<SharedShape>,
}

/// Finds what was made for a look at a scale. By the scale first, because that is quick to compare,
/// and generators make many sizes of a few looks.
struct BySize<T>(HashMap<[u32; 3], Vec<(Look, T)>>);

impl<T> Default for BySize<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<T: Clone> BySize<T> {
    fn get(&self, scale: Vec3, look: &Look) -> Option<T> {
        let known = self.0.get(&scale.to_array().map(f32::to_bits))?;
        let found = known.iter().find(|(known, _)| known == look);
        found.map(|(_, made)| made.clone())
    }

    fn add(&mut self, scale: Vec3, look: Look, made: T) {
        let known = self.0.entry(scale.to_array().map(f32::to_bits));
        known.or_default().push((look, made));
    }
}

/// What decides how an object looks at a scale of 1: its shape, its model and the piece of it, or its
/// own mesh or terrain.
type Look = (
    Shape,
    Option<PathBuf>,
    usize,
    Option<SharedSolid>,
    Option<SharedTerrain>,
);

fn look(object: &Object) -> Look {
    let mesh = object.mesh.clone();
    let terrain = object.ground().cloned();
    (
        object.shape,
        object.model.clone(),
        object.piece,
        mesh,
        terrain,
    )
}

impl Hulls {
    /// The smallest shapes without dents around each group of points.
    fn get(
        &mut self,
        object: &Object,
        points: impl Fn() -> Vec<Vec<Vec3>>,
    ) -> Option<Vec<SharedShape>> {
        let (scale, look) = (object.scale, look(object));
        if let Some(known) = self.scaled_hulls.get(scale, &look) {
            return Some(known);
        }
        let hulls = |scale: Vec3| -> Option<Vec<ConvexPolyhedron>> {
            let groups = points().into_iter().map(|group| {
                let group = group.into_iter().map(|point| (point * scale).to_array());
                let group: Vec<_> = group.map(Vector::from_array).collect();
                ConvexPolyhedron::from_convex_hull(&group)
            });
            groups.collect()
        };
        // Rapier only scales a shape correctly if every side changes alike.
        let found: Vec<_> = if is_even(scale) {
            let known = match self.hulls.iter().position(|(known, _)| *known == look) {
                Some(index) => index,
                None => {
                    self.hulls.push((look.clone(), hulls(Vec3::ONE)?));
                    self.hulls.len() - 1
                }
            };
            let scaled = self.hulls[known].1.iter().cloned();
            scaled
                .map(|hull| hull.scaled(Vector::splat(scale.x)))
                .collect::<Option<_>>()?
        } else {
            hulls(scale)?
        };
        let found: Vec<_> = found.into_iter().map(SharedShape::new).collect();
        self.scaled_hulls.add(scale, look, found.clone());
        Some(found)
    }

    /// The triangles of an object.
    fn surface(&mut self, object: &Object, library: &Library) -> Option<ColliderBuilder> {
        let (scale, look) = (object.scale, look(object));
        if let Some(known) = self.scaled_surfaces.get(scale, &look) {
            return Some(ColliderBuilder::new(known));
        }
        let size = scale.max_element().log2().ceil().exp2();
        let mut known = self.surfaces.iter();
        let surface = match known.find(|(a, b, _)| *b == size && *a == look) {
            Some((.., known)) => known.clone(),
            None => {
                let (points, triangles) = library.surface(object, SMOOTHED / size);
                let points = points.into_iter().map(|point| point.to_array());
                let points = points.map(Vector::from_array).collect();
                let surface = TriMesh::new(points, triangles).ok()?;
                (self.surfaces).push((look.clone(), size, surface.clone()));
                surface
            }
        };
        let surface = SharedShape::new(surface.scaled(Vector::from_array(scale.to_array())));
        self.scaled_surfaces.add(scale, look, surface.clone());
        Some(ColliderBuilder::new(surface))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::{Easing, Key, Track};

    fn object(shape: Shape, body: Body, position: Vec3) -> Object {
        Object {
            body,
            position,
            ..Object::new(shape)
        }
    }

    /// Plays a scene with a floor for some seconds.
    fn play(objects: Vec<Object>, seconds: f32) -> Physics {
        let mut document = Document::default();
        document.objects.truncate(1);
        document.objects.extend(objects);
        let mut physics = Physics::new(&document, &Library::new()).unwrap();
        physics.advance(seconds);
        physics
    }

    #[test]
    fn every_shape_falls_on_the_floor_and_stays_there() {
        let shapes = [
            Shape::Cube,
            Shape::Sphere,
            Shape::Torus,
            Shape::Post,
            Shape::Rock,
            Shape::Tree,
            Shape::Lamp,
        ];
        let falling = shapes.iter().enumerate().map(|(index, &shape)| {
            let far = index as f32 * 6.0 - 18.0;
            object(shape, Body::Moving, vec3(far, 3.0, 0.0))
        });
        let mut physics = play(falling.collect(), 6.0);
        let places = |physics: &Physics| -> Vec<Vec3> {
            let indices = 1..=shapes.len();
            indices
                .map(|index| physics.place_at(index, physics.time).unwrap().0)
                .collect()
        };
        let before = places(&physics);
        assert!((before[0].y - 0.5).abs() < 0.02, "the cube: {}", before[0]);
        assert!((before[1].y - 1.0).abs() < 0.02, "the ball: {}", before[1]);
        physics.advance(7.0);
        for (shape, (is, was)) in shapes.iter().zip(places(&physics).iter().zip(&before)) {
            assert!(is.y > -0.05 && is.y < 2.0, "{shape:?} is at {is}");
            assert!(is.distance(*was) < 0.05, "{shape:?} still moves");
        }
    }

    #[test]
    fn boxes_and_balls_collide() {
        let physics = play(
            vec![
                object(Shape::Cube, Body::Fixed, vec3(0.0, 0.5, 0.0)),
                object(Shape::Cube, Body::Moving, vec3(0.0, 3.0, 0.0)),
                object(Shape::Sphere, Body::Moving, vec3(5.2, 6.0, 0.0)),
                object(Shape::Sphere, Body::Moving, vec3(5.0, 1.0, 0.0)),
                object(Shape::Cube, Body::None, vec3(10.0, 1.0, 0.0)),
                object(Shape::Cube, Body::Moving, vec3(10.0, 4.0, 0.0)),
            ],
            4.0,
        );
        let place = |index| physics.place_at(index, 4.0).unwrap().0;
        assert!((place(2).y - 1.5).abs() < 0.02, "one box is on the other");
        assert!(place(3).distance(place(4)) > 1.98, "balls push each other");
        assert!((place(6).y - 0.5).abs() < 0.02, "nothing is in the way");
    }

    #[test]
    fn each_terrain_has_its_own_ground() {
        let terrain = |height, x| Object {
            terrain: Some(
                crate::terrain::Terrain {
                    size: 100.0,
                    river: 0.0,
                    height,
                    ..Default::default()
                }
                .into(),
            ),
            // Even if a file says so, it doesn't fall.
            ..object(Shape::Terrain, Body::Moving, vec3(x, 20.0, 0.0))
        };
        let (flat, high) = (terrain(0.0, 0.0), terrain(60.0, 200.0));
        let from = vec3(240.0, 200.0, 40.0);
        let ground = 200.0
            - Library::new()
                .hit(&high, from - high.position, Vec3::NEG_Y)
                .unwrap();
        let mut stone = object(Shape::Sphere, Body::Moving, from.with_y(ground + 1.5));
        stone.scale = Vec3::splat(0.5);
        let physics = play(vec![flat, high, stone], 0.5);
        let place = physics.place_at(3, 0.5).unwrap().0;
        assert!(ground > 25.0 && place.y > ground - 1.0, "{ground} {place}");
    }

    #[test]
    fn a_thin_floor_stops_what_is_fast() {
        let mut stone = object(Shape::Sphere, Body::Moving, vec3(0.0, 300.0, 0.0));
        stone.scale = Vec3::splat(0.05);
        let physics = play(vec![stone], 12.0);
        assert!(physics.place_at(1, 12.0).unwrap().0.y > 0.0);
    }

    #[test]
    fn models_collide_as_they_look() {
        use crate::model::tests::write_square;
        let path = write_square("physics", [0, 1, 2, 0, 2, 3]);
        let mut library = Library::new();
        let (squares, _) = library.import(&path).unwrap();
        let square = |body, position| Object {
            body,
            position,
            rotation: vec3(-90.0, 0.0, 0.0),
            ..squares[0].clone()
        };
        let half = write_square("physics-half", [0, 1, 2, 0, 1, 2]);
        let (halves, _) = library.import(&half).unwrap();
        let mut document = Document::default();
        document.objects.truncate(1);
        let high = Vec3::Y * 2.0;
        document.objects.extend([
            square(Body::Fixed, high),
            object(Shape::Sphere, Body::Moving, vec3(0.0, 4.0, 0.0)),
            // Half a square: one ball lands on it, the other falls through the empty half.
            Object {
                rotation: vec3(-90.0, 0.0, 0.0),
                scale: Vec3::splat(4.0),
                position: high + Vec3::X * 12.0,
                ..halves[0].clone()
            },
            object(Shape::Sphere, Body::Moving, vec3(14.0, 4.0, 2.0)),
            object(Shape::Sphere, Body::Moving, vec3(10.0, 4.0, -2.0)),
            // Without a file, and one on top of it.
            Object {
                position: vec3(-15.0, 0.5, 8.0),
                model: Some("missing.glb".into()),
                ..Object::new(Shape::Model)
            },
            object(Shape::Cube, Body::Moving, vec3(-15.0, 2.5, 8.0)),
            // Flat, and without a file.
            square(Body::Moving, vec3(-10.0, 3.0, 0.0)),
            Object {
                body: Body::Moving,
                position: vec3(-15.0, 3.0, 0.0),
                model: Some("missing.glb".into()),
                ..Object::new(Shape::Model)
            },
        ]);
        let mut physics = Physics::new(&document, &library).unwrap();
        physics.advance(1.2);
        let height = |index| physics.place_at(index, 1.2).unwrap().0.y;
        assert!(
            (height(2) - 3.0).abs() < 0.05,
            "on the square: {}",
            height(2)
        );
        assert!(height(4) > 2.5, "on the half: {}", height(4));
        assert!(height(5) < 1.5, "through the hole: {}", height(5));
        assert!(
            (height(7) - 1.5).abs() < 0.05,
            "on the missing: {}",
            height(7)
        );
        assert!(height(8) > -0.1 && height(8) < 0.2, "flat: {}", height(8));
        assert!((height(9) - 0.5).abs() < 0.05, "missing: {}", height(9));
    }

    #[test]
    fn edited_shapes_collide_as_they_look() {
        // A cube that is only its floor now.
        let library = Library::new();
        let mut open = object(Shape::Cube, Body::Fixed, vec3(0.0, 2.0, 0.0));
        open.scale = Vec3::splat(4.0);
        let mut solid = library.solid(Shape::Cube).unwrap();
        let points = solid.points.clone();
        let is_floor = |face: &Vec<u32>| face.iter().all(|&point| points[point as usize].y < 0.0);
        solid.faces.retain(|face| is_floor(face));
        assert_eq!(solid.faces.len(), 1);
        open.mesh = Some(SharedSolid::new(solid));
        let mut falling = open.clone();
        falling.body = Body::Moving;
        falling.position = vec3(9.0, 5.0, 0.0);
        let ball = object(Shape::Sphere, Body::Moving, vec3(0.0, 3.0, 0.0));
        let physics = play(vec![open, ball, falling], 4.0);
        let height = |index| physics.place_at(index, 4.0).unwrap().0.y;
        assert!(
            (height(2) - 1.0).abs() < 0.05,
            "on its floor: {}",
            height(2)
        );
        assert!((height(3) - 2.0).abs() < 0.1, "flat: {}", height(3));
    }

    #[test]
    fn nothing_is_left_of_copies_that_are_gone() {
        let mut document = Document::default();
        document.objects = vec![object(Shape::Cube, Body::Moving, Vec3::Y)];
        let code = document.add_script("test", None);
        document.attach(&[0], code).unwrap();
        let mut physics = Physics::new(&document, &Library::new()).unwrap();
        for _ in 0..5 {
            physics.copy(0, 1);
            physics.remove(1);
        }
        assert_eq!((physics.surfaces.len(), physics.world.bodies.len()), (1, 1));
    }

    #[test]
    fn what_turns_pushes_others_away() {
        let mut arm = object(Shape::Cube, Body::Fixed, vec3(0.0, 0.5, 0.0));
        arm.scale = vec3(6.0, 0.6, 0.3);
        arm.turning = 90.0;
        let start = vec3(2.0, 0.5, -1.5);
        let physics = play(vec![arm, object(Shape::Cube, Body::Moving, start)], 2.0);
        assert!(physics.place_at(2, 2.0).unwrap().0.distance(start) > 0.5);
    }

    #[test]
    fn what_has_keys_pushes_others_away() {
        let mut document = Document::default();
        let clip = document.add_clip();
        let key = |time, x| Key {
            time,
            value: vec3(x, 0.5, 0.0),
            easing: Easing::Linear,
        };
        document.objects[1].tracks.push(Track {
            clip,
            property: Property::Location,
            keys: vec![key(0.0, -4.0), key(1.0, 0.0)],
        });
        let ahead = vec3(-1.5, 0.5, 0.0);
        document.add(vec![object(Shape::Cube, Body::Moving, ahead)]);
        let mut physics = Physics::new(&document, &Library::new()).unwrap();
        physics.advance(0.3);
        assert!(physics.position_at(5, 0.3).unwrap().distance(ahead) < 0.01);
        physics.advance(1.0);
        assert!(physics.position_at(5, 1.0).unwrap().x > 0.9);
    }

    #[test]
    fn the_scene_follows_with_its_lamps() {
        let mut document = Document::default();
        document.objects[1].body = Body::Moving;
        document.objects[1].position.y = 4.0;
        document.objects[2].body = Body::Moving;
        let library = Library::new();
        let mut physics = Physics::new(&document, &library).unwrap();
        let mut scene = library.scene_in_play(&document, Moves::Game, Some(&physics), None);
        for time in [0.29, 0.3] {
            physics.advance(time);
            physics.place(&mut scene, time);
        }
        let lamp = physics.place_at(2, 0.3).unwrap().0;
        assert!(lamp.y < document.objects[2].position.y - 0.3);
        assert!(scene.lights[0].at(0.3).position.distance(lamp) < 1e-4);
        let moving = scene.objects.iter().find(|object| object.motion.is_some());
        let [was, is] = [0.29, 0.3].map(|time| moving.unwrap().transform_at(time).w_axis.y);
        assert!(is < was && was < 4.0);
        // Path tracing only goes on with a picture if nothing fell since, also after a skipped frame.
        assert!(!scene.is_same_at(0.29, 0.3));
        physics.advance(0.4);
        for _ in 0..2 {
            physics.place(&mut scene, 0.4);
        }
        assert!(!scene.is_same_at(0.3, 0.4) && scene.is_same_at(0.4, 0.4));
        // Also after skipped frames, it knows where things were in the frame that was drawn last.
        let drawn = physics.place_at(1, 0.4).unwrap().0.y;
        for time in [0.42, 0.44, 0.46] {
            physics.advance(time);
            physics.place(&mut scene, time);
        }
        let moving = scene.objects.iter().find(|object| object.motion.is_some());
        assert_eq!(moving.unwrap().transform_at(0.4).w_axis.y, drawn);
        // Once everything rests, it goes on with the same picture for as long as that lasts.
        for time in [10.0, 10.02, 10.04, 10.06, 12.0] {
            physics.advance(time);
            physics.place(&mut scene, time);
        }
        assert!(scene.is_same_at(10.02, 12.0) && !scene.is_same_at(0.4, 12.0));
        // A scene in which nothing falls needs no physics.
        assert!(Physics::new(&Document::default(), &library).is_none());
    }

    #[test]
    fn sounds_know_what_is_solid_and_what_moves() {
        let object = |shape, body, position| {
            let mut new = object(shape, body, position);
            new.sound = Some(crate::sounds::ObjectSound {
                sound: Some(1),
                ..Default::default()
            });
            new
        };
        let mut document = Document::default();
        document.objects = vec![
            object(Shape::Cube, Body::Fixed, Vec3::ZERO),
            object(Shape::Cube, Body::Fixed, vec3(5.0, 0.0, 0.0)),
            object(Shape::Cube, Body::Moving, vec3(0.0, 5.0, 0.0)),
            object(Shape::Cube, Body::None, vec3(0.0, 9.0, 0.0)),
        ];
        let mut physics = Physics::new(&document, &Library::new()).unwrap();
        let count = |physics: &Physics, without, most| {
            let solids = physics.solids(without, most);
            (solids.still.len(), solids.moving.len())
        };
        assert_eq!(count(&physics, None, 9), (2, 1));
        assert_eq!(count(&physics, Some(1), 0), (1, 0));
        let before = physics.looks_of_solids(None);
        physics.advance(0.1);
        assert_eq!(physics.looks_of_solids(None), before);
        // A door that a script opens.
        physics.put(1, (vec3(5.0, 1.0, 0.0), Quat::IDENTITY));
        assert_ne!(physics.looks_of_solids(None), before);
        let solids = physics.solids(None, 9);
        assert_eq!((solids.still.len(), solids.moving.len()), (1, 2));
        physics.advance(0.3);
        let moving: Vec<_> = solids.moving.iter().map(|(handle, _)| *handle).collect();
        let places = physics.places(&moving);
        assert!(
            places
                .iter()
                .any(|(place, _)| place.distance(vec3(5.0, 1.0, 0.0)) < 0.01)
        );
        // A sound in the middle of the first cube starts on the side that is turned to the camera.
        let start = physics.outside_of(0, Vec3::ZERO, vec3(0.0, 0.0, 4.0));
        assert!((start - vec3(0.0, 0.0, 0.6)).length() < 1e-3, "{start}");
    }
}
