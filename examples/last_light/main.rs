//! Last Light: carry a light through a dark maze before it burns out. Walk with W A S D, find every
//! ember, and leave through the gate. Space throws a flare, which drives the shades away but costs
//! light.
//!
//! Run it with `cargo run --example last_light`. The maze is examples/assets/last_light/level.json:
//! change it in the editor, or the numbers in balance.toml, while the game runs. Walls change at once,
//! and embers and shades with the next try. The rules are in rules.rs, and are proven.

mod rules;

use maximus::prelude::*;
use rules::{Block, Embers, Light};

// The values in balance.toml.

#[tuning]
struct Balance {
    light: LightValues,
    player: PlayerValues,
    flare: FlareValues,
    shades: ShadeValues,
}

#[tuning]
struct LightValues {
    burn: f32,
    ember: f32,
}

#[tuning]
struct PlayerValues {
    speed: f32,
}

#[tuning]
struct FlareValues {
    cost: f32,
    reach: f32,
    seconds: f32,
}

#[tuning]
struct ShadeValues {
    speed: f32,
    sight: f32,
    drain: f32,
}

// What things are made of.

/// The light that the player carries.
#[derive(Component)]
struct Carries(Light);

/// Where the player was a frame ago, which was not in a wall.
#[derive(Component)]
struct Was(Vec3);

/// The lamp above the player, and for how many seconds it still flares.
#[derive(Component)]
struct Lantern {
    flares: f32,
}

#[derive(Component)]
struct Ember;

/// Something that takes light, and for how many seconds it is still afraid.
#[derive(Component)]
struct Shade {
    afraid: f32,
}

#[derive(Component)]
struct StatusText;

