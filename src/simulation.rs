//! The game world: entities are numbers, components are plain data, and systems are functions.
//!
//! `bevy_ecs` runs the systems. A system with a lot to do spreads its work over all cores with
//! `par_iter`, which is the engine's job system. The systems themselves take turns, because most
//! are far shorter than the time it takes to wake up another core.
//!
//! A game's own systems aren't in here. `crate::game` runs them before each update.
//!
//! The renderer never sees the world. At the end of every update, systems copy what is drawn
//! into a `Snapshot`, and only that is given to the renderer.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use bevy_ecs::{
    batching::BatchingStrategy,
    change_detection::DetectChanges,
    prelude::*,
    schedule::{IntoScheduleConfigs, ScheduleLabel, SingleThreadedExecutor},
};
use bevy_tasks::{ComputeTaskPool, TaskPool};
use glam::{Mat4, Vec3};

use crate::scene::{self, Light, Material, MaterialKeys, Scene, Sky, SkyAt};

/// Where an entity is, how it is turned and how large it is.
#[derive(Component, Clone, Copy, PartialEq, Debug, Default)]
pub struct Place(pub Mat4);

/// What an entity looks like: places in the scene's lists of meshes and materials.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
#[require(Place, Slot)]
pub struct Shape {
    pub mesh: usize,
    pub material: usize,
}

/// Moves an entity the way its object in the scene does.
#[derive(Component, Clone)]
pub struct Moves(scene::Object);

/// An entity that shines in every direction.
#[derive(Component, Clone, Copy, PartialEq, Debug)]
pub struct Lamp {
    pub position: Vec3,
    /// The light at distance d is `color / d²`.
    pub color: Vec3,
    /// Beyond this distance it lights nothing.
    pub range: f32,
}

/// Changes a lamp the way its light in the scene does.
#[derive(Component, Clone)]
pub struct LampMoves(Light);

/// Where an entity is in `Snapshot::objects`. Remove it together with `Shape`.
#[derive(Component, Clone, Copy, Default)]
pub struct Slot(Option<usize>);

/// Seconds since the scene started.
#[derive(Resource, Clone, Copy, Default)]
pub struct Clock {
    pub time: f32,
}

/// What `Shape::material` chooses from.
#[derive(Resource)]
pub struct Materials(pub Vec<Material>);

/// The materials that are different at other times.
#[derive(Resource)]
struct MaterialMoves(Vec<(usize, MaterialKeys)>);

/// The light from far away, now and at other times.
#[derive(Resource)]
pub struct Surroundings {
    pub sky: Sky,
    keys: SkyAt,
}

/// The parts of an update, in order.
#[derive(SystemSet, Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Step {
    /// What the scene does by itself.
    Motion,
    /// What the engine adds. The systems of games run before all of this, in `crate::game`.
    Game,
    /// Copying what is drawn for the renderer.
    Copy,
}

#[derive(ScheduleLabel, Clone, PartialEq, Eq, Hash, Debug)]
struct Update;

/// One object to draw.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Instance {
    pub mesh: usize,
    pub material: usize,
    pub model: Mat4,
    /// Where it was a step earlier. Only kept up to date in steps that change the object, or the
    /// order of all objects.
    pub previous: Mat4,
}

/// A copy of everything in the world that is drawn. The renderer gets nothing else.
#[derive(Resource)]
pub struct Snapshot {
    /// Different for every simulation.
    pub id: u64,
    /// Counts the updates.
    pub step: u64,
    /// The last step in which `objects` got another order or length.
    pub layout_step: u64,
    /// In order of mesh, so that all objects with one mesh are drawn together.
    pub objects: Vec<Instance>,
    /// The last step in which each object changed.
    pub changed: Vec<u64>,
    pub lamps: Vec<Lamp>,
    pub lamps_step: u64,
    pub materials: Vec<Material>,
    pub materials_step: u64,
    pub sky: Sky,
}

/// A world and the systems that change it.
pub struct Simulation {
    world: World,
    update: Schedule,
}

