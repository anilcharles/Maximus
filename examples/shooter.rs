//! A small shooter: walk with W A S D, aim with the mouse, and shoot with the left button or Space.
//! Run it with `cargo run --example shooter`, and change examples/assets/shooter.toml meanwhile.

use maximus::prelude::*;

// The values in examples/assets/shooter.toml.

#[tuning]
struct Balance {
    player: PlayerValues,
    gun: GunValues,
    enemies: EnemyValues,
}

#[tuning]
struct PlayerValues {
    health: f32,
    speed: f32,
}

#[tuning]
struct GunValues {
    damage: f32,
    speed: f32,
    pause: f32,
}

#[tuning]
struct EnemyValues {
    count: u32,
    health: f32,
    speed: f32,
    damage: f32,
}

// What things are made of.

#[derive(Component)]
struct Health(f32);

#[derive(Component)]
struct Enemy;

#[derive(Component)]
struct HealthText;

#[derive(Component)]
struct ScoreText;

/// For everything that is made again for each match.
const IN_MATCH: OnlyDuring<Phase> = OnlyDuring(Phase::Playing);

#[derive(Event)]
struct EnemyDied {
    place: Vec3,
}

#[derive(Clone, PartialEq, Default)]
enum Phase {
    #[default]
    Menu,
    Playing,
    Won,
    Lost,
}

#[derive(Resource, Default)]
struct Score(u32);

fn enemy(place: Vec3, health: f32) -> impl Bundle {
    (
        Enemy,
        Health(health),
        IN_MATCH,
        Transform::from_position(place),
        Model::cube(),
        Material::color(0.85, 0.12, 0.08),
        Collider::ball(0.6),
    )
}

/// A sound that is heard once.
fn noise(file: &str, place: Vec3) -> impl Bundle {
    let sound = Sound::load(file).volume(0.6).reach(60.0);
    (sound, Transform::from_position(place), RemoveAfter(1.0))
}

fn build_arena(mut world: Commands) {
    let floor = Transform::default().scaled(60.0, 1.0, 60.0);
    world.spawn((Model::plane(), floor, Material::color(0.3, 0.32, 0.35)));
    for (x, z) in [(-9.0, -9.0), (9.0, -9.0), (-9.0, 9.0), (9.0, 9.0)] {
        let pillar = Transform::at(x, 1.5, z).scaled(1.0, 3.0, 1.0);
        world.spawn((Model::cube(), pillar, Material::color(0.5, 0.5, 0.55)));
        world.spawn((PointLight::new(1500.0), Transform::at(x, 4.0, z)));
    }
    world.spawn(Camera::following_player(0.0, 14.0, 9.0));
}

fn show(text: &'static str, phase: Phase) -> impl Fn(Commands) {
    move |mut world| {
        let title = Text::new(text).at(Place::Center).size(56.0);
        let hint = Text::new("Press Enter").at(Place::Center);
        world.spawn((title, OnlyDuring(phase.clone())));
        world.spawn((hint, OnlyDuring(phase.clone())));
    }
}

fn wait_for_enter(input: Res<Input>, mut phase: State<Phase>) {
    if *phase.now() != Phase::Playing && input.just_pressed(Key::Enter) {
        phase.go(Phase::Playing);
    }
}

fn start_match(balance: Res<Balance>, mut score: ResMut<Score>, mut world: Commands) {
    score.0 = 0;
    world.spawn((
        Player,
        IN_MATCH,
        Health(balance.player.health),
        Walk { speed: 0.0 },
    ));
    for index in 0..balance.enemies.count {
        let angle = index as f32 / balance.enemies.count as f32 * std::f32::consts::TAU;
        let distance = 13.0 + (index % 3) as f32 * 2.5;
        let place = vec3(angle.cos() * distance, 0.5, angle.sin() * distance);
        world.spawn(enemy(place, balance.enemies.health));
    }
    world.spawn((HealthText, IN_MATCH, Text::new("")));
    world.spawn((ScoreText, IN_MATCH, Text::new("").at(Place::TopRight)));
}

/// In every frame, so that it changes with the file.
fn set_speed(balance: Res<Balance>, mut walk: Single<&mut Walk>) {
    walk.speed = balance.player.speed;
}

fn aim(input: Res<Input>, mut player: Single<&mut Transform, With<Player>>) {
    if let Some(point) = input.pointer_at_height(player.position.y) {
        player.face(point);
    }
}

fn shoot(
    input: Res<Input>,
    time: Res<Time>,
    balance: Res<Balance>,
    player: Single<(Entity, &Transform), With<Player>>,
    mut pause: Local<f32>,
    mut world: Commands,
) {
    *pause -= time.delta();
    if (input.clicking() || input.pressed(Key::Space)) && *pause <= 0.0 {
        *pause = balance.gun.pause;
        let (player, at) = *player;
        let velocity = at.forward() * balance.gun.speed;
        let bullet = Bullet::fire(player, at.position, velocity, balance.gun.damage);
        world.spawn((bullet, IN_MATCH));
        world.spawn(noise("examples/assets/shot.ogg", at.position));
    }
}

