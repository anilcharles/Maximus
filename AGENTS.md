# Rules for AI agents that write games with Maximus

These rules are for games. To change the engine itself, read `CLAUDE.md` and `CONTRIBUTING.md` in the
engine's repository instead.

A game is data and functions. **Components** are plain structs on entities. **Systems** are plain functions
that run in every frame. **Events** carry news from one system to another. **State machines** hold what the
game or a boss is doing. **Text files** hold the numbers.

## Commands

Run these in the folder of the game. All of them must pass before you say that a change is done.

```sh
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -- --picture target/look.png --after 3 --hold W,Space   # then look at the picture
```

`cargo run` opens a window and plays until somebody closes it, so use `--picture` to see your work. It plays
the game for that many seconds with those keys held, and then saves what is on the screen.

## Rules

1. Start each file with `use maximus::prelude::*;`. Don't add `bevy` or `bevy_ecs` to `Cargo.toml`.
2. Keep data in components and logic in systems. Don't write objects with an `update` method, managers,
   or traits for kinds of enemies. A kind of enemy is a set of components.
3. Let a system do one thing. Add systems to `Game` in the order they should run.
4. Use the engine's prefabs before you write your own: `Player`, `PointLight`, `Camera`, `Bullet`, `Text`, `Sound`.
   Your own prefab is a function that returns `impl Bundle`.
5. Send an event when one system has to tell another something. Don't call systems from systems.
6. Use `State<S>` for the whole game, such as menu, playing and lost. Use `StateMachine<S>` for one entity.
   Don't use several `bool`s for it.
7. Put numbers that someone will want to tune in a file, with `#[tuning]` and `.tuning::<T>(path)`.
8. Multiply everything that happens over time by `time.delta()`.
9. Never write `unsafe`, `static mut`, `Mutex` or `Rc<RefCell<..>>`. A resource or a component does the job.
10. Test the rules of the game with `advance`. It needs no window and no graphics card.

## A whole game

```rust,no_run
use maximus::prelude::*;

/// The values in assets/game.toml. A wrong name in that file is shown on the screen.
#[tuning]
struct Balance {
    enemy_health: f32,
    enemy_speed: f32,
}

#[derive(Clone, PartialEq, Default)]
enum Phase {
    #[default]
    Playing,
    Won,
}

#[derive(Component)]
struct Enemy;

#[derive(Component)]
struct Health(f32);

#[derive(Event)]
struct EnemyDied {
    at: Vec3,
}

/// A prefab: everything that makes an enemy.
fn enemy(balance: &Balance, x: f32, z: f32) -> impl Bundle {
    (
        Enemy,
        Health(balance.enemy_health),
        Model::sphere(),
        Material::color(0.8, 0.1, 0.1),
        Transform::at(x, 0.5, z),
        Collider::ball(0.5),
    )
}

fn setup(balance: Res<Balance>, mut world: Commands) {
    let floor = Transform::default().scaled(40.0, 1.0, 40.0);
    world.spawn((Model::plane(), floor));
    world.spawn(PointLight::new(2000.0));
    world.spawn(Player);
    world.spawn(Camera::following_player(0.0, 9.0, 8.0));
    for x in [-3.0, 0.0, 3.0] {
        world.spawn(enemy(&balance, x, -8.0));
    }
}

fn chase(
    time: Res<Time>,
    balance: Res<Balance>,
    player: Single<&Transform, With<Player>>,
    // `Without<Player>` says that this can't be the same entity as the player above.
    mut enemies: Query<&mut Transform, (With<Enemy>, Without<Player>)>,
) {
    for mut enemy in &mut enemies {
        let way = (player.position - enemy.position).normalize_or_zero();
        enemy.position += way * balance.enemy_speed * time.delta();
    }
}

fn shoot(
    input: Res<Input>,
    player: Single<(Entity, &Transform), With<Player>>,
    mut world: Commands,
) {
    if input.just_pressed(Key::Space) {
        let (player, at) = *player;
        world.spawn(Bullet::fire(player, at.position, at.forward() * 30.0, 10.0));
    }
}

fn apply_damage(
    mut hits: EventReader<Damage>,
    mut enemies: Query<(&mut Health, &Transform), With<Enemy>>,
    mut died: EventWriter<EnemyDied>,
    mut world: Commands,
) {
    for hit in hits.read() {
        if let Ok((mut health, at)) = enemies.get_mut(hit.target) {
            let was_alive = health.0 > 0.0;
            health.0 -= hit.amount;
            // Two bullets can hit in one frame, but an enemy dies once.
            if was_alive && health.0 <= 0.0 {
                died.send(EnemyDied { at: at.position });
                world.entity(hit.target).despawn();
            }
        }
    }
}

fn flash(mut died: EventReader<EnemyDied>, mut world: Commands) {
    for enemy in died.read() {
        let light = PointLight::new(3000.0).color(1.0, 0.4, 0.1);
        world.spawn((light, Transform::from_position(enemy.at), RemoveAfter(0.2)));
    }
}

fn check_win(enemies: Query<&Enemy>, mut phase: State<Phase>) {
    if enemies.is_empty() {
        phase.go(Phase::Won);
    }
}

fn show_win(mut world: Commands) {
    world.spawn(Text::new("You won").at(Place::Center).size(56.0));
}

fn main() {
    Game::new("Small Game")
        .tuning::<Balance>("assets/game.toml")
        .on_start(setup)
        .during(Phase::Playing, (chase, shoot, apply_damage, flash, check_win))
        .on_enter(Phase::Won, show_win)
        .run();
}
```