impl Simulation {
    /// A world with everything that is in the scene, as it is at `time`.
    pub fn new(scene: &Scene, time: f32) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        // The threads that `par_iter` spreads work over. There is one set for the whole program.
        ComputeTaskPool::get_or_init(TaskPool::default);
        let mut world = World::new();
        world.insert_resource(Clock { time });
        world.insert_resource(Materials(scene.materials.clone()));
        world.insert_resource(MaterialMoves(scene.changing_materials.clone()));
        world.insert_resource(Surroundings {
            sky: (scene.sky)(time),
            keys: scene.sky.clone(),
        });
        world.insert_resource(Snapshot {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            step: 0,
            layout_step: 0,
            objects: Vec::new(),
            changed: Vec::new(),
            lamps: Vec::new(),
            lamps_step: 0,
            materials: Vec::new(),
            materials_step: 0,
            sky: (scene.sky)(time),
        });
        for object in &scene.objects {
            let shape = Shape {
                mesh: object.mesh,
                material: object.material,
            };
            let mut entity = world.spawn((Place(object.transform_at(time)), shape));
            if object.motion.is_some() {
                entity.insert(Moves(object.clone()));
            }
        }
        for light in &scene.lights {
            let mut entity = world.spawn(Lamp::from(&light.at(time)));
            if light.changes() {
                entity.insert(LampMoves(light.clone()));
            }
        }
        let mut update = Schedule::new(Update);
        // One system after the other: handing these short ones to other cores takes far longer than
        // running them. Systems with a lot to do spread it over all cores with `par_iter`.
        update.set_executor(SingleThreadedExecutor::new());
        update.configure_sets((Step::Motion, Step::Game, Step::Copy).chain());
        update.add_systems(
            (move_objects, move_lamps, change_materials, change_sky).in_set(Step::Motion),
        );
        update.add_systems(
            (
                next_step,
                (copy_objects, copy_lamps, copy_materials, copy_sky).chain(),
            )
                .chain()
                .in_set(Step::Copy),
        );
        update.run(&mut world);
        Self { world, update }
    }

    /// Moves everything to where it is at `time`, and makes a new copy.
    pub fn update(&mut self, time: f32) {
        self.world.insert_resource(Clock { time });
        self.update.run(&mut self.world);
        // Forgets removed entities that every system has heard of.
        self.world.clear_trackers();
    }

    pub fn snapshot(&self) -> &Snapshot {
        self.world.resource::<Snapshot>()
    }

    /// Changes the light from far away, until it is changed again.
    pub fn set_sky(&mut self, sky: Sky) {
        self.world.insert_resource(Surroundings {
            sky,
            keys: Arc::new(move |_| sky),
        });
    }

    /// For spawning and changing entities between updates.
    pub fn world(&mut self) -> &mut World {
        &mut self.world
    }

    /// For adding systems of the engine. Those of games are added to `crate::prelude::Game`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn schedule(&mut self) -> &mut Schedule {
        &mut self.update
    }
}

impl From<&Light> for Lamp {
    fn from(light: &Light) -> Self {
        Self {
            position: light.position,
            color: light.color,
            range: light.range,
        }
    }
}

fn move_objects(clock: Res<Clock>, mut objects: Query<(&Moves, &mut Place)>) {
    // Fewer than this on a core would not be worth waking it up for.
    let batches = BatchingStrategy::new().min_batch_size(512);
    let objects = objects.par_iter_mut().batching_strategy(batches);
    objects.for_each(|(moves, mut place)| {
        place.set_if_neq(Place(moves.0.transform_at(clock.time)));
    });
}

fn move_lamps(clock: Res<Clock>, mut lamps: Query<(&LampMoves, &mut Lamp)>) {
    for (moves, mut lamp) in &mut lamps {
        lamp.set_if_neq(Lamp::from(&moves.0.at(clock.time)));
    }
}

fn change_materials(clock: Res<Clock>, moves: Res<MaterialMoves>, materials: ResMut<Materials>) {
    if !moves.0.is_empty() {
        let materials = materials.into_inner();
        for (index, keys) in &moves.0 {
            materials.0[*index] = keys(clock.time);
        }
    }
}

fn change_sky(clock: Res<Clock>, mut surroundings: ResMut<Surroundings>) {
    let sky = (surroundings.keys)(clock.time);
    if surroundings.sky != sky {
        surroundings.sky = sky;
    }
}

fn next_step(mut snapshot: ResMut<Snapshot>) {
    snapshot.step += 1;
}

fn copy_objects(
    mut snapshot: ResMut<Snapshot>,
    mut removed: RemovedComponents<Shape>,
    mut objects: Query<(Entity, Ref<Place>, Ref<Shape>, &mut Slot)>,
) {
    let snapshot = &mut *snapshot;
    let step = snapshot.step;
    let mut same_layout = removed.read().count() == 0;
    for (_, place, shape, slot) in &objects {
        if !place.is_changed() && !shape.is_changed() {
            continue;
        }
        let known = slot.0.map(|slot| (slot, &mut snapshot.objects[slot]));
        match known {
            Some((slot, known)) if known.mesh == shape.mesh => {
                known.previous = known.model;
                known.model = place.0;
                known.material = shape.material;
                snapshot.changed[slot] = step;
            }
            _ => same_layout = false,
        }
    }
    if same_layout {
        return;
    }
    let mut order: Vec<_> = (objects.iter())
        .map(|(entity, _, shape, _)| (shape.mesh, entity))
        .collect();
    // Entities themselves sort from the newest to the oldest.
    order.sort_unstable_by_key(|(mesh, entity)| (*mesh, entity.index_u32()));
    let old = std::mem::take(&mut snapshot.objects);
    let before = |slot: usize| {
        let moved = snapshot.changed[slot] == step;
        let known: &Instance = &old[slot];
        if moved { known.previous } else { known.model }
    };
    snapshot.objects.reserve(order.len());
    for (index, (_, entity)) in order.iter().enumerate() {
        let Ok((_, place, shape, mut slot)) = objects.get_mut(*entity) else {
            continue;
        };
        snapshot.objects.push(Instance {
            mesh: shape.mesh,
            material: shape.material,
            model: place.0,
            previous: slot.0.map_or(place.0, before),
        });
        slot.0 = Some(index);
    }
    snapshot.changed.clear();
    snapshot.changed.resize(snapshot.objects.len(), step);
    snapshot.layout_step = step;
}