fn chase(
    time: Res<Time>,
    balance: Res<Balance>,
    player: Single<(Entity, &Transform), With<Player>>,
    mut enemies: Query<&mut Transform, (With<Enemy>, Without<Player>)>,
    mut damage: EventWriter<Damage>,
) {
    let (target, player) = *player;
    for mut enemy in &mut enemies {
        enemy.face(player.position);
        if enemy.position.distance(player.position) > 1.1 {
            let step = enemy.forward() * balance.enemies.speed * time.delta();
            enemy.position += step;
        } else {
            let amount = balance.enemies.damage * time.delta();
            damage.send(Damage { target, amount });
        }
    }
}

fn apply_damage(
    mut hits: EventReader<Damage>,
    mut targets: Query<(&mut Health, &Transform, Has<Player>)>,
    mut died: EventWriter<EnemyDied>,
    mut phase: State<Phase>,
    mut world: Commands,
) {
    for hit in hits.read() {
        let Ok((mut health, at, is_player)) = targets.get_mut(hit.target) else {
            continue;
        };
        let was_alive = health.0 > 0.0;
        health.0 -= hit.amount;
        if !was_alive || health.0 > 0.0 {
            continue;
        }
        if is_player {
            phase.go(Phase::Lost);
        } else {
            died.send(EnemyDied { place: at.position });
            world.entity(hit.target).despawn();
        }
    }
}

/// Pieces fly away, with a bang, where an enemy died.
fn burst(mut died: EventReader<EnemyDied>, mut world: Commands) {
    for event in died.read() {
        world.spawn(noise("examples/assets/bang.ogg", event.place));
        for index in 0..8 {
            let (z, x) = (index as f32 * 0.785).sin_cos();
            world.spawn((
                Model::cube(),
                Material::glowing(1.0, 0.3, 0.1),
                Transform::from_position(event.place).scaled(0.15, 0.15, 0.15),
                Velocity(vec3(x, 0.4, z) * 5.0),
                RemoveAfter(0.4),
            ));
        }
    }
}

fn count(
    mut died: EventReader<EnemyDied>,
    enemies: Query<(), With<Enemy>>,
    mut score: ResMut<Score>,
    mut phase: State<Phase>,
) {
    let fallen = died.read().count() as u32;
    score.0 += fallen;
    if fallen > 0 && enemies.is_empty() {
        phase.go(Phase::Won);
    }
}

fn update_texts(
    score: Res<Score>,
    player: Single<&Health, With<Player>>,
    mut health_text: Single<&mut Text, (With<HealthText>, Without<ScoreText>)>,
    mut score_text: Single<&mut Text, With<ScoreText>>,
) {
    health_text.text = format!("Health {:.0}", player.0.max(0.0));
    score_text.text = format!("Score {}", score.0);
}

fn shooter() -> Game {
    Game::new("Shooter")
        .tuning::<Balance>("examples/assets/shooter.toml")
        .insert(Score::default())
        .on_start(build_arena)
        .on_enter(Phase::Menu, show("Shooter", Phase::Menu))
        .on_enter(Phase::Playing, start_match)
        .on_enter(Phase::Won, show("You won", Phase::Won))
        .on_enter(Phase::Lost, show("You lost", Phase::Lost))
        .on_update(wait_for_enter)
        .during(Phase::Playing, (set_speed, aim, shoot, chase))
        .during(Phase::Playing, (apply_damage, burst, count, update_texts))
}

fn main() {
    shooter().run();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(seconds: f32) -> Game {
        let mut game = shooter();
        game.hold(Key::Enter);
        for _ in 0..(seconds * 60.0) as u32 {
            game.advance(1.0 / 60.0);
        }
        game
    }

    #[test]
    fn standing_still_loses() {
        let texts = play(30.0).all::<Text>();
        assert!(texts.iter().any(|text| text.text == "You lost"));
    }

    #[test]
    fn turning_and_shooting_scores() {
        let mut game = play(0.1);
        game.hold(Key::Space);
        let mut heard = false;
        for _ in 0..600 {
            let world = game.world();
            let mut players = world.query_filtered::<&mut Transform, With<Player>>();
            for mut player in players.iter_mut(world) {
                player.turn(0.6);
            }
            game.advance(1.0 / 60.0);
            heard |= !game.all::<Sound>().is_empty();
        }
        assert!(game.world().resource::<Score>().0 > 0);
        assert!(heard);
    }
}
