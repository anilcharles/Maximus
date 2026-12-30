# Writing games

This page takes you from an empty folder to a small game. You need [Rust](https://rustup.rs), a C++
compiler, and a little practice in Rust. On Linux you also need `libasound2-dev` (`alsa-lib-devel` on Fedora),
and whoever plays your game needs the ALSA library, which most desktops have.

## Start

In the folder of the engine:

```sh
cargo run --release -- new ../my_game
cd ../my_game
cargo run
```

This makes a small game in which you walk around and collect coins. The first build takes minutes, because it
builds the engine too. After that only your game is built again.

The folder has these files:

| File | What is in it |
|---|---|
| `src/main.rs` | The game |
| `assets/game.toml` | Its numbers. Change them while the game runs |
| `AGENTS.md` | Rules for AI agents. `CLAUDE.md` tells Claude Code to read it |
| `Cargo.toml` | The name of the game and what it is built with |

The engine has four more games to read and change:

```sh
cargo run --example hello_cube   # the smallest one
cargo run --example shooter      # a menu, enemies, a score
cargo run --example boss_fight   # a boss with phases
cargo run --example last_light   # a maze from the editor, walls, and proven rules
```

## The idea

```rust,no_run
use maximus::prelude::*;

#[derive(Component)]
struct Health(f32);

fn setup(mut world: Commands) {
    world.spawn((Player, Health(100.0), Model::load("soldier.glb")));
    world.spawn(PointLight::new(800.0));
}

fn apply_damage(mut hits: EventReader<Damage>, mut targets: Query<&mut Health>) {
    for hit in hits.read() {
        if let Ok(mut health) = targets.get_mut(hit.target) {
            health.0 = (health.0 - hit.amount).max(0.0);
        }
    }
}

fn main() {
    Game::new("My Game")
        .on_start(setup)
        .on_update(apply_damage)
        .run();
}
```

- Everything in the game is an **entity**. An entity has no code. It is only a set of components.
- A **component** is a struct with data, such as `Health`.
- A **system** is a function. Its parameters say what it needs, and the engine brings it. `apply_damage` asks for
  the damage that was done and for everything that has health.

There are no classes to inherit from. If a crate should break, give it `Health` too, and
`apply_damage` works on it without a change.

## Prefabs

A prefab makes something common in one line. Whatever you add next to it replaces that part.

| Prefab | What you get |
|---|---|
| `Player` | A blue cube that walks with W A S D or the arrow keys, and that bullets can hit |
| `(Player, Model::load("assets/soldier.glb"))` | The same, but it looks like the file |
| `PointLight::new(800.0)` | A lamp. 800 is like a bright household bulb |
| `Camera::at(0.0, 5.0, 8.0)` | A camera that looks at the middle of the world. `looking_at` changes that |
| `Camera::following_player(0.0, 9.0, 8.0)` | A camera that stays behind and above the player |
| `Bullet::fire(shooter, from, velocity, 10.0)` | A bullet that sends `Damage` when it hits a `Collider` |
| `Sound::load("assets/bang.ogg")` | A sound, louder the closer the camera is |
| `Text::new("Score: 0").at(Place::TopRight)` | A text on the screen |

Shapes are `Model::cube()`, `sphere()`, `plane()`, `torus()`, `post()`, `rock()` and `tree()`. Give them a
`Material::color(red, green, blue)`, `Material::metal(..)` or `Material::glowing(..)`, and a `Transform` for the
place. `Velocity` moves something, and `RemoveAfter(2.0)` removes it after two seconds.

Your own prefab is a function:

```rust
use maximus::prelude::*;

#[derive(Component)]
struct Barrel;

fn barrel(x: f32, z: f32) -> impl Bundle {
    (
        Barrel,
        Model::post(),
        Material::color(0.6, 0.2, 0.1),
        Transform::at(x, 0.0, z),
        Collider::ball(0.6),
    )
}

fn setup(mut world: Commands) {
    world.spawn(barrel(2.0, 0.0));
    world.spawn(barrel(4.0, 1.0));
}
```

## Events

An event says that something happened. The system that sends it doesn't know who listens, so sound,
score and effects can each be a system of their own.

```rust
use maximus::prelude::*;

#[derive(Event)]
struct PlayerDied {
    score: u32,
}

fn check(mut died: EventWriter<PlayerDied>) {
    died.send(PlayerDied { score: 12 });
}

fn show(mut died: EventReader<PlayerDied>, mut world: Commands) {
    for event in died.read() {
        world.spawn(Text::new(format!("Score: {}", event.score)));
    }
}
```

Every system sees each event once. The engine sends `Damage` when a bullet hits. What damage does is up to
your game. A system has to read its events in every frame or the one after: later they are gone.

## Sound

A sound is a component. It is heard from where its entity is, starts when it is added, and stops when it or its
entity is removed. Files can be `.wav` or `.ogg`.

```rust
use maximus::prelude::*;

#[derive(Event)]
struct Exploded {
    at: Vec3,
}

/// Heard once. It needs an entity of its own, because what exploded is gone.
fn explode(mut exploded: EventReader<Exploded>, mut world: Commands) {
    for event in exploded.read() {
        let bang = Sound::load("assets/bang.ogg").reach(60.0);
        world.spawn((bang, Transform::from_position(event.at), RemoveAfter(2.0)));
    }
}

fn setup(mut world: Commands) {
    // Starts again whenever it ends, and moves with the torch.
    world.spawn((Model::post(), Sound::load("assets/fire.ogg").repeating()));
    // Equally loud everywhere.
    world.spawn(Sound::load("assets/music.ogg").repeating().everywhere().volume(0.4));
}
```

- `reach` is how far away it can be heard, 20 meters without it. What counts is the distance to the camera, so a
  game seen from high above needs more.
- `RemoveAfter` removes the entity of a sound that is heard once. Give it longer than the sound takes.
- A system can change `volume` and `reach` of a sound that is playing. To start it again, insert it again.
- A minute of music takes about 20 MB of memory.

## State machines

`State` is for the whole game. Its enum needs a `#[default]`, which is how the game starts.

```rust
use maximus::prelude::*;

#[derive(Clone, PartialEq, Default)]
enum Phase {
    #[default]
    Menu,
    Playing,
}

fn show_menu(mut world: Commands) {
    // Goes away when the menu does.
    let title = Text::new("Press Enter").at(Place::Center);
    world.spawn((title, OnlyDuring(Phase::Menu)));
}

fn menu(input: Res<Input>, mut phase: State<Phase>) {
    if input.just_pressed(Key::Enter) {
        phase.go(Phase::Playing);
    }
}

fn play() {}

fn game() -> Game {
    Game::new("My Game")
        .on_enter(Phase::Menu, show_menu)
        .during(Phase::Menu, menu)
        .during(Phase::Playing, play)
}
```

`StateMachine` is for one entity, such as a boss. It is a component that knows how long it has been in its state:

```rust
use maximus::prelude::*;

#[derive(Clone, PartialEq)]
enum Boss {
    Resting,
    Charging,
}

fn think(mut bosses: Query<&mut StateMachine<Boss>>) {
    for mut boss in &mut bosses {
        match boss.now() {
            Boss::Resting if boss.seconds() > 2.0 => boss.go(Boss::Charging),
            Boss::Charging if boss.seconds() > 1.0 => boss.go(Boss::Resting),
            _ => {}
        }
    }
}
```

Spawn it with `StateMachine::new(Boss::Resting)`. Both kinds change at the start of the next frame.
[`examples/boss_fight.rs`](https://github.com/anilcharles/Maximus/blob/main/examples/boss_fight.rs) uses both.

## Files that reload

Put numbers in a TOML file, and a struct with the same names in the game:

```rust,no_run
use maximus::prelude::*;

#[tuning]
struct Balance {
    player_speed: f32,
}

fn set_speed(balance: Res<Balance>, mut walk: Single<&mut Walk>) {
    walk.speed = balance.player_speed;
}

fn main() {
    Game::new("My Game")
        .tuning::<Balance>("assets/game.toml") // player_speed = 6.0
        .on_start(|mut world: Commands| {
            world.spawn(Player);
        })
        .on_update(set_speed)
        .run();
}
```

Save the file while the game runs, and the new numbers are used a moment later. If the file has a mistake, the
game goes on with the old numbers and shows on the screen what is wrong.

`.scene("assets/level.json")` adds a scene that you built and saved in the editor. It reloads too, so you can
keep the editor and the game open next to each other. Its objects
have their sounds, and a `Name`, which systems can look
for with `Query<(&Name, &mut Transform)>`.

Paths start at the folder with `Cargo.toml` while you develop. When you give the game to somebody, put
`assets` next to the program.

## Order

Systems run in the order in which you add them, one after another. What `Commands` spawns or removes is done
before the next system runs. Before your systems, the engine changes states, reloads files and moves the player
and bullets. After them it moves the camera and draws.

If one system has thousands of entities to go through, let it use all cores: write
`enemies.par_iter_mut().for_each(|mut enemy| { .. })` instead of the `for` loop.

## Tests and pictures

A game can be played without a window, also in a test:

```rust
use maximus::prelude::*;

let mut game = Game::new("Test").on_start(|mut world: Commands| {
    world.spawn(Player);
});
game.hold(Key::D);
for _ in 0..60 {
    game.advance(1.0 / 60.0);
}
assert!(game.all::<Transform>()[0].position.x > 4.0);
```

`cargo run -- --picture look.png --after 3 --hold W,Space` plays for three seconds with these keys held, and then
saves a picture. `cargo run -- --help` lists the options.

## Rules that are proven

A test tries a few values. [Kani](https://github.com/model-checking/kani) tries all of them, within limits that you
choose. It can't look into the engine, so put the rule in a plain function that knows nothing about it, and let a system
call that function:

```rust
/// Burns some light. What is left is never below 0.
#[cfg_attr(kani, kani::requires(light.is_finite() && light >= 0.0 && amount >= 0.0))]
#[cfg_attr(kani, kani::ensures(|left: &f32| *left >= 0.0 && *left <= light))]
fn burn(light: f32, amount: f32) -> f32 {
    (light - amount).max(0.0)
}

#[cfg(kani)]
#[kani::proof_for_contract(burn)]
fn light_is_never_below_zero() {
    burn(kani::any(), kani::any());
}
```

`requires` is what has to be true before, and `ensures` what is true afterwards. The game is built without both, so
the systems still need a test that plays the game.
[`examples/last_light`](https://github.com/anilcharles/Maximus/tree/main/examples/last_light) does all of this:
`rules.rs` has the rules and proofs, and `tests.rs` finds a way through the maze. With your rules in `src/rules.rs`,
this proves them:

```sh
cargo install --locked kani-verifier && cargo kani setup    # once, on Linux or macOS
kani src/rules.rs -Z function-contracts --target-dir target/kani
```

Add this to `Cargo.toml`, or the compiler warns that it doesn't know `kani`:

```toml
[lints.rust]
unexpected_cfgs = { level = "warn", check-cfg = ["cfg(kani)"] }
```

## When something is wrong

- **It doesn't build:** read the first error, and the lines that start with `note:` or `help:` below it.
- **"the game has no `Balance`":** a system uses `Res<Balance>`, but `Game` has no `.insert(..)` or `.tuning(..)` for it.
- **"two queries can reach the same `Transform`":** add `Without<..>` to one of them, as the message says.
- **A pink cube:** the file of the model wasn't found or can't be read. The terminal says why.
- **Nothing is heard:** the terminal says if the file can't be read or if there is no sound device. If it says
  nothing, the camera may be further away than `reach`.
- **A system does nothing:** `Single` skips the system unless exactly one entity fits.

## What doesn't work yet

- There is no physics and no gamepad. Bullets hit balls (`Collider::ball`), and nothing stops the
  player from walking through walls, unless the game does it, as in `examples/last_light`.
- Animations from the editor and from model files don't play in games.
- Games are drawn in real time only, not path traced, and without bounced light. The editor does
  have it.
