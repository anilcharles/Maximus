//! State machines: for the whole game with [`State`], and for one entity with [`StateMachine`].

use std::{any::TypeId, marker::PhantomData};

use bevy_ecs::{
    lifecycle::HookContext, prelude::*, schedule::ScheduleConfigs, system::ScheduleSystem,
    system::SystemParam, world::DeferredWorld,
};

use super::steps::Steps;

/// What a state can be: usually an enum with `#[derive(Clone, PartialEq)]`. The state of the whole
/// game also needs `Default`, which says how it starts.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be a state",
    label = "not usable as a state",
    note = "write `#[derive(Clone, PartialEq, Default)]` above `{Self}`, and `#[default]` above the \
            state that comes first"
)]
pub trait States: Clone + PartialEq + Send + Sync + 'static {}

#[diagnostic::do_not_recommend]
impl<S: Clone + PartialEq + Send + Sync + 'static> States for S {}

/// A state, how long it has been that, and what comes next.
struct Machine<S> {
    now: S,
    next: Option<S>,
    seconds: f32,
    entered: bool,
}

impl<S: States> Machine<S> {
    /// Its first state is only entered with the first `advance`.
    fn new(first: S) -> Self {
        Self {
            now: first.clone(),
            next: Some(first),
            seconds: 0.0,
            entered: false,
        }
    }

    fn advance(&mut self, delta: f32) {
        self.entered = self.next.is_some();
        match self.next.take() {
            Some(next) => {
                self.now = next;
                self.seconds = 0.0;
            }
            None => self.seconds += delta,
        }
    }
}

/// The state machine of one entity, such as a boss with phases. The engine keeps its clock.
///
/// ```
/// # use maximus::prelude::*;
/// #[derive(Clone, PartialEq)]
/// enum Boss { Resting, Charging }
///
/// fn think(mut bosses: Query<&mut StateMachine<Boss>>) {
///     for mut boss in &mut bosses {
///         match boss.now() {
///             Boss::Resting if boss.seconds() > 2.0 => boss.go(Boss::Charging),
///             Boss::Charging if boss.seconds() > 1.0 => boss.go(Boss::Resting),
///             _ => {}
///         }
///     }
/// }
/// # Game::new("test")
/// #     .on_start(|mut world: Commands| { world.spawn(StateMachine::new(Boss::Resting)); })
/// #     .on_update(think)
/// #     .advance(0.1);
/// ```
#[derive(Component)]
#[component(on_add = keep_time::<S>)]
pub struct StateMachine<S: States>(Machine<S>);

impl<S: States> StateMachine<S> {
    pub fn new(first: S) -> Self {
        Self(Machine::new(first))
    }

    pub fn now(&self) -> &S {
        &self.0.now
    }

    /// How long it has been in this state.
    pub fn seconds(&self) -> f32 {
        self.0.seconds
    }

    /// True during the first frame of a state, also if it went from a state to the same one.
    pub fn entered(&self) -> bool {
        self.0.entered
    }

    /// Changes to a state at the start of the next frame.
    pub fn go(&mut self, next: S) {
        self.0.next = Some(next);
    }
}

type Advance = fn(&mut World, f32);

/// What has to be called on each frame, for each type of state that is in use.
#[derive(Resource, Default)]
struct Clocks(Vec<(TypeId, Advance)>);

impl Clocks {
    fn add<T: 'static>(&mut self, advance: Advance) {
        let id = TypeId::of::<T>();
        if self.0.iter().all(|(known, _)| *known != id) {
            self.0.push((id, advance));
        }
    }
}

fn keep_time<S: States>(mut world: DeferredWorld, _: HookContext) {
    world.commands().queue(|world: &mut World| {
        let mut clocks = world.get_resource_or_init::<Clocks>();
        clocks.add::<StateMachine<S>>(|world, delta| {
            let mut machines = world.query::<&mut StateMachine<S>>();
            for mut machine in machines.iter_mut(world) {
                machine.0.advance(delta);
            }
        });
    });
}

