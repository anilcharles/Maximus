//! What games are written with. `docs/WRITING_GAMES.md` explains it, and `prelude` has all of it.

mod draw;
mod errors;
mod events;
mod files;
mod input;
mod prefabs;
pub(crate) mod project;
mod states;
mod steps;
mod window;

use std::path::Path;

use bevy_ecs::{
    change_detection::Tick, error::FallbackErrorHandler, message::MessageRegistry, prelude::*,
    schedule::IntoScheduleConfigs,
};

use crate::{camera::Camera, document, scene::Scene, simulation::Simulation};
use draw::Drawing;
use files::{Files, SceneFile, Tuning};
use glam::Vec3;
use input::{Input, Key};
use states::{States, When};
use steps::{Steps, Systems};

/// Everything that a game needs: `use maximus::prelude::*;`
pub mod prelude {
    pub use super::{
        Game, Time,
        events::{Event, EventReader, EventWriter},
        files::Tuning,
        input::{Input, Key},
        prefabs::{
            Bullet, Camera, Collider, Damage, Material, Model, Place, Player, PointLight,
            RemoveAfter, Sound, Text, Transform, Velocity, Walk,
        },
        states::{OnlyDuring, State, StateMachine, States},
        steps::Systems,
    };
    pub use crate::document::World as Sky;
    // The derives need to find it by this name.
    #[doc(hidden)]
    pub use bevy_ecs;
    pub use bevy_ecs::prelude::{
        Added, Bundle, Changed, Commands, Component, Entity, Has, IntoScheduleConfigs, Local, Name,
        Or, Query, Res, ResMut, Resource, Single, With, Without, World,
    };
    pub use glam::{EulerRot, Quat, Vec2, Vec3, vec2, vec3};
    pub use maximus_macros::{Event, tuning};
}

/// How much time has passed. Use it as `Res<Time>`.
#[derive(Resource, Clone, Copy, Default, Debug)]
pub struct Time {
    delta: f32,
    elapsed: f32,
}

impl Time {
    /// The seconds since the last frame. Multiply speeds with it, so that a game is equally fast on
    /// every computer.
    pub fn delta(&self) -> f32 {
        self.delta
    }

    /// The seconds since the game started.
    pub fn elapsed(&self) -> f32 {
        self.elapsed
    }
}

/// A game: what is in it, and the systems that run it.
///
/// Systems are plain functions. What they need is in their parameters. They run in the order they are
/// written here, also those in one call, such as `.on_update((steer, shoot))`.
///
/// ```no_run
/// use maximus::prelude::*;
///
/// fn setup(mut world: Commands) {
///     world.spawn(Model::cube());
///     world.spawn(PointLight::new(800.0));
/// }
///
/// fn turn(time: Res<Time>, mut cubes: Query<&mut Transform, With<Model>>) {
///     for mut cube in &mut cubes {
///         cube.turn(90.0 * time.delta());
///     }
/// }
///
/// fn main() {
///     Game::new("My Game").on_start(setup).on_update(turn).run();
/// }
/// ```
#[must_use = "a game does nothing until `.run()`"]
pub struct Game {
    title: String,
    /// The world of the game, and the copy of it that is drawn.
    simulation: Simulation,
    /// Only made when something is drawn.
    drawing: Option<Drawing>,
    start: Steps,
    /// What the engine does before and after the game's own systems.
    before: Steps,
    update: Steps,
    after: Steps,
    started: bool,
    events_checked: Tick,
}

impl Game {
    pub fn new(title: impl Into<String>) -> Self {
        let sky = document::World::default().sky();
        let nothing = Scene::new("game", move |_| sky, |_| Camera::new(Vec3::Y, Vec3::ZERO));
        let mut simulation = Simulation::new(&nothing, 0.0);
        let world = simulation.world();
        world.insert_resource(FallbackErrorHandler(errors::handle));
        world.init_resource::<Time>();
        world.init_resource::<Input>();
        world.init_resource::<Files>();
        world.init_resource::<MessageRegistry>();
        let mut before = Steps::default();
        before.add(prefabs::remove_old.into_configs());
        before.add(prefabs::walk.into_configs());
        before.add((prefabs::fly, prefabs::drift).chain());
        let mut after = Steps::default();
        after.add(prefabs::follow.into_configs());
        Self {
            title: title.into(),
            events_checked: world.change_tick(),
            simulation,
            drawing: None,
            start: Steps::default(),
            before,
            update: Steps::default(),
            after,
            started: false,
        }
    }

    /// Runs systems once, before the first frame.
    pub fn on_start<M>(mut self, systems: impl Systems<M>) -> Self {
        self.start.add(systems.configs());
        self
    }

    /// Runs systems in every frame.
    pub fn on_update<M>(mut self, systems: impl Systems<M>) -> Self {
        self.update.add(systems.configs());
        self
    }

    /// Runs systems in every frame while the game is in a state.
    pub fn during<S: States + Default, M>(mut self, state: S, systems: impl Systems<M>) -> Self {
        let systems = states::only_during(self.world(), state, systems.configs());
        self.update.add(systems);
        self
    }