/// In the order in which they were added.
fn copy_lamps(mut snapshot: ResMut<Snapshot>, lamps: Query<(Entity, &Lamp)>) {
    let mut now: Vec<_> = lamps.iter().collect();
    now.sort_unstable_by_key(|(entity, _)| entity.index_u32());
    if !snapshot.lamps.iter().eq(now.iter().map(|(_, lamp)| *lamp)) {
        snapshot.lamps_step = snapshot.step;
        snapshot.lamps.clear();
        snapshot.lamps.extend(now.iter().map(|(_, lamp)| **lamp));
    }
}

fn copy_materials(mut snapshot: ResMut<Snapshot>, materials: Res<Materials>) {
    if materials.is_changed() {
        snapshot.materials_step = snapshot.step;
        snapshot.materials.clone_from(&materials.0);
    }
}

fn copy_sky(mut snapshot: ResMut<Snapshot>, surroundings: Res<Surroundings>) {
    snapshot.sky = surroundings.sky;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes;

    fn place(x: f32) -> Place {
        Place(Mat4::from_translation(Vec3::X * x))
    }

    fn shape(mesh: usize) -> Shape {
        Shape { mesh, material: 0 }
    }

    fn empty() -> Simulation {
        let mut scene = scenes::by_name("demo").unwrap();
        scene.objects.clear();
        Simulation::new(&scene, 0.0)
    }

    /// The order matters for path tracing, which goes through the scene's own list.
    #[test]
    fn the_copy_is_the_scene_at_that_time() {
        for (name, ..) in scenes::SCENES {
            let scene = scenes::by_name(name).unwrap();
            let mut simulation = Simulation::new(&scene, 0.0);
            for time in [0.0, 1.5] {
                simulation.update(time);
                let copy = simulation.snapshot();
                assert_eq!(copy.objects.len(), scene.objects.len());
                for (instance, object) in copy.objects.iter().zip(&scene.objects) {
                    assert_eq!(instance.mesh, object.mesh);
                    assert_eq!(instance.material, object.material);
                    assert_eq!(instance.model, object.transform_at(time));
                }
                let lamps: Vec<_> = (scene.lights.iter())
                    .map(|light| Lamp::from(&light.at(time)))
                    .collect();
                assert_eq!(copy.lamps, lamps);
                assert!(copy.sky == (scene.sky)(time));
            }
        }
    }

    #[test]
    fn only_what_moves_counts_as_changed() {
        let mut simulation = empty();
        let still = simulation.world().spawn((place(0.0), shape(0))).id();
        let moving = simulation.world().spawn((place(1.0), shape(0))).id();
        simulation.update(0.0);
        let added = simulation.snapshot().step;
        *simulation.world().get_mut::<Place>(moving).unwrap() = place(2.0);
        simulation.update(0.0);
        let copy = simulation.snapshot();
        assert_eq!(copy.layout_step, added);
        assert_eq!(copy.changed, [added, copy.step]);
        assert_eq!(copy.objects[1].previous, place(1.0).0);
        assert_eq!(copy.objects[1].model, place(2.0).0);
        assert!(simulation.world().get_entity(still).is_ok());
    }

    #[test]
    fn objects_can_come_and_go_while_others_move() {
        let mut simulation = empty();
        let world = simulation.world();
        let first = world.spawn((place(0.0), shape(1))).id();
        let second = world.spawn((place(1.0), shape(1))).id();
        simulation.update(0.0);
        let world = simulation.world();
        world.despawn(first);
        world.spawn((place(5.0), shape(0)));
        *world.get_mut::<Place>(second).unwrap() = place(2.0);
        simulation.update(0.0);
        let copy = simulation.snapshot();
        assert_eq!(copy.layout_step, copy.step);
        let meshes: Vec<_> = copy.objects.iter().map(|object| object.mesh).collect();
        assert_eq!(meshes, [0, 1]);
        // Something new comes from nowhere, and the other one from where it was.
        assert_eq!(copy.objects[0].previous, place(5.0).0);
        assert_eq!(copy.objects[1].previous, place(1.0).0);
        // An object that stands still again no longer comes from anywhere else.
        simulation.world().spawn((place(6.0), shape(0)));
        simulation.update(0.0);
        assert_eq!(simulation.snapshot().objects[2].previous, place(2.0).0);
    }

    #[test]
    fn a_game_can_add_systems() {
        fn push(mut objects: Query<&mut Place>) {
            for mut object in &mut objects {
                object.0.w_axis.x += 1.0;
            }
        }
        let mut simulation = empty();
        simulation.world().spawn((place(0.0), shape(0)));
        simulation.schedule().add_systems(push.in_set(Step::Game));
        simulation.update(0.0);
        assert_eq!(simulation.snapshot().objects[0].model, place(1.0).0);
    }
}