/// Something happened that can be heard.
#[derive(Event)]
struct Heard(&'static str);

#[derive(Clone, PartialEq, Default)]
enum Phase {
    #[default]
    Menu,
    Playing,
    Won,
    Lost,
}

/// For everything that is made again for each try.
const IN_TRY: OnlyDuring<Phase> = OnlyDuring(Phase::Playing);

const LEVEL: &str = "examples/assets/last_light/level.json";

/// How far the middle of the player stays away from walls.
const RADIUS: f32 = 0.35;

/// What stops the player, if its name says so. What is hidden in the editor has no `Model`.
type Seen = (With<Model>, Without<Player>);

#[derive(Resource, Default)]
struct Found(Embers);

/// The names in the level say what its objects are. These only mark a place, where the game puts its
/// own things when a try starts.
const MARKERS: [&str; 4] = ["Start", "Exit", "Ember", "Shade"];

fn is(name: &Name, kind: &str) -> bool {
    name.split(' ').next() == Some(kind)
}

/// Also after the level was changed in the editor, which shows them again.
fn hide_markers(objects: Query<(Entity, &Name), Added<Model>>, mut world: Commands) {
    for (entity, name) in &objects {
        if MARKERS.iter().any(|kind| is(name, kind)) {
            world.entity(entity).remove::<(Model, Material)>();
        }
    }
}

fn add_camera(mut world: Commands) {
    world.spawn(Camera::following_player(0.0, 11.5, 4.0));
}

fn show(title: &'static str, hint: &'static str, phase: Phase) -> impl Fn(Commands) {
    move |mut world| {
        let title = Text::new(title).at(Place::Center).size(56.0);
        world.spawn((title, OnlyDuring(phase.clone())));
        for line in [hint, "Press Enter"] {
            let line = Text::new(line).at(Place::Center);
            world.spawn((line, OnlyDuring(phase.clone())));
        }
    }
}

fn wait_for_enter(input: Res<Input>, mut phase: State<Phase>) {
    if *phase.now() != Phase::Playing && input.just_pressed(Key::Enter) {
        phase.go(Phase::Playing);
    }
}

fn start(level: Query<(&Name, &Transform)>, mut found: ResMut<Found>, mut world: Commands) {
    let places = |kind| {
        let marked = level.iter().filter(move |(name, _)| is(name, kind));
        marked.map(|(_, at)| at.position)
    };
    found.0 = Embers::new(places("Ember").count() as u32);
    let at = places("Start").next().unwrap_or_default().with_y(0.4);
    world.spawn((
        Player,
        IN_TRY,
        Carries(Light::FULL),
        Was(at),
        Transform::from_position(at).scaled(0.5, 0.8, 0.5),
        Material {
            glow: 0.35,
            ..Material::color(1.0, 0.6, 0.25)
        },
        Walk { speed: 0.0 },
    ));
    world.spawn((Lantern { flares: 0.0 }, IN_TRY, PointLight::new(0.0)));
    for place in places("Ember") {
        world.spawn((
            Ember,
            IN_TRY,
            Model::sphere(),
            Material::glowing(1.0, 0.45, 0.1),
            Transform::from_position(place).scaled(0.35, 0.35, 0.35),
            PointLight {
                reach: 4.0,
                ..PointLight::new(120.0).color(1.0, 0.45, 0.1)
            },
        ));
    }
    for place in places("Shade") {
        world.spawn((
            Shade { afraid: 0.0 },
            IN_TRY,
            Model::cube(),
            Material {
                glow: 0.25,
                ..Material::color(0.35, 0.12, 0.8)
            },
            Transform::from_position(place).scaled(0.6, 1.2, 0.6),
        ));
    }
    world.spawn((StatusText, IN_TRY, Text::new("")));
}

/// The walls and the closed gate, as wide as the player has to stay away from them.
fn blocks(objects: &Query<(&Name, &Transform), Seen>) -> Vec<Block> {
    let mut blocks = Vec::new();
    for (name, at) in objects {
        let blocks_the_way = is(name, "Wall") || is(name, "Gate");
        if !blocks_the_way || at.position.y + at.scale.y / 2.0 <= 0.0 {
            continue;
        }
        // How far it reaches along x and z, also if it is turned.
        let half = at.scale / 2.0;
        let sides = [Vec3::X * half.x, Vec3::Y * half.y, Vec3::Z * half.z];
        let reach: Vec3 = sides.iter().map(|side| (at.rotation * *side).abs()).sum();
        let [x, z] = [reach.x + RADIUS, reach.z + RADIUS];
        blocks.push(Block {
            from: [at.position.x - x, at.position.z - z],
            to: [at.position.x + x, at.position.z + z],
        });
    }
    blocks
}

/// The engine has already moved the player. This takes back what went into a wall.
fn stop_at_walls(
    balance: Res<Balance>,
    objects: Query<(&Name, &Transform), Seen>,
    player: Single<(&mut Transform, &mut Was, &mut Walk), With<Player>>,
) {
    let (mut at, mut was, mut walk) = player.into_inner();
    walk.speed = balance.player.speed;
    let blocks = blocks(&objects);
    let from = [was.0.x, was.0.z];
    // Somebody can put a wall onto the player in the editor. Then the way out is free.
    if rules::is_free(from, &blocks) {
        let way = at.position - was.0;
        let [x, z] = rules::step(from, [way.x, way.z], &blocks);
        at.position = vec3(x, at.position.y, z);
    }
    was.0 = at.position;
}

fn burn(time: Res<Time>, balance: Res<Balance>, mut player: Single<&mut Carries>) {
    player.0 = player.0.burn(balance.light.burn * time.delta());
}

fn find_embers(
    balance: Res<Balance>,
    embers: Query<(Entity, &Transform), With<Ember>>,
    player: Single<(&Transform, &mut Carries), Without<Ember>>,
    mut found: ResMut<Found>,
    mut heard: EventWriter<Heard>,
    mut world: Commands,
) {
    let (player, mut carries) = player.into_inner();
    for (ember, at) in &embers {
        if at.position.distance(player.position) < 0.8 {
            world.entity(ember).despawn();
            found.0 = found.0.find();
            carries.0 = carries.0.feed(balance.light.ember);
            let last = found.0.open_the_gate();
            heard.send(Heard(if last { "gate" } else { "ember" }));
        }
    }
}

fn throw_flare(
    input: Res<Input>,
    balance: Res<Balance>,
    player: Single<(&Transform, &mut Carries), Without<Shade>>,
    mut lantern: Single<&mut Lantern>,
    mut shades: Query<(&Transform, &mut Shade)>,
    mut heard: EventWriter<Heard>,
) {
    if !input.just_pressed(Key::Space) {
        return;
    }
    let (player, mut carries) = player.into_inner();
    let Some(left) = carries.0.flare(balance.flare.cost) else {
        return;
    };
    carries.0 = left;
    lantern.flares = 0.5;
    heard.send(Heard("flare"));
    for (at, mut shade) in &mut shades {
        if at.position.distance(player.position) < balance.flare.reach {
            shade.afraid = balance.flare.seconds;
        }
    }
}

/// Shades go straight through walls, towards the light or away from a flare.
fn haunt(
    time: Res<Time>,
    balance: Res<Balance>,
    player: Single<(&Transform, &mut Carries), Without<Shade>>,
    mut shades: Query<(&mut Transform, &mut Shade)>,
) {
    let (player, mut carries) = player.into_inner();
    for (mut at, mut shade) in &mut shades {
        shade.afraid = (shade.afraid - time.delta()).max(0.0);
        let distance = at.position.distance(player.position);
        if distance > balance.shades.sight {
            continue;
        }
        at.face(player.position);
        let step = at.forward() * balance.shades.speed * time.delta();
        if shade.afraid > 0.0 {
            at.position -= step;
        } else if distance > 0.9 {
            at.position += step;
        } else {
            carries.0 = carries.0.burn(balance.shades.drain * time.delta());
        }
    }
}

/// Shines above the player, weaker the less light is left.
fn shine(
    time: Res<Time>,
    player: Single<(&Transform, &Carries), Without<Lantern>>,
    lantern: Single<(&mut Transform, &mut PointLight, &mut Lantern)>,
) {
    let (player, carries) = *player;
    let (mut at, mut light, mut lantern) = lantern.into_inner();
    lantern.flares = (lantern.flares - time.delta()).max(0.0);
    let part = carries.0.left() / Light::FULL.left();
    at.position = player.position + Vec3::Y * 1.6;
    light.brightness = 80.0 + 520.0 * part + 6000.0 * lantern.flares;
    light.reach = 4.0 + 8.0 * part + 16.0 * lantern.flares;
}

/// The gate sinks into the ground, and rises again for the next try.
fn move_gate(time: Res<Time>, found: Res<Found>, mut objects: Query<(&Name, &mut Transform)>) {
    for (name, mut at) in &mut objects {
        if is(name, "Gate") {
            let up = at.scale.y / 2.0;
            at.position.y = match found.0.open_the_gate() {
                true => (at.position.y - 2.0 * time.delta()).max(-up - 0.1),
                false => up,
            };
        }
    }
}

fn end(
    level: Query<(&Name, &Transform)>,
    player: Single<(&Transform, &Carries)>,
    mut heard: EventWriter<Heard>,
    mut phase: State<Phase>,
) {
    let (at, carries) = *player;
    let is_out = |(name, exit): (&Name, &Transform)| {
        is(name, "Exit") && (exit.position - at.position).with_y(0.0).length() < 1.0
    };
    if level.iter().any(is_out) {
        phase.go(Phase::Won);
    } else if carries.0.is_out() {
        heard.send(Heard("lost"));
        phase.go(Phase::Lost);
    }
}

fn play_sounds(mut heard: EventReader<Heard>, mut world: Commands) {
    for Heard(name) in heard.read() {
        let file = format!("examples/assets/last_light/{name}.ogg");
        world.spawn((Sound::load(file).everywhere(), RemoveAfter(2.0)));
    }
}

fn update_text(
    found: Res<Found>,
    player: Single<&Carries>,
    mut text: Single<&mut Text, With<StatusText>>,
) {
    let (found, all) = (found.0.found(), found.0.all());
    let light = player.0.left();
    text.text = match found < all {
        true => format!("Light {light:.0}    Embers {found} of {all}"),
        false => format!("Light {light:.0}    The gate is open"),
    };
}

/// The rules are proven on their own. This checks that the game uses them the way they need.
fn check_rules(
    found: Res<Found>,
    objects: Query<(&Name, &Transform), Seen>,
    player: Single<(&Transform, &Carries)>,
) {
    let (at, carries) = *player;
    debug_assert!(carries.0.is_valid(), "{:?}", carries.0);
    debug_assert!(found.0.is_valid(), "{:?}", found.0);
    // Only while developing, because it goes through all walls again.
    if cfg!(test) {
        let at = [at.position.x, at.position.z];
        assert!(rules::is_free(at, &blocks(&objects)), "in a wall: {at:?}");
    }
}

fn last_light(level: &str) -> Game {
    let hint = "Find every ember before your light burns out. Space throws a flare.";
    Game::new("Last Light")
        .tuning::<Balance>("examples/assets/last_light/balance.toml")
        .scene(level)
        .insert(Found::default())
        .on_start(add_camera)
        .on_enter(Phase::Menu, show("Last Light", hint, Phase::Menu))
        .on_enter(Phase::Playing, start)
        .on_enter(Phase::Won, show("You got out", "", Phase::Won))
        .on_enter(Phase::Lost, show("Your light went out", "", Phase::Lost))
        .on_update((hide_markers, wait_for_enter))
        .during(Phase::Playing, (stop_at_walls, burn, find_embers))
        .during(Phase::Playing, (throw_flare, haunt, shine, move_gate, end))
        .during(Phase::Playing, (update_text, check_rules))
        .on_update(play_sounds)
}

fn main() {
    last_light(LEVEL).run();
}

#[cfg(test)]
mod tests;