    /// Runs systems once, each time the game comes into a state.
    pub fn on_enter<S: States + Default, M>(mut self, state: S, systems: impl Systems<M>) -> Self {
        states::add(self.world(), When::Enter, state, systems.configs());
        self
    }

    /// Runs systems once, each time the game leaves a state.
    pub fn on_exit<S: States + Default, M>(mut self, state: S, systems: impl Systems<M>) -> Self {
        states::add(self.world(), When::Exit, state, systems.configs());
        self
    }

    /// Adds something that there is one of in the game, such as the score. Systems use it as
    /// `Res<Score>`, or `ResMut<Score>` to change it.
    pub fn insert(mut self, resource: impl Resource) -> Self {
        self.world().insert_resource(resource);
        self
    }

    /// Reads values from a TOML file, and again whenever it changes. Systems use them as
    /// `Res<Balance>`.
    #[track_caller]
    pub fn tuning<T: Tuning>(mut self, path: impl AsRef<Path>) -> Self {
        self.watch(path.as_ref(), Box::new(files::read_tuning::<T>));
        self
    }

    /// Adds a scene that was saved in the editor. Its objects have the `Name` they have there. When
    /// the file changes, the game changes too.
    #[track_caller]
    pub fn scene(mut self, path: impl AsRef<Path>) -> Self {
        let mut scene = SceneFile::default();
        let read = move |world: &mut World, path: &Path| scene.read(world, path);
        self.watch(path.as_ref(), Box::new(read));
        self
    }

    #[track_caller]
    fn watch(&mut self, path: &Path, read: files::Read) {
        if let Err(error) = Files::watch(self.world(), path, read) {
            panic!("{error}");
        }
    }

    /// Opens a window and plays until it is closed.
    ///
    /// The game understands a few options, such as `--picture out.png`: see `--help`.
    pub fn run(self) {
        window::run(self);
    }

    /// Plays one frame of this many seconds, without a window. For tests.
    ///
    /// ```
    /// # use maximus::prelude::*;
    /// let mut game = Game::new("Test").on_start(|mut world: Commands| {
    ///     world.spawn(Player);
    /// });
    /// game.hold(Key::D);
    /// for _ in 0..60 {
    ///     game.advance(1.0 / 60.0);
    /// }
    /// assert!(game.all::<Transform>()[0].position.x > 4.0);
    /// ```
    pub fn advance(&mut self, seconds: f32) {
        let world = self.simulation.world();
        world.clear_trackers();
        let mut time = world.resource_mut::<Time>();
        time.delta = seconds;
        time.elapsed += seconds;
        Files::update(world, false);
        self.forget_events();
        let world = self.simulation.world();
        if !self.started {
            self.started = true;
            self.start.run(world);
        }
        states::advance(world, seconds);
        self.before.run(world);
        self.update.run(world);
        self.after.run(world);
        world.resource_mut::<Input>().end_frame();
    }

    /// Says what everything looks like now. The next update of `simulation` copies it for the renderer.
    fn show(&mut self) {
        let simulation = &mut self.simulation;
        let drawing = self.drawing.get_or_insert_with(|| Drawing::new(simulation));
        drawing.update(simulation);
    }

    /// Makes a copy of what everything looks like now, for a renderer without a window.
    fn draw(&mut self) {
        self.show();
        let time = self.world().resource::<Time>().elapsed;
        self.simulation.update(time);
    }

    /// Drops the events that every system had the chance to see.
    fn forget_events(&mut self) {
        let last = self.events_checked;
        let world = self.simulation.world();
        world.resource_scope(|world, mut registry: Mut<MessageRegistry>| {
            registry.run_updates(world, last);
        });
        self.events_checked = world.change_tick();
    }

    /// Everything in the game, to look at or change it in a test.
    pub fn world(&mut self) -> &mut World {
        self.simulation.world()
    }

    /// A copy of every component of a type. For tests.
    ///
    /// ```
    /// # use maximus::prelude::*;
    /// # let mut game = Game::new("Test").on_start(|mut world: Commands| {
    /// #     world.spawn(Text::new("You lost"));
    /// # });
    /// game.advance(0.1);
    /// assert!(game.all::<Text>().iter().any(|text| text.text == "You lost"));
    /// ```
    pub fn all<C: Component + Clone>(&mut self) -> Vec<C> {
        let world = self.world();
        world.query::<&C>().iter(world).cloned().collect()
    }

    /// Holds a key down, as if the player did it. For tests.
    pub fn hold(&mut self, key: Key) {
        self.world().resource_mut::<Input>().press(key);
    }

    /// Lets go of a key. For tests.
    pub fn release(&mut self, key: Key) {
        self.world().resource_mut::<Input>().release(key);
    }

    /// Reads files that changed right away, instead of a moment later. For tests.
    pub fn reload_files(&mut self) {
        Files::update(self.world(), true);
    }
}