With this in `assets/game.toml`:

```toml
enemy_health = 30.0
enemy_speed = 2.0
```

## A test

```rust
use maximus::prelude::*;

fn setup(mut world: Commands) {
    world.spawn(Player);
}

let mut game = Game::new("Test").on_start(setup);
game.hold(Key::W);
for _ in 0..60 {
    game.advance(1.0 / 60.0);
}
assert!(game.all::<Transform>()[0].position.z < -4.0);
```

In a game, put the `Game` in a function that both `main` and the tests call, and write
`game().run()` in `main`.

## What a system can ask for

| Parameter | What it is |
|---|---|
| `mut world: Commands` | Spawn, change and despawn entities. It happens before the next system runs |
| `mut all: Query<(&A, &mut B), With<C>>` | Every entity that has these components |
| `one: Single<&A, With<B>>` | The only such entity. The system is skipped if there is none, or more than one |
| `time: Res<Time>` | `delta()` and `elapsed()`, in seconds |
| `input: Res<Input>` | `pressed`, `just_pressed`, `clicking`, `just_clicked`, `direction`, `pointer_at_height` |
| `values: Res<T>`, `ResMut<T>` | The one `T` from `.insert(..)` or `.tuning::<T>(..)` |
| `mut news: EventReader<E>` | `for event in news.read()` |
| `mut news: EventWriter<E>` | `news.send(E { .. })` |
| `mut phase: State<S>` | `now()`, `seconds()`, `go(next)` |
| `mut count: Local<T>` | A value that only this system has |

## Mistakes to avoid

| Mistake | Instead |
|---|---|
| `fn walk(player: &mut Transform)` | `fn walk(mut players: Query<&mut Transform, With<Player>>)` |
| `.on_update(walk())` | `.on_update(walk)` |
| Two queries that can both reach a `Transform`, one of them with `&mut` | Add `Without<Player>` to one of them |
| `#[derive(Component)]` is missing, and the error names a whole tuple | Look for the struct in the tuple that lacks it |
| Reading a state right after `go()` | It changes at the start of the next frame |
| `spawn_batch` with a prefab function | A `for` loop with `spawn` |
| `Sound` on an entity that is despawned in the same moment | Spawn the sound on its own, with a `Transform` and `RemoveAfter(2.0)` |
| Expecting `Bullet` or `Damage` to remove health | The game does that, as in `apply_damage` above |

## Units and directions

1 is a meter, seconds are seconds, and angles in `turn` are degrees. Y is up, and `forward()` is -z before
something is turned. Colors go from 0 to 1. A lamp of 800 is like a bright household bulb.
