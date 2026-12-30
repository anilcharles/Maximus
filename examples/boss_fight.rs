//! A boss with phases. It rests, aims and charges. When half of its health is gone it gets angry, and
//! also fires rings of bullets. Walk with W A S D and hold Space to shoot at it.
//! Run it with `cargo run --example boss_fight`, and change examples/assets/boss.toml meanwhile.

use maximus::prelude::*;

#[tuning]
struct Balance {
    player_health: f32,
    boss_health: f32,
    angry_below: f32,
    rest_seconds: f32,
    aim_seconds: f32,
    charge_seconds: f32,
    charge_speed: f32,
    touch_damage: f32,
    shots_in_a_ring: u32,
    ring_pause: f32,
    shot_speed: f32,
    shot_damage: f32,
}

/// The state of the whole game.
#[derive(Clone, PartialEq, Default, Debug)]
enum Fight {
    #[default]
    Fighting,
    Won,
    Lost,
}

/// The state of the boss.
#[derive(Clone, PartialEq, Debug)]
enum Mood {
    Resting,
    Aiming,
    Charging { towards: Vec3 },
    Firing { rings_left: u32 },
}

#[derive(Component)]
struct Boss {
    angry: bool,
}

#[derive(Component)]
struct Health(f32);

#[derive(Component)]
struct HealthText;

#[derive(Event)]
struct BossGotAngry;

/// Goes away when the fight ends.
const IN_FIGHT: OnlyDuring<Fight> = OnlyDuring(Fight::Fighting);

fn build_arena(mut world: Commands) {
    let floor = Transform::default().scaled(60.0, 1.0, 60.0);
    world.spawn((Model::plane(), floor, Material::color(0.25, 0.25, 0.3)));
    for x in [-8.0, 8.0] {
        world.spawn((PointLight::new(2500.0), Transform::at(x, 6.0, -4.0)));
    }
    world.spawn(Camera::at(0.0, 17.0, 14.0).looking_at(0.0, 0.0, -1.0));
}

fn start_fight(balance: Res<Balance>, mut world: Commands) {
    let place = Transform::at(0.0, 0.5, 8.0);
    world.spawn((Player, place, Health(balance.player_health), IN_FIGHT));
    world.spawn((
        Boss { angry: false },
        StateMachine::new(Mood::Resting),
        Health(balance.boss_health),
        Transform::at(0.0, 1.25, -6.0).scaled(2.5, 2.5, 2.5),
        Model::cube(),
        Material::color(0.5, 0.1, 0.6),
        Collider::ball(1.4),
        IN_FIGHT,
    ));
    world.spawn((
        HealthText,
        Text::new("").at(Place::Top).size(28.0),
        IN_FIGHT,
    ));
}

fn shoot(
    input: Res<Input>,
    time: Res<Time>,
    player: Single<(Entity, &Transform), With<Player>>,
    boss: Single<&Transform, With<Boss>>,
    mut pause: Local<f32>,
    mut world: Commands,
) {
    *pause -= time.delta();
    if input.pressed(Key::Space) && *pause <= 0.0 {
        *pause = 0.2;
        let (player, at) = *player;
        let along = (boss.position - at.position)
            .with_y(0.0)
            .normalize_or_zero();
        world.spawn((
            Bullet::fire(player, at.position, along * 25.0, 10.0),
            IN_FIGHT,
        ));
    }
}

/// What the boss does next. Each state says when it ends and what comes after it.
fn think(
    balance: Res<Balance>,
    player: Single<&Transform, (With<Player>, Without<Boss>)>,
    boss: Single<(&Boss, &mut StateMachine<Mood>, &mut Transform)>,
) {
    let (boss, mut mood, mut at) = boss.into_inner();
    let haste = if boss.angry { 0.6 } else { 1.0 };
    match *mood.now() {
        Mood::Resting if mood.seconds() > balance.rest_seconds * haste => mood.go(Mood::Aiming),
        Mood::Aiming if mood.seconds() > balance.aim_seconds * haste => {
            let towards = at.forward();
            mood.go(Mood::Charging { towards });
        }
        Mood::Aiming => at.face(player.position),
        Mood::Charging { .. } if mood.seconds() > balance.charge_seconds => {
            let next = Mood::Firing { rings_left: 3 };
            mood.go(if boss.angry { next } else { Mood::Resting });
        }
        Mood::Firing { rings_left: 0 } => mood.go(Mood::Resting),
        Mood::Firing { rings_left } if mood.seconds() > balance.ring_pause => {
            let rings_left = rings_left - 1;
            mood.go(Mood::Firing { rings_left });
        }
        _ => {}
    }
}

fn charge(
    time: Res<Time>,
    balance: Res<Balance>,
    boss: Single<(&StateMachine<Mood>, &mut Transform), With<Boss>>,
) {
    let (mood, mut at) = boss.into_inner();
    if let Mood::Charging { towards } = mood.now() {
        at.position += towards * balance.charge_speed * time.delta();
        at.position = at
            .position
            .clamp(vec3(-12.0, 0.0, -10.0), vec3(12.0, 9.0, 10.0));
    }
}