/// The state of the whole game, and what to run when it changes.
#[derive(Resource)]
struct GameState<S: States> {
    machine: Machine<S>,
    /// False until the first state was entered.
    started: bool,
    enter: Vec<(S, Steps)>,
    exit: Vec<(S, Steps)>,
}

/// Makes the state the first time that a system or `Game` asks for it.
#[doc(hidden)]
pub struct Known<S>(PhantomData<S>);

impl<S: States + Default> FromWorld for Known<S> {
    fn from_world(world: &mut World) -> Self {
        if !world.contains_resource::<GameState<S>>() {
            world.insert_resource(GameState {
                machine: Machine::new(S::default()),
                started: false,
                enter: Vec::new(),
                exit: Vec::new(),
            });
            let mut clocks = world.get_resource_or_init::<Clocks>();
            clocks.add::<GameState<S>>(advance_game::<S>);
        }
        Self(PhantomData)
    }
}

fn advance_game<S: States>(world: &mut World, delta: f32) {
    let mut state = world.resource_mut::<GameState<S>>();
    let old = state.machine.now.clone();
    let had_started = std::mem::replace(&mut state.started, true);
    state.machine.advance(delta);
    if !state.machine.entered {
        return;
    }
    let now = state.machine.now.clone();
    if had_started {
        run_for(world, |state| &mut state.exit, &old);
    }
    // A start system can skip the first state, but may already have spawned things for it.
    if had_started || old != now {
        let mut bound = world.query::<(Entity, &OnlyDuring<S>)>();
        let leaving = bound.iter(world).filter(|(_, only)| only.0 == old);
        let leaving: Vec<_> = leaving.map(|(entity, _)| entity).collect();
        for entity in leaving {
            world.despawn(entity);
        }
    }
    run_for(world, |state| &mut state.enter, &now);
}

/// Runs what belongs to a state. The list is taken out meanwhile, because the systems in it can use
/// the state too.
fn run_for<S: States>(
    world: &mut World,
    list: fn(&mut GameState<S>) -> &mut Vec<(S, Steps)>,
    state: &S,
) {
    let mut taken = std::mem::take(list(&mut world.resource_mut::<GameState<S>>()));
    for (_, steps) in taken.iter_mut().filter(|(known, _)| known == state) {
        steps.run(world);
    }
    *list(&mut world.resource_mut::<GameState<S>>()) = taken;
}

/// Reads and changes the state of the whole game, such as `Menu`, `Playing` and `Won`.
///
/// ```
/// # use maximus::prelude::*;
/// #[derive(Clone, PartialEq, Default)]
/// enum Phase { #[default] Menu, Playing }
///
/// fn menu(input: Res<Input>, mut phase: State<Phase>) {
///     if input.just_pressed(Key::Space) {
///         phase.go(Phase::Playing);
///     }
/// }
/// # Game::new("test").during(Phase::Menu, menu).advance(0.1);
/// ```
#[derive(SystemParam)]
pub struct State<'w, 's, S: States + Default> {
    state: ResMut<'w, GameState<S>>,
    _known: Local<'s, Known<S>>,
}

impl<S: States + Default> State<'_, '_, S> {
    pub fn now(&self) -> &S {
        &self.state.machine.now
    }

    /// How long the game has been in this state.
    pub fn seconds(&self) -> f32 {
        self.state.machine.seconds
    }

    /// Changes to a state at the start of the next frame.
    pub fn go(&mut self, next: S) {
        self.state.machine.next = Some(next);
    }
}

/// Removes an entity when the game leaves this state, such as the texts of a menu.
#[derive(Component, Clone, Copy)]
pub struct OnlyDuring<S: States>(pub S);

/// Lets all state machines go on by one frame.
pub fn advance(world: &mut World, delta: f32) {
    let known = world.get_resource::<Clocks>();
    let clocks: Vec<_> = known.map_or(Vec::new(), |clocks| {
        clocks.0.iter().map(|(_, clock)| *clock).collect()
    });
    for clock in clocks {
        clock(world, delta);
    }
}

/// Systems that only run while the game is in a state.
pub fn only_during<S: States + Default>(
    world: &mut World,
    state: S,
    systems: ScheduleConfigs<ScheduleSystem>,
) -> ScheduleConfigs<ScheduleSystem> {
    Known::<S>::from_world(world);
    systems.run_if(move |game: Res<GameState<S>>| game.machine.now == state)
}

