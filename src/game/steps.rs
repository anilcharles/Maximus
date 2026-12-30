//! The order that systems run in.

use bevy_ecs::{
    prelude::*,
    schedule::{
        IntoScheduleConfigs, ScheduleConfigs, ScheduleLabel, SingleThreadedExecutor, SystemSet,
    },
    system::ScheduleSystem,
};

#[derive(SystemSet, Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Step(usize);

#[derive(ScheduleLabel, Clone, PartialEq, Eq, Hash, Debug)]
struct Label;

/// One system or several, for `Game::on_update` and the like: `move_player`, or `(move_player, shoot)`.
#[diagnostic::on_unimplemented(
    message = "this is not a system, or one of its parameters is not something a system can ask for",
    label = "not a system",
    note = "a system is a function whose parameters are each one of these: `Commands`, `Query<..>`, \
            `Single<..>`, `Res<..>`, `ResMut<..>`, `Local<..>`, `EventReader<..>`, `EventWriter<..>` or \
            `State<..>`",
    note = "a component is reached with a query: `mut players: Query<&mut Transform, With<Player>>` \
            instead of `player: &mut Transform`",
    note = "write the name of the function without `()`, and put several in brackets: \
            `.on_update((walk, shoot))`"
)]
pub trait Systems<M> {
    #[doc(hidden)]
    fn configs(self) -> ScheduleConfigs<ScheduleSystem>;
}

#[diagnostic::do_not_recommend]
impl<M, T: IntoScheduleConfigs<ScheduleSystem, M>> Systems<M> for T {
    fn configs(self) -> ScheduleConfigs<ScheduleSystem> {
        self.into_configs()
    }
}

/// Systems that run in the order they were added in.
pub struct Steps {
    schedule: Schedule,
    count: usize,
}

impl Default for Steps {
    fn default() -> Self {
        let mut schedule = Schedule::new(Label);
        // Systems of a game are short. Handing them to other threads took longer than running them, in
        // games with 10 and with 10,000 enemies: see docs/API_DECISION.md. A system with a lot to do
        // can still use all cores with `par_iter_mut`.
        schedule.set_executor(SingleThreadedExecutor::new());
        Self { schedule, count: 0 }
    }
}

/// `chain` alone orders the groups in a group, but not what is in them.
fn in_order(systems: ScheduleConfigs<ScheduleSystem>) -> ScheduleConfigs<ScheduleSystem> {
    match systems {
        ScheduleConfigs::Configs {
            configs,
            collective_conditions,
            metadata,
        } => ScheduleConfigs::Configs {
            configs: configs.into_iter().map(in_order).collect(),
            collective_conditions,
            metadata,
        }
        .chain(),
        single => single,
    }
}

impl Steps {
    pub fn add(&mut self, systems: ScheduleConfigs<ScheduleSystem>) {
        let step = Step(self.count);
        self.schedule.add_systems(in_order(systems).in_set(step));
        if let Some(last) = self.count.checked_sub(1) {
            self.schedule.configure_sets(step.after(Step(last)));
        }
        self.count += 1;
    }

    pub fn run(&mut self, world: &mut World) {
        self.schedule.run(world);
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;

    #[test]
    fn groups_in_groups_run_in_the_written_order() {
        #[derive(Resource, Default)]
        struct Log(Vec<u32>);
        fn note(number: u32) -> impl Fn(ResMut<Log>) {
            move |mut log| log.0.push(number)
        }
        fn add(mut world: Commands) {
            world.spawn(Name::new("new"));
        }
        fn count(names: Query<&Name>, mut log: ResMut<Log>) {
            log.0.push(names.iter().len() as u32);
        }
        let mut game = Game::new("test").insert(Log::default()).on_update((
            (add, count, note(2), note(3)),
            (note(4), (note(5), note(6)), note(7)).run_if(|| true),
        ));
        game.advance(0.1);
        assert_eq!(game.world().resource::<Log>().0, [1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn one_system_can_use_all_cores() {
        fn sink(mut all: Query<&mut Transform>) {
            all.par_iter_mut().for_each(|mut at| at.position.y -= 1.0);
        }
        let mut game = Game::new("test")
            .on_update(sink)
            .on_start(|mut world: Commands| {
                for _ in 0..5_000 {
                    world.spawn(Transform::default());
                }
            });
        game.advance(0.1);
        let all = game.all::<Transform>();
        assert_eq!(all.len(), 5_000);
        assert!(all.iter().all(|at| at.position.y == -1.0));
    }
}
