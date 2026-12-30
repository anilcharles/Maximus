//! The order that systems run in.

use bevy_ecs::{
    prelude::*,
    schedule::{ScheduleConfigs, ScheduleLabel, SingleThreadedExecutor, SystemSet},
    system::ScheduleSystem,
};

#[derive(SystemSet, Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Step(usize);

#[derive(ScheduleLabel, Clone, PartialEq, Eq, Hash, Debug)]
struct Label;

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

impl Steps {
    pub fn add(&mut self, systems: ScheduleConfigs<ScheduleSystem>) {
        let step = Step(self.count);
        self.schedule.add_systems(systems.chain().in_set(step));
        if let Some(last) = self.count.checked_sub(1) {
            self.schedule.configure_sets(step.after(Step(last)));
        }
        self.count += 1;
    }

    pub fn run(&mut self, world: &mut World) {
        self.schedule.run(world);
    }
}
