//! Style C: the chosen one. Plain systems, with prefabs, events and a state machine.

use api_styles::{Style, measure, places};
use maximus::prelude::*;

#[derive(Component)]
struct Enemy;

#[derive(Component)]
struct Health(f32);

#[derive(Component)]
struct ScoreText;

#[derive(Event)]
struct EnemyDied;

#[derive(Clone, PartialEq, Default)]
enum Match {
    #[default]
    Playing,
    Won,
    Lost,
}

#[derive(Resource)]
struct Enemies(usize);

fn enemy(place: Vec3) -> impl Bundle {
    let red = Material::color(0.9, 0.15, 0.1);
    let transform = Transform::from_position(place);
    (
        Enemy,
        Health(30.0),
        transform,
        Model::cube(),
        red,
        Collider::ball(0.5),
    )
}

fn setup(enemies: Res<Enemies>, mut world: Commands) {
    world.spawn((Player, Health(100.0)));
    for place in places(enemies.0) {
        world.spawn(enemy(place));
    }
    world.spawn((ScoreText, Text::new("Killed: 0")));
    world.spawn(PointLight::new(800.0));
}

fn shoot(
    input: Res<Input>,
    time: Res<Time>,
    mut cooldown: Local<f32>,
    players: Query<(Entity, &Transform), With<Player>>,
    mut world: Commands,
) {
    *cooldown -= time.delta();
    for (player, at) in &players {
        if input.pressed(Key::Space) && *cooldown <= 0.0 {
            *cooldown = 0.15;
            world.spawn(Bullet::fire(
                player,
                at.position,
                vec3(0.0, 0.0, -30.0),
                10.0,
            ));
        }
    }
}

fn chase(
    time: Res<Time>,
    player: Single<(Entity, &Transform), With<Player>>,
    mut enemies: Query<&mut Transform, (With<Enemy>, Without<Player>)>,
    mut damage: EventWriter<Damage>,
) {
    let (target, player) = *player;
    for mut enemy in &mut enemies {
        let way = player.position - enemy.position;
        if way.length() < 1.0 {
            let amount = 10.0 * time.delta();
            damage.send(Damage { target, amount });
        } else {
            enemy.position += way.normalize() * 1.5 * time.delta();
        }
    }
}

fn apply_damage(
    mut hits: EventReader<Damage>,
    mut targets: Query<(&mut Health, Has<Player>)>,
    mut died: EventWriter<EnemyDied>,
    mut game: State<Match>,
    mut world: Commands,
) {
    for hit in hits.read() {
        if let Ok((mut health, is_player)) = targets.get_mut(hit.target)
            && health.0 > 0.0
        {
            health.0 -= hit.amount;
            if health.0 <= 0.0 && is_player {
                game.go(Match::Lost);
            } else if health.0 <= 0.0 {
                world.entity(hit.target).despawn();
                died.send(EnemyDied);
            }
        }
    }
}

fn count(
    mut died: EventReader<EnemyDied>,
    mut killed: Local<usize>,
    enemies: Res<Enemies>,
    mut text: Single<&mut Text, With<ScoreText>>,
    mut game: State<Match>,
) {
    for _ in died.read() {
        *killed += 1;
        text.text = format!("Killed: {}", *killed);
        if *killed == enemies.0 {
            game.go(Match::Won);
        }
    }
}

fn show(text: &'static str) -> impl Fn(Commands) {
    move |mut world| {
        world.spawn(Text::new(text).at(Place::Center).size(60.0));
    }
}

fn game(enemies: usize) -> Game {
    Game::new("Shooter C")
        .insert(Enemies(enemies))
        .on_start(setup)
        .during(Match::Playing, (shoot, chase))
        .on_update(apply_damage)
        .on_update(count)
        .on_enter(Match::Won, show("You won"))
        .on_enter(Match::Lost, show("You lost"))
}

// End of the game.

struct Chosen(Game);

impl Style for Chosen {
    fn new(enemies: usize) -> Self {
        Self(game(enemies))
    }

    fn hold(&mut self, key: Key) {
        self.0.hold(key);
    }

    fn frame(&mut self) {
        self.0.advance(api_styles::FRAME);
    }

    fn result(&mut self) -> (usize, usize) {
        let world = self.0.world();
        let enemies = world.query::<&Enemy>().iter(world).count();
        let bullets = world.query::<&Bullet>().iter(world).count();
        (enemies, bullets)
    }
}

fn main() {
    if std::env::args().any(|arg| arg == "--measure") {
        measure::<Chosen>("C chosen");
    } else {
        game(10).run();
    }
}