fn fire_rings(
    balance: Res<Balance>,
    boss: Single<(Entity, &StateMachine<Mood>, &Transform), With<Boss>>,
    mut world: Commands,
) {
    let (boss, mood, at) = *boss;
    let Mood::Firing { rings_left } = *mood.now() else {
        return;
    };
    if !mood.entered() || rings_left == 0 {
        return;
    }
    for shot in 0..balance.shots_in_a_ring {
        // Every other ring goes through the gaps of the one before.
        let turn = shot as f32 + 0.5 * (rings_left % 2) as f32;
        let angle = turn / balance.shots_in_a_ring as f32 * std::f32::consts::TAU;
        let velocity = vec3(angle.cos(), 0.0, angle.sin()) * balance.shot_speed;
        let from = at.position.with_y(0.5);
        let bullet = Bullet::fire(boss, from, velocity, balance.shot_damage);
        world.spawn((bullet, Material::glowing(1.0, 0.1, 0.5), IN_FIGHT));
    }
}

fn touch(
    time: Res<Time>,
    balance: Res<Balance>,
    player: Single<(Entity, &Transform), With<Player>>,
    boss: Single<&Transform, With<Boss>>,
    mut damage: EventWriter<Damage>,
) {
    let (target, player) = *player;
    if player
        .position
        .with_y(0.0)
        .distance(boss.position.with_y(0.0))
        < 1.9
    {
        let amount = balance.touch_damage * time.delta();
        damage.send(Damage { target, amount });
    }
}

fn apply_damage(
    balance: Res<Balance>,
    mut hits: EventReader<Damage>,
    mut targets: Query<(&mut Health, Option<&mut Boss>)>,
    mut angry: EventWriter<BossGotAngry>,
    mut fight: State<Fight>,
) {
    for hit in hits.read() {
        let Ok((mut health, boss)) = targets.get_mut(hit.target) else {
            continue;
        };
        health.0 -= hit.amount;
        let is_dead = health.0 <= 0.0;
        match boss {
            Some(_) if is_dead => fight.go(Fight::Won),
            None if is_dead => fight.go(Fight::Lost),
            Some(mut boss)
                if !boss.angry && health.0 < balance.boss_health * balance.angry_below =>
            {
                boss.angry = true;
                angry.send(BossGotAngry);
            }
            _ => {}
        }
    }
}

fn show_anger(
    mut angry: EventReader<BossGotAngry>,
    mut color: Single<&mut Material, With<Boss>>,
    mut world: Commands,
) {
    for _ in angry.read() {
        **color = Material::glowing(1.0, 0.1, 0.05);
        let text = Text::new("It is angry now!").at(Place::Center).size(40.0);
        world.spawn((text, RemoveAfter(1.5)));
    }
}

fn update_text(
    player: Single<&Health, With<Player>>,
    boss: Single<&Health, With<Boss>>,
    mut text: Single<&mut Text, With<HealthText>>,
) {
    text.text = format!(
        "You {:.0}    Boss {:.0}",
        player.0.max(0.0),
        boss.0.max(0.0)
    );
}

fn show(text: &'static str, state: Fight) -> impl Fn(Commands) {
    move |mut world| {
        let title = Text::new(text).at(Place::Center).size(56.0);
        let hint = Text::new("Press Enter to fight again").at(Place::Center);
        world.spawn((title, OnlyDuring(state.clone())));
        world.spawn((hint, OnlyDuring(state.clone())));
    }
}

fn fight_again(input: Res<Input>, mut fight: State<Fight>) {
    if *fight.now() != Fight::Fighting && input.just_pressed(Key::Enter) {
        fight.go(Fight::Fighting);
    }
}

fn boss_fight() -> Game {
    Game::new("Boss Fight")
        .tuning::<Balance>("examples/assets/boss.toml")
        .on_start(build_arena)
        .on_enter(Fight::Fighting, start_fight)
        .on_enter(Fight::Won, show("You won", Fight::Won))
        .on_enter(Fight::Lost, show("You lost", Fight::Lost))
        .on_update(fight_again)
        .during(Fight::Fighting, (think, charge, fire_rings, touch, shoot))
        .during(Fight::Fighting, (apply_damage, show_anger, update_text))
}

fn main() {
    boss_fight().run();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays until the fight is over, and returns the texts at the end and whether the boss got angry.
    fn play(keys: &[Key]) -> (Vec<Text>, bool) {
        let mut game = boss_fight();
        let mut angry = false;
        for key in keys {
            game.hold(*key);
        }
        for _ in 0..60 * 60 {
            game.advance(1.0 / 60.0);
            let texts = game.all::<Text>();
            angry |= texts.iter().any(|text| text.text.contains("angry"));
            if texts.iter().any(|text| text.text.contains("again")) {
                break;
            }
        }
        (game.all(), angry)
    }

    #[test]
    fn standing_still_loses() {
        let (texts, angry) = play(&[]);
        assert!(texts.iter().any(|text| text.text == "You lost"));
        assert!(!angry);
    }

    #[test]
    fn shooting_from_far_away_makes_it_angry_and_wins() {
        let (texts, angry) = play(&[Key::Space, Key::S]);
        assert!(texts.iter().any(|text| text.text == "You won"), "{texts:?}");
        assert!(angry);
    }
}
