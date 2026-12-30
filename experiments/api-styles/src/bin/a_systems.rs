//! Style A: plain ECS systems. Everything is spelled out, and systems share data through components.

use api_styles::{Style, measure, places};
use maximus::prelude::*;

#[derive(Component)]
struct Hero {
    cooldown: f32,
}

#[derive(Component)]
struct Enemy;

#[derive(Component)]
struct Shot {
    velocity: Vec3,
    seconds_left: f32,
}

#[derive(Component)]
struct Health(f32);

#[derive(Component)]
struct ScoreText;

#[derive(Resource)]
struct Rules {
    enemies: usize,
    killed: usize,
    over: bool,
}

fn setup(rules: Res<Rules>, mut world: Commands) {
    world.spawn((
        Hero { cooldown: 0.0 },
        Health(100.0),
        Transform::at(0.0, 0.5, 0.0),
        Model::cube(),
        Material::color(0.1, 0.35, 0.9),
    ));
    for place in places(rules.enemies) {
        world.spawn((
            Enemy,
            Health(30.0),
            Transform::from_position(place),
            Model::cube(),
            Material::color(0.9, 0.15, 0.1),
        ));
    }
    world.spawn((ScoreText, Text::new("Killed: 0")));
    world.spawn(PointLight::new(800.0));
}

fn move_hero(
    rules: Res<Rules>,
    input: Res<Input>,
    time: Res<Time>,
    mut heroes: Query<&mut Transform, With<Hero>>,
) {
    if rules.over {
        return;
    }
    let direction = input.direction();
    for mut hero in &mut heroes {
        hero.position += vec3(direction.x, 0.0, -direction.y) * 5.0 * time.delta();
    }
}

fn shoot(
    rules: Res<Rules>,
    input: Res<Input>,
    time: Res<Time>,
    mut heroes: Query<(&mut Hero, &Transform)>,
    mut world: Commands,
) {
    if rules.over {
        return;
    }
    for (mut hero, transform) in &mut heroes {
        hero.cooldown -= time.delta();
        if input.pressed(Key::Space) && hero.cooldown <= 0.0 {
            hero.cooldown = 0.15;
            world.spawn((
                Shot {
                    velocity: vec3(0.0, 0.0, -30.0),
                    seconds_left: 3.0,
                },
                Transform::from_position(transform.position).scaled(0.2, 0.2, 0.2),
                Model::sphere(),
                Material::glowing(1.0, 0.7, 0.2),
            ));
        }
    }
}

fn chase(
    rules: Res<Rules>,
    time: Res<Time>,
    mut heroes: Query<(&Transform, &mut Health), With<Hero>>,
    mut enemies: Query<&mut Transform, (With<Enemy>, Without<Hero>)>,
) {
    if rules.over {
        return;
    }
    let Ok((hero, mut health)) = heroes.single_mut() else {
        return;
    };
    for mut enemy in &mut enemies {
        let way = hero.position - enemy.position;
        if way.length() < 1.0 {
            health.0 -= 10.0 * time.delta();
        } else {
            enemy.position += way.normalize() * 1.5 * time.delta();
        }
    }
}

fn move_shots(
    time: Res<Time>,
    mut shots: Query<(Entity, &mut Shot, &mut Transform), Without<Enemy>>,
    mut enemies: Query<(&Transform, &mut Health), With<Enemy>>,
    mut world: Commands,
) {
    for (entity, mut shot, mut transform) in &mut shots {
        transform.position += shot.velocity * time.delta();
        shot.seconds_left -= time.delta();
        if shot.seconds_left <= 0.0 {
            world.entity(entity).despawn();
            continue;
        }
        for (enemy, mut health) in &mut enemies {
            if enemy.position.distance_squared(transform.position) < 0.36 {
                health.0 -= 10.0;
                world.entity(entity).despawn();
                break;
            }
        }
    }
}

fn remove_dead(
    mut rules: ResMut<Rules>,
    enemies: Query<(Entity, &Health), With<Enemy>>,
    mut texts: Query<&mut Text, With<ScoreText>>,
    mut world: Commands,
) {
    for (entity, health) in &enemies {
        if health.0 <= 0.0 {
            world.entity(entity).despawn();
            rules.killed += 1;
            for mut text in &mut texts {
                text.text = format!("Killed: {}", rules.killed);
            }
        }
    }
}

fn check_end(
    mut rules: ResMut<Rules>,
    heroes: Query<&Health, With<Hero>>,
    enemies: Query<(), With<Enemy>>,
    mut world: Commands,
) {
    if rules.over {
        return;
    }
    let lost = heroes.iter().any(|health| health.0 <= 0.0);
    if lost || enemies.is_empty() {
        rules.over = true;
        let text = if lost { "You lost" } else { "You won" };
        world.spawn(Text::new(text).at(Place::Center).size(60.0));
    }
}

fn game(enemies: usize) -> Game {
    Game::new("Shooter A")
        .insert(Rules {
            enemies,
            killed: 0,
            over: false,
        })
        .on_start(setup)
        .on_update(move_hero)
        .on_update(shoot)
        .on_update(chase)
        .on_update(move_shots)
        .on_update(remove_dead)
        .on_update(check_end)
}

// End of the game.

struct Systems(Game);

impl Style for Systems {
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
        let shots = world.query::<&Shot>().iter(world).count();
        (enemies, shots)
    }
}

fn main() {
    if std::env::args().any(|arg| arg == "--measure") {
        measure::<Systems>("A systems");
    } else {
        game(10).run();
    }
}