pub enum When {
    Enter,
    Exit,
}

pub fn add<S: States + Default>(
    world: &mut World,
    when: When,
    state: S,
    systems: ScheduleConfigs<ScheduleSystem>,
) {
    Known::<S>::from_world(world);
    let mut game = world.resource_mut::<GameState<S>>();
    let list = match when {
        When::Enter => &mut game.enter,
        When::Exit => &mut game.exit,
    };
    let mut steps = Steps::default();
    steps.add(systems);
    list.push((state, steps));
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;

    #[derive(Clone, PartialEq, Default, Debug)]
    enum Phase {
        #[default]
        Menu,
        Playing,
    }

    #[derive(Resource, Default)]
    struct Log(Vec<&'static str>);

    fn note(text: &'static str) -> impl Fn(ResMut<Log>) {
        move |mut log| log.0.push(text)
    }

    #[test]
    fn a_game_enters_leaves_and_stays() {
        fn start(input: Res<Input>, mut phase: State<Phase>) {
            if input.just_pressed(Key::Enter) {
                phase.go(Phase::Playing);
            }
        }
        let title = |mut world: Commands| {
            world.spawn((Text::new("Title"), OnlyDuring(Phase::Menu)));
        };
        let mut game = Game::new("test")
            .insert(Log::default())
            .on_enter(Phase::Menu, (note("enter menu"), title))
            .on_exit(Phase::Menu, note("exit menu"))
            .on_enter(Phase::Playing, note("enter playing"))
            .during(Phase::Menu, (note("menu"), start))
            .during(Phase::Playing, note("playing"));
        let texts = |game: &mut Game| {
            let world = game.world();
            world.query::<&Text>().iter(world).count()
        };
        game.advance(0.1);
        assert_eq!(texts(&mut game), 1);
        game.hold(Key::Enter);
        game.advance(0.1);
        game.advance(0.1);
        assert_eq!(texts(&mut game), 0);
        let log = &game.world().resource::<Log>().0;
        let expected = "enter menu,menu,menu,exit menu,enter playing,playing";
        assert_eq!(log.join(","), expected);
    }

    #[test]
    fn a_skipped_first_state_leaves_nothing_behind() {
        let skip = |mut world: Commands, mut phase: State<Phase>| {
            world.spawn((Text::new("Title"), OnlyDuring(Phase::Menu)));
            world.spawn((Text::new("Score"), OnlyDuring(Phase::Playing)));
            phase.go(Phase::Playing);
        };
        let mut game = Game::new("test").on_start(skip);
        game.advance(0.1);
        game.advance(0.1);
        let texts = game.all::<Text>();
        assert_eq!(texts.len(), 1);
        assert_eq!(texts[0].text, "Score");
    }

    #[test]
    fn a_machine_keeps_its_time_and_says_when_it_enters() {
        #[derive(Resource, Default)]
        struct Seen(Vec<(Phase, bool, f32)>);
        fn think(mut machines: Query<&mut StateMachine<Phase>>, mut seen: ResMut<Seen>) {
            for mut machine in &mut machines {
                seen.0
                    .push((machine.now().clone(), machine.entered(), machine.seconds()));
                if *machine.now() == Phase::Menu && machine.seconds() >= 1.0 {
                    machine.go(Phase::Playing);
                }
            }
        }
        let start = |mut world: Commands| {
            world.spawn(StateMachine::new(Phase::Menu));
        };
        let mut game = Game::new("test")
            .insert(Seen::default())
            .on_start(start)
            .on_update(think);
        for _ in 0..5 {
            game.advance(0.5);
        }
        let seen = &game.world().resource::<Seen>().0;
        let expected = [
            (Phase::Menu, true, 0.0),
            (Phase::Menu, false, 0.5),
            (Phase::Menu, false, 1.0),
            (Phase::Playing, true, 0.0),
            (Phase::Playing, false, 0.5),
        ];
        assert_eq!(seen[..], expected);
    }
}
