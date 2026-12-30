//! Says what went wrong in a game, and what to do about it.

use bevy_ecs::{
    error::{BevyError, ErrorContext},
    system::SystemParamValidationError,
};

/// What to do when a system or a command fails.
pub fn handle(mut error: BevyError, context: ErrorContext) {
    let name = context.name().shortname().to_string();
    // The error was already printed, with its line. This adds which system it was.
    if let Some(panic) = error.take_payload() {
        eprintln!("This was in the {} `{name}`.", context.kind());
        std::panic::resume_unwind(panic);
    }
    if let ErrorContext::Command { .. } = context {
        // Almost always something that two systems removed in the same frame.
        log::warn!("skipped `{name}`: {error}");
        return;
    }
    if let Some(problem) = error.downcast_ref::<SystemParamValidationError>() {
        let needs = problem.param.shortname().to_string();
        panic!("{}", missing(&name, &needs, &problem.message));
    }
    log::error!("the system `{name}` failed: {error}");
}

/// `needs` is a parameter such as `Res<Balance>`.
fn missing(system: &str, needs: &str, message: &str) -> String {
    let kind = needs
        .strip_prefix("ResMut<")
        .or_else(|| needs.strip_prefix("Res<"));
    match kind.and_then(|rest| rest.strip_suffix('>')) {
        Some(kind) => format!(
            "the system `{system}` uses `{needs}`, but the game has no `{kind}`.\n\
             help: add it before `.run()`, with `.insert({kind} {{ .. }})`, or with \
             `.tuning::<{kind}>(\"assets/file.toml\")` if its values are in a text file\n\
             help: if it can be missing, use `Option<{needs}>` instead"
        ),
        None => format!("the system `{system}` can't use `{needs}`: {message}"),
    }
}

/// Says some errors of the ECS in the words of this engine. `None` leaves them as they are.
fn explain(message: &str) -> Option<String> {
    let quoted = |after: &str, before: &str| {
        let rest = &message[message.find(after)? + after.len()..];
        Some(rest[..rest.find(before)?].trim().to_string())
    };
    if message.contains("error[B0001]") {
        let system = quoted(" in system ", " accesses component(s) ")?;
        let system = system.rsplit("::").next()?;
        let component = quoted("accesses component(s) ", "in a way")?;
        let component = component.rsplit("::").next()?.trim_end_matches([',', ' ']);
        return Some(format!(
            "two queries of the system `{system}` can reach the same `{component}`, and at least one \
             of them changes it.\n\
             help: tell them apart with something that only one of them has: \
             `Query<&mut {component}, With<Player>>` and `Query<&{component}, Without<Player>>`\n\
             help: or use one query for both"
        ));
    }
    if message.contains("error[B0002]") {
        let system = quoted(" in system ", " conflicts with")?;
        let system = system.rsplit("::").next()?;
        return Some(format!(
            "the system `{system}` asks for the same thing twice, and at least one of them can change \
             it.\n\
             help: keep only the one with `ResMut`, `EventWriter` or `State`"
        ));
    }
    None
}

/// Prints errors in the words of this engine from now on.
pub fn install() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info.payload_as_str().unwrap_or_default();
        match explain(message) {
            Some(better) => eprintln!("\nerror: {better}\n"),
            None => usual(info),
        }
    }));
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;

    fn failure(game: impl FnOnce() + std::panic::UnwindSafe) -> String {
        let error = std::panic::catch_unwind(game).expect_err("it should fail");
        let text = error.downcast_ref::<String>().cloned();
        text.unwrap_or_else(|| error.downcast_ref::<&str>().unwrap().to_string())
    }

    #[test]
    fn a_missing_resource_is_named_with_what_to_do() {
        #[derive(Resource)]
        struct Balance;
        fn shoot(_: Res<Balance>) {}
        let text = failure(|| Game::new("test").on_update(shoot).advance(0.1));
        for part in [
            "`shoot`",
            "no `Balance`",
            ".insert(Balance",
            ".tuning::<Balance>",
        ] {
            assert!(text.contains(part), "{part} is not in: {text}");
        }
    }

    #[test]
    fn two_queries_for_the_same_are_explained() {
        fn chase(_: Query<&mut Transform>, _: Query<&Transform, With<Player>>) {}
        let text = failure(|| Game::new("test").on_update(chase).advance(0.1));
        let better = super::explain(&text).expect("it should be explained");
        for part in ["`chase`", "`Transform`", "Without<Player>"] {
            assert!(better.contains(part), "{part} is not in: {better}");
        }
    }

    #[test]
    fn the_same_thing_twice_is_explained() {
        #[derive(Resource)]
        struct Score;
        fn count(_: Res<Score>, _: ResMut<Score>) {}
        let text = failure(|| {
            Game::new("test")
                .insert(Score)
                .on_update(count)
                .advance(0.1)
        });
        let better = super::explain(&text).expect("it should be explained");
        assert!(better.contains("`count`"), "{better}");
    }

    #[test]
    fn removing_something_twice_is_no_error() {
        #[derive(Component)]
        struct Enemy;
        fn remove(enemies: Query<Entity, With<Enemy>>, mut world: Commands) {
            for enemy in &enemies {
                world.entity(enemy).despawn();
                world.entity(enemy).despawn();
                world.entity(enemy).insert(Enemy);
            }
        }
        let start = |mut world: Commands| {
            world.spawn(Enemy);
        };
        Game::new("test")
            .on_start(start)
            .on_update(remove)
            .advance(0.1);
    }
}
