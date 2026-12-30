//! A third-person shooter in the fir forest that docs/shooter_game.py builds: hostile drones
//! come through the trees, and you have a pistol.

mod drones;
mod rig;
mod rules;

use std::{collections::HashSet, error::Error, path::Path, sync::Arc, time::Instant};

use glam::{Mat4, Quat, UVec2, Vec2, Vec3, uvec2, vec2, vec3};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window, WindowId},
};

use crate::{
    animation::Moves,
    camera::Camera,
    document::{Document, Library},
    gpu::Gpu,
    picture::{self, Canvas},
    random::Random,
    renderer::{Frame, Renderer},
    scene::{Light as Lamp, LightKeys, Motion, Placed, Scene},
    settings::Settings,
    texture_cache::TextureCache,
    ui_painter::Picture,
    window_target::{VIEWPORT, WindowTarget},
};
use drones::{KINDS, Parts};
use rig::{Gait, Pose, Rig};
use rules::{Block, HEALTH, MAGAZINE, height};

const SCENE: &str = "target/shooter/game.json";
const LEVEL: &str = "target/shooter/level.json";

/// The camera looks past a point beside the head, from this far behind it.
const PIVOT: f32 = 1.55;
const SHOULDER: f32 = 0.55;
const BEHIND: f32 = 2.3;
const RADIUS: f32 = 0.35;
const WALK: f32 = 3.6;
const RUN: f32 = 6.0;
/// As many as are in the air at once, and as many as have to be shot down.
const SLOTS: usize = 4;
const TO_DESTROY: u32 = 12;
const BOLTS: usize = 16;
const RELOAD: f32 = 1.3;
/// Arrow keys turn as much as this many dots of mouse movement in a second.
const KEY_TURN: f32 = 800.0;

/// What moves together, with where each of its parts is in the group.
#[derive(Default)]
struct Group {
    name: String,
    objects: Vec<(usize, Mat4)>,
    lamp: Option<usize>,
}

struct Drone {
    at: Vec3,
    hits: u32,
    /// Until it shoots again.
    wait: f32,
    /// Until it comes, while it is not there.
    comes_in: f32,
    there: bool,
    flinch: f32,
    /// Which way it circles, and how high it flies.
    side: f32,
    high: f32,
}

#[derive(Clone, Copy, Default)]
struct Bolt {
    at: Vec3,
    way: Vec3,
    left: f32,
    speed: f32,
    damage: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Playing,
    Won,
    Lost,
}

/// What is asked of the player in a step.
#[derive(Default)]
struct Wish {
    /// To the right and ahead.
    walk: Vec2,
    run: bool,
    fire: bool,
    reload: bool,
}

struct Game {
    arena: f32,
    blocks: Vec<Block>,
    camera: Camera,
    at: Vec2,
    /// The character's poses, and where it holds the pistol in them.
    rig: Rig,
    /// How the character goes, while it does.
    gait: Option<Gait>,
    /// How long ago the game ended.
    over: f32,
    health: f32,
    since_hit: f32,
    loaded: u32,
    reload: f32,
    /// Until the pistol can fire again.
    ready: f32,
    kick: f32,
    flash: f32,
    spark: (Vec3, f32),
    marker: f32,
    drones: [Drone; SLOTS],
    /// Where each kind of drone has its guns and rotors. The drone in slot n is of kind n.
    parts: [Parts; SLOTS],
    bolts: [Bolt; BOLTS],
    destroyed: u32,
    time: f32,
    walked: f32,
    phase: Phase,
    random: Random,
}

impl Game {
    fn new(arena: f32, blocks: Vec<Block>, rig: Rig) -> Self {
        let at = vec2(0.0, 8.0);
        let drone = |n: usize| Drone {
            at: Vec3::ZERO,
            hits: 0,
            wait: 0.0,
            comes_in: 1.5 + n as f32 * 2.5,
            there: false,
            flinch: 0.0,
            side: if n.is_multiple_of(2) { 1.0 } else { -1.0 },
            high: KINDS[n].high,
        };
        let eyes = vec3(at.x, height(at.x, at.y) + PIVOT, at.y);
        let mut game = Self {
            arena,
            blocks,
            camera: Camera::new(eyes, eyes + Vec3::NEG_Z),
            at,
            rig,
            gait: None,
            over: 0.0,
            health: HEALTH,
            since_hit: 0.0,
            loaded: MAGAZINE,
            reload: 0.0,
            ready: 0.0,
            kick: 0.0,
            flash: 0.0,
            spark: (Vec3::ZERO, 0.0),
            marker: 0.0,
            drones: std::array::from_fn(drone),
            parts: Default::default(),
            bolts: [Bolt::default(); BOLTS],
            destroyed: 0,
            time: 0.0,
            walked: 0.0,
            phase: Phase::Playing,
            random: Random::new(5),
        };
        game.follow();
        game
    }

    /// The point beside the head that the camera looks past.
    fn pivot(&self) -> Vec3 {
        let [right, _] = self.camera.sides();
        vec3(self.at.x, height(self.at.x, self.at.y) + PIVOT, self.at.y) + right * SHOULDER
    }

    /// Puts the camera behind the character, closer where something is in the way.
    fn follow(&mut self) {
        let (pivot, back) = (self.pivot(), -self.camera.forward());
        let free = rules::reaches(pivot, back, 8.0, &self.blocks);
        let mut far = BEHIND.min(free - 0.2).max(0.6);
        // Not into the ground when looking up.
        while far > 0.6 && {
            let at = pivot + back * far;
            at.y < height(at.x, at.z) + 0.25
        } {
            far -= 0.1;
        }
        self.camera.position = pivot + back * far;
        // From higher up once shot down, or the character falls out of view.
        if self.phase == Phase::Lost {
            let forward = self.camera.forward();
            let ahead = vec3(forward.x, 0.0, forward.z).normalize_or_zero();
            let body = vec3(self.at.x, height(self.at.x, self.at.y) + 0.3, self.at.y);
            self.camera = Camera::new(body - ahead * 2.8 + Vec3::Y * 2.4, body - ahead * 0.5);
        }
    }

    fn chest(&self) -> Vec3 {
        vec3(self.at.x, height(self.at.x, self.at.y) + 1.25, self.at.y)
    }

    /// Where the character stands and which way it faces.
    fn body(&self) -> Mat4 {
        let forward = self.camera.forward();
        let ground = height(self.at.x, self.at.y);
        Mat4::from_translation(vec3(self.at.x, ground, self.at.y))
            * Mat4::from_rotation_y(forward.x.atan2(forward.z))
    }

    /// Which pose of the character is shown.
    fn step_shown(&self) -> usize {
        self.rig.shown(&Pose {
            dead: (self.phase == Phase::Lost).then_some(self.over),
            gait: self.gait,
            walked: self.walked,
            reloaded: (self.reload > 0.0).then(|| 1.0 - self.reload / RELOAD),
            time: self.time,
        })
    }

    fn load() -> Result<Self, Box<dyn Error>> {
        let text = std::fs::read_to_string(LEVEL)
            .map_err(|error| format!("{error}\nRun python3 docs/shooter_game.py first."))?;
        let level: serde_json::Value = serde_json::from_str(&text)?;
        let arena = serde_json::from_value(level["arena"].clone())?;
        let blocks: Vec<[f32; 3]> = serde_json::from_value(level["blocks"].clone())?;
        let block = |[x, z, radius]: [f32; 3]| Block {
            at: vec2(x, z),
            radius,
        };
        let rig = Rig::read(&level)?;
        let mut game = Self::new(arena, blocks.into_iter().map(block).collect(), rig);
        // A level made without Blender says nothing of the drones' parts.
        if !level["drones"].is_null() {
            game.parts = serde_json::from_value(level["drones"].clone())?;
        }
        Ok(game)
    }

    fn restart(&mut self) {
        let time = self.time;
        let rig = std::mem::take(&mut self.rig);
        let parts = std::mem::take(&mut self.parts);
        *self = Self::new(self.arena, std::mem::take(&mut self.blocks), rig);
        self.parts = parts;
        // Time only goes on, for what moves.
        self.time = time;
    }

    /// Turns the camera so that the crosshair is on a point.
    fn aim(&mut self, at: Vec3) {
        // The point beside the head turns with the camera, so a few rounds.
        for _ in 0..3 {
            let pivot = self.pivot();
            self.camera = Camera::new(pivot, at);
            self.follow();
        }
    }

    fn advance(&mut self, seconds: f32, wish: &Wish) {
        self.time += seconds;
        for timer in [
            &mut self.ready,
            &mut self.kick,
            &mut self.flash,
            &mut self.spark.1,
            &mut self.marker,
        ] {
            *timer = (*timer - seconds).max(0.0);
        }
        self.since_hit += seconds;
        if self.phase != Phase::Playing {
            self.over += seconds;
            return;
        }
        self.walk(seconds, wish);
        self.follow();
        self.shoot(seconds, wish);
        self.fly(seconds);
        // A few quiet seconds behind a tree heal.
        if self.since_hit > 4.0 {
            self.health = (self.health + 8.0 * seconds).min(HEALTH);
        }
        if self.health <= 0.0 {
            (self.health, self.reload, self.gait) = (0.0, 0.0, None);
            self.phase = Phase::Lost;
        } else if self.destroyed >= TO_DESTROY {
            self.gait = None;
            self.phase = Phase::Won;
        }
    }

    fn walk(&mut self, seconds: f32, wish: &Wish) {
        let forward = self.camera.forward();
        let ahead = vec2(forward.x, forward.z).normalize_or_zero();
        let way = ahead * wish.walk.y + vec2(-ahead.y, ahead.x) * wish.walk.x;
        let speed = if wish.run { RUN } else { WALK };
        let to = self.at + way.normalize_or_zero() * speed * seconds;
        let to = rules::step(to, RADIUS, self.arena, &self.blocks);
        self.gait = (to.distance(self.at) > seconds * 0.5).then(|| Gait::of(wish.walk, wish.run));
        self.walked += to.distance(self.at);
        self.at = to;
    }

    fn shoot(&mut self, seconds: f32, wish: &Wish) {
        if self.reload > 0.0 {
            self.reload -= seconds;
            if self.reload <= 0.0 {
                (self.reload, self.loaded) = (0.0, MAGAZINE);
            }
            return;
        }
        if (wish.reload && self.loaded < MAGAZINE) || self.loaded == 0 {
            self.reload = RELOAD;
            return;
        }
        if !wish.fire || self.ready > 0.0 {
            return;
        }
        (self.loaded, self.ready, self.kick, self.flash) = (self.loaded - 1, 0.18, 0.12, 0.05);
        // The crosshair's ray, from where it has passed the character.
        let way = self.camera.forward();
        let along = (self.pivot() - self.camera.position).dot(way);
        let from = self.camera.position + way * along;
        let mut far = rules::reaches(from, way, 8.0, &self.blocks).min(60.0);
        let mut hit = None;
        for (n, drone) in self.drones.iter().enumerate() {
            if drone.there
                && let Some(distance) = rules::hits_ball(from, way, drone.at, KINDS[n].radius)
                && distance < far
            {
                (far, hit) = (distance, Some(n));
            }
        }
        self.spark = (from + way * (far - 0.05), 0.08);
        if let Some(n) = hit {
            let drone = &mut self.drones[n];
            drone.hits += 1;
            drone.flinch = 0.15;
            self.marker = 0.15;
            if drone.hits >= KINDS[n].hits {
                drone.there = false;
                drone.comes_in = 2.0;
                self.destroyed += 1;
                self.spark = (drone.at, 0.3);
            }
        }
    }

    fn fly(&mut self, seconds: f32) {
        let eyes = self.chest();
        let coming = self.drones.iter().filter(|drone| drone.there).count() as u32;
        let mut wanted = TO_DESTROY - self.destroyed.min(TO_DESTROY) - coming;
        for (n, drone) in self.drones.iter_mut().enumerate() {
            let kind = &KINDS[n];
            if !drone.there {
                drone.comes_in -= seconds;
                if drone.comes_in <= 0.0 && wanted > 0 {
                    wanted -= 1;
                    // Ahead of the player, somewhere among the trees.
                    let forward = self.camera.forward();
                    let angle = forward.z.atan2(forward.x) + self.random.between(-1.2, 1.2);
                    let far = self.random.between(15.0, 20.0);
                    let at = (self.at + Vec2::from_angle(angle) * far).clamp_length_max(self.arena);
                    drone.at = vec3(at.x, height(at.x, at.y) + 3.5, at.y);
                    drone.there = true;
                    drone.hits = 0;
                    drone.wait = 2.0;
                }
                continue;
            }
            drone.flinch = (drone.flinch - seconds).max(0.0);
            let to = eyes - drone.at;
            let flat = vec2(to.x, to.z);
            let far = flat.length().max(0.01);
            let toward = flat / far;
            let around = vec2(-toward.y, toward.x) * drone.side;
            let closing = ((far - kind.keeps) / 3.0).clamp(-1.0, 1.0);
            // What flies into the player comes straight on, with a little weaving.
            let sideways = if kind.keeps > 0.0 { 1.1 } else { 0.4 };
            let step = (toward * closing * 2.6 + around * sideways) * kind.speed * seconds;
            let moved = rules::step(
                vec2(drone.at.x, drone.at.z) + step,
                kind.radius,
                self.arena,
                &self.blocks,
            );
            let mut wanted_height = height(moved.x, moved.y)
                + drone.high
                + 0.25 * (self.time * 2.0 + drone.high * 7.0).sin();
            // A mine drops to the chest as it gets close.
            if kind.keeps == 0.0 && far < 5.0 {
                wanted_height = eyes.y;
            }
            let up = (wanted_height - drone.at.y) * (seconds * 2.0).min(1.0);
            drone.at = vec3(moved.x, drone.at.y + up, moved.y);
            if kind.keeps == 0.0 {
                // It goes off against the player, which doesn't count as shot down.
                if drone.at.distance(eyes) < 1.1 {
                    self.health -= kind.damage;
                    self.since_hit = 0.0;
                    self.spark = (drone.at, 0.3);
                    drone.there = false;
                    drone.comes_in = 3.0;
                }
                continue;
            }
            drone.wait -= seconds;
            let way = (eyes - drone.at).normalize_or_zero();
            let seen = rules::reaches(drone.at, way, 8.0, &self.blocks) > to.length();
            if drone.wait <= 0.0 && seen && far < 24.0 {
                let turn = Quat::from_rotation_y(to.x.atan2(to.z));
                for muzzle in self.parts[n].muzzles() {
                    let from = drone.at + turn * muzzle;
                    if let Some(bolt) = self.bolts.iter_mut().find(|bolt| bolt.left <= 0.0) {
                        *bolt = Bolt {
                            at: from,
                            way: (eyes - from).normalize_or_zero(),
                            left: 3.0,
                            speed: kind.bullet,
                            damage: kind.damage,
                        };
                    }
                }
                drone.wait = self.random.between(kind.waits[0], kind.waits[1]);
            }
        }
        for bolt in &mut self.bolts {
            if bolt.left <= 0.0 {
                continue;
            }
            let length = bolt.speed * seconds;
            bolt.left -= seconds;
            // The player, as a ball around the chest, so that stepping aside dodges a bolt.
            let hit = rules::hits_ball(bolt.at, bolt.way, eyes, 0.4).is_some_and(|d| d <= length);
            if hit {
                self.health -= bolt.damage;
                self.since_hit = 0.0;
                bolt.left = 0.0;
            } else if rules::reaches(bolt.at, bolt.way, 8.0, &self.blocks) <= length {
                bolt.left = 0.0;
            }
            bolt.at += bolt.way * length;
        }
    }

    /// Where the pistol is: in the character's hand.
    fn gun(&self) -> Mat4 {
        if let Some(hand) = self.rig.hand(self.step_shown()) {
            return self.body() * Mat4::from_translation(vec3(0.0, 0.0, -self.kick * 0.3)) * hand;
        }
        let reload = (self.reload / RELOAD * std::f32::consts::PI).sin();
        let place = self.rig.grip + vec3(0.0, -0.1 * reload, -self.kick * 0.3);
        self.body()
            * Mat4::from_translation(place)
            * Mat4::from_rotation_x(-self.kick * 1.8 + reload * 0.7)
            // The model points along x.
            * Mat4::from_rotation_y(-std::f32::consts::FRAC_PI_2)
    }

    /// Where a group is, or nothing while it isn't to be seen.
    fn place_of(&self, name: &str) -> Option<Mat4> {
        let mut words = name.split(' ');
        let kind = words.next().unwrap_or_default();
        let n = words.next().and_then(|n| n.parse::<usize>().ok());
        match (kind, n) {
            ("hero", Some(n)) => (n == self.step_shown()).then(|| self.body()),
            ("gun", _) => Some(self.gun()),
            ("flash" | "muzzle", _) => (self.flash > 0.0)
                .then(|| self.gun() * Mat4::from_translation(vec3(0.21, 0.055, 0.0))),
            ("spark", _) => (self.spark.1 > 0.0).then(|| {
                let size = 1.0 + (self.spark.1 - 0.08).max(0.0) * 25.0;
                Mat4::from_translation(self.spark.0) * Mat4::from_scale(Vec3::splat(size))
            }),
            ("drone", Some(n)) => self.drone_place(n),
            // A rotor of drone n, the k-th of them.
            ("rotor", Some(n)) => {
                let k: usize = words.next()?.parse().ok()?;
                let hub = Vec3::from(*self.parts.get(n)?.rotors.get(k)?);
                let way = if k.is_multiple_of(2) { 37.0 } else { -37.0 };
                let turn = Mat4::from_rotation_y(self.time * way);
                Some(self.drone_place(n)? * Mat4::from_translation(hub) * turn)
            }
            ("bolt", Some(n)) => (self.bolts.get(n).filter(|b| b.left > 0.0)).map(|bolt| {
                let turn = Quat::from_rotation_arc(Vec3::Z, bolt.way);
                Mat4::from_rotation_translation(turn, bolt.at)
            }),
            _ => None,
        }
    }

    /// Where a drone is and how it is turned: towards the player.
    fn drone_place(&self, n: usize) -> Option<Mat4> {
        let drone = self.drones.get(n).filter(|d| d.there)?;
        let to = self.chest() - drone.at;
        Some(
            Mat4::from_translation(drone.at + Vec3::Y * drone.flinch * 0.6)
                * Mat4::from_rotation_y(to.x.atan2(to.z))
                * Mat4::from_rotation_z(drone.flinch * 3.0),
        )
    }

    fn text(&self) -> (String, Option<&'static str>) {
        let ammunition = if self.reload > 0.0 {
            "reloading".to_string()
        } else {
            format!("{} / {MAGAZINE}", self.loaded)
        };
        let line = format!(
            "Health {:.0}     Pistol {ammunition}     Drones {} of {TO_DESTROY}",
            self.health.ceil(),
            self.destroyed
        );
        let end = match self.phase {
            Phase::Won => Some("The forest is quiet. Enter plays again."),
            Phase::Lost => Some("You were shot down. Enter tries again."),
            Phase::Playing => None,
        };
        (line, end)
    }

    fn frame(&self, settings: Settings) -> Frame {
        Frame {
            camera: self.camera,
            time: self.time,
            settings,
            grid: false,
        }
    }
}

/// The scene, with everything that moves ready to be moved.
fn scene(largest_buffer: u64) -> Result<(Scene, Vec<Group>), Box<dyn Error>> {
    let document = Document::open(Path::new(SCENE))
        .map_err(|error| format!("{error}\nRun python3 docs/shooter_game.py first."))?;
    let mut library = Library::new();
    library.largest_buffer = largest_buffer;
    library.cache = TextureCache::of_this_computer();
    if let Some(error) = library.load_all(&document).into_iter().next() {
        return Err(error.into());
    }
    // The scene sorts its objects, so what moves is told apart by where it is: each is put at a
    // place of its own, far from everything, and found there again.
    let mut document = document;
    let mut groups: Vec<Group> = Vec::new();
    let mut marks: Vec<(Vec3, Vec3, usize)> = Vec::new();
    let mut lamps = 0;
    let mut bulbs = Vec::new();
    for object in &mut document.objects {
        let lamp = (object.shape == crate::document::Shape::Lamp).then(|| {
            lamps += 1;
            lamps - 1
        });
        let Some((name, _)) = object.name.split_once('|') else {
            continue;
        };
        let index = groups.iter().position(|group| group.name == name);
        let index = index.unwrap_or_else(|| {
            groups.push(Group {
                name: name.into(),
                ..Group::default()
            });
            groups.len() - 1
        });
        let mark = vec3(5000.0 + 10.0 * marks.len() as f32, 0.0, 0.0);
        marks.push((mark, object.position, index));
        object.position = mark;
        if lamp.is_some() {
            groups[index].lamp = lamp;
            bulbs.push(mark);
        }
    }
    let mut scene = library.scene(&document, Moves::Nothing);
    for at in 0..scene.objects.len() {
        let transform = scene.objects[at].transform;
        let place = transform.w_axis.truncate();
        let Some(&(mark, own, index)) = marks.iter().find(|mark| mark.0 == place) else {
            continue;
        };
        // A lamp would be drawn as a glowing ball.
        if bulbs.contains(&mark) {
            scene.objects[at].transform = Mat4::from_scale(Vec3::ZERO);
            continue;
        }
        let own = Mat4::from_translation(own - mark) * transform;
        groups[index].objects.push((at, own));
        let placed = Placed::new(at, Vec3::ZERO, Mat4::from_scale(Vec3::ZERO));
        scene.objects[at].motion = Some(Motion::Placed(Box::new(placed)));
    }
    // Lamps that move have to say so before the renderer is made.
    for group in &groups {
        if let Some(at) = group.lamp {
            scene.lights[at].keys = Some(fixed(scene.lights[at].clone()));
        }
    }
    Ok((scene, groups))
}

/// Keys say that a lamp changes, so that it is sent again in every frame.
// `LightKeys` is an `Arc`, and a lamp is only ever used on the thread that draws.
#[allow(clippy::arc_with_non_send_sync)]
fn fixed(lamp: Lamp) -> LightKeys {
    Arc::new(move |_| lamp.clone())
}

/// Moves what is drawn to where the game has it.
fn place(game: &Game, groups: &[Group], scene: &mut Scene) {
    let hidden = Mat4::from_scale(Vec3::ZERO);
    for group in groups {
        let place = game.place_of(&group.name);
        for &(at, own) in &group.objects {
            if let Some(Motion::Placed(placed)) = &mut scene.objects[at].motion {
                placed.add(game.time, place.map_or(hidden, |place| place * own));
            }
        }
        if let Some(at) = group.lamp {
            let mut lamp = scene.lights[at].clone();
            // Under the ground, where it lights nothing, while its group is not there.
            lamp.position = place.map_or(vec3(0.0, -100.0, 0.0), |place| {
                let ahead = if group.name.starts_with("drone") {
                    vec3(0.0, -0.3, 0.6)
                } else {
                    Vec3::ZERO
                };
                place.transform_point3(ahead)
            });
            lamp.keys = Some(fixed(lamp.clone()));
            scene.lights[at] = lamp;
        }
    }
}

fn settings() -> Result<Settings, String> {
    Settings::parse("high+scale67")
}

/// Plays a little without a window, saves what is seen, and says how long a frame takes.
pub fn pictures(out: &Path, settings: Option<Settings>) -> Result<(), Box<dyn Error>> {
    let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
    let mut game = Game::load()?;
    let (scene, groups) = scene(gpu.largest_buffer())?;
    println!("{} triangles", scene.triangles());
    let size = uvec2(1920, 1080);
    let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
    let canvas = Canvas::new(&gpu, size);
    std::fs::create_dir_all(out)?;
    let settings = match settings {
        Some(settings) => settings,
        None => self::settings()?,
    };
    let mut shot = |game: &mut Game, frames: u32, fire: bool, name: &str| {
        let start = Instant::now();
        for n in 0..frames {
            let wish = Wish {
                fire: fire && n + 1 == frames,
                ..Wish::default()
            };
            game.advance(1.0 / 30.0, &wish);
            // Kept alive for the pictures.
            game.health = HEALTH;
            place(game, &groups, &mut renderer.scene);
            renderer.draw(&canvas.view, &game.frame(settings), None);
            gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        }
        let each = start.elapsed().as_secs_f64() * 1000.0 / f64::from(frames);
        println!("{name}: {each:.1} ms a frame");
        canvas.read(&gpu)?.save(&out.join(format!("{name}.png")))?;
        Ok::<_, Box<dyn Error>>(())
    };
    shot(&mut game, 8, false, "shooter-start")?;
    // Long enough for the first drone to come near, then aimed at it.
    for _ in 0..150 {
        game.advance(1.0 / 30.0, &Wish::default());
        game.health = HEALTH;
    }
    let drone = game.drones[0].at;
    game.aim(drone);
    shot(&mut game, 8, true, "shooter-drone")?;
    Ok(())
}

struct App {
    game: Game,
    keys: HashSet<KeyCode>,
    pressed: HashSet<KeyCode>,
    clicked: bool,
    /// How far the mouse moved since the last frame.
    mouse: Vec2,
    held: bool,
    shown: Option<(Arc<Window>, WindowTarget, Vec<Group>)>,
    interface: egui::Context,
    last: Instant,
    /// Frames and seconds since the frame rate was last worked out.
    counted: (u32, f32),
    fps: f32,
}

impl App {
    /// Holds the mouse pointer for looking around, or lets it go.
    fn hold(&mut self, hold: bool) {
        let Some((window, ..)) = &self.shown else {
            return;
        };
        self.held = hold
            && window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
                .inspect_err(|error| log::warn!("could not capture the mouse: {error}"))
                .is_ok();
        if !self.held {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
        }
        window.set_cursor_visible(!self.held);
    }

    fn hud(&self, size: UVec2, scale: f32) -> Picture {
        let (line, end) = self.game.text();
        self.interface.set_pixels_per_point(scale);
        let screen = egui::vec2(size.x as f32, size.y as f32) / scale;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
            ..Default::default()
        };
        let output = self.interface.run_ui(input, |ui| {
            let painter = ui.painter();
            let area = ui.ctx().content_rect();
            // The scene is drawn to an image of its own, so it has to be painted under the rest.
            let whole = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            painter.image(VIEWPORT, area, whole, egui::Color32::WHITE);
            // Red at the edges after a hit.
            if self.game.health < HEALTH && self.game.since_hit < 0.5 {
                let strength = (1.0 - self.game.since_hit * 2.0) * 160.0;
                let red = egui::Color32::from_rgba_unmultiplied(200, 20, 10, strength as u8);
                let edge = egui::Stroke::new(36.0, red);
                painter.rect_stroke(area, 0.0, edge, egui::StrokeKind::Inside);
            }
            let middle = area.center();
            let color = if self.game.marker > 0.0 {
                egui::Color32::from_rgb(255, 90, 60)
            } else {
                egui::Color32::from_white_alpha(220)
            };
            for way in [egui::vec2(1.0, 0.0), egui::vec2(0.0, 1.0)] {
                for side in [-1.0, 1.0] {
                    let line = [middle + way * side * 5.0, middle + way * side * 12.0];
                    painter.line_segment(line, egui::Stroke::new(2.0, color));
                }
            }
            let write = |at: egui::Pos2, align, text: &str, size| {
                let font = egui::FontId::proportional(size);
                let shadow = at + egui::vec2(1.5, 1.5);
                painter.text(shadow, align, text, font.clone(), egui::Color32::BLACK);
                painter.text(at, align, text, font, egui::Color32::WHITE);
            };
            let corner = area.left_top() + egui::vec2(16.0, 12.0);
            write(corner, egui::Align2::LEFT_TOP, &line, 20.0);
            let help = format!(
                "W A S D walk, Shift runs, mouse or arrows look, click or Space fires, R reloads, \
                 Esc frees the mouse, then quits    {:.0} fps",
                self.fps
            );
            let bottom = area.left_bottom() + egui::vec2(16.0, -12.0);
            write(bottom, egui::Align2::LEFT_BOTTOM, &help, 13.0);
            if let Some(end) = end {
                let above = middle - egui::vec2(0.0, 60.0);
                write(above, egui::Align2::CENTER_CENTER, end, 32.0);
            }
        });
        let pixels_per_point = output.pixels_per_point;
        Picture {
            primitives: self.interface.tessellate(output.shapes, pixels_per_point),
            textures: output.textures_delta,
            pixels_per_point,
        }
    }

    fn frame(&mut self) {
        let now = Instant::now();
        let real = (now - self.last).as_secs_f32();
        self.last = now;
        self.counted = (self.counted.0 + 1, self.counted.1 + real);
        if self.counted.1 >= 1.0 {
            self.fps = self.counted.0 as f32 / self.counted.1;
            println!("{:.0} fps, {}", self.fps, self.game.text().0);
            self.counted = (0, 0.0);
        }
        let seconds = real.min(0.05);
        let keys = &self.keys;
        let held = |key| f32::from(keys.contains(&key));
        let turn = vec2(
            held(KeyCode::ArrowRight) - held(KeyCode::ArrowLeft),
            held(KeyCode::ArrowDown) - held(KeyCode::ArrowUp),
        ) * KEY_TURN
            * seconds
            + std::mem::take(&mut self.mouse);
        self.game.camera.look(turn.x, turn.y);
        self.game.follow();
        let wish = Wish {
            walk: vec2(
                held(KeyCode::KeyD) - held(KeyCode::KeyA),
                held(KeyCode::KeyW) - held(KeyCode::KeyS),
            ),
            run: keys.contains(&KeyCode::ShiftLeft) || keys.contains(&KeyCode::ShiftRight),
            fire: self.clicked || self.pressed.contains(&KeyCode::Space),
            reload: self.pressed.contains(&KeyCode::KeyR),
        };
        if self.pressed.contains(&KeyCode::Enter) && self.game.phase != Phase::Playing {
            self.game.restart();
        }
        self.pressed.clear();
        self.clicked = false;
        self.game.advance(seconds, &wish);
        let Some((window, ..)) = &self.shown else {
            return;
        };
        let size = window.inner_size();
        let size = UVec2::new(size.width, size.height);
        let picture = self.hud(size, window.scale_factor() as f32);
        let frame = settings().map(|settings| self.game.frame(settings));
        if let (Some((_, target, groups)), Ok(frame)) = (&mut self.shown, frame) {
            place(&self.game, groups, &mut target.renderer.scene);
            if !target.show(&frame, picture, Some(size), None) {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.shown.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Maximus Shooter")
            .with_inner_size(LogicalSize::new(1280, 720));
        let opened = event_loop.create_window(attributes);
        let window = Arc::new(opened.expect("could not open a window"));
        match scene(1 << 30) {
            Ok((scene, groups)) => {
                let target = pollster::block_on(WindowTarget::new(window.clone(), scene));
                self.shown = Some((window, target, groups));
                self.last = Instant::now();
            }
            Err(error) => {
                eprintln!("error: {error}");
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some((_, target, _)) = &mut self.shown {
                    target.resize(size);
                }
            }
            WindowEvent::Focused(false) => {
                self.keys.clear();
                self.hold(false);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                // The first click takes the mouse, and the next ones fire.
                if self.held {
                    self.clicked = true;
                } else {
                    self.hold(true);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    if event.state == ElementState::Released {
                        self.keys.remove(&key);
                    } else if !event.repeat {
                        self.keys.insert(key);
                        self.pressed.insert(key);
                        if key == KeyCode::Escape {
                            if self.held {
                                self.hold(false);
                            } else {
                                event_loop.exit();
                            }
                        }
                    }
                }
            }
            WindowEvent::RedrawRequested => self.frame(),
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (x, y) } = event
            && self.held
        {
            self.mouse += vec2(x as f32, y as f32);
        }
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some((window, ..)) = &self.shown {
            window.request_redraw();
        }
    }
}

/// Opens a window and plays until it is closed.
pub fn play() -> Result<(), Box<dyn Error>> {
    let mut app = App {
        game: Game::load()?,
        keys: HashSet::new(),
        pressed: HashSet::new(),
        clicked: false,
        mouse: Vec2::ZERO,
        held: false,
        shown: None,
        interface: egui::Context::default(),
        last: Instant::now(),
        counted: (0, 0.0),
        fps: 0.0,
    };
    crate::event_loop()?.run_app(&mut app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays with the pistol aimed at the nearest drone.
    fn play_aimed(game: &mut Game, seconds: f32) {
        for _ in 0..(seconds * 60.0) as u32 {
            let from = game.camera.position;
            let near = (game.drones.iter().filter(|d| d.there))
                .min_by(|a, b| a.at.distance(from).total_cmp(&b.at.distance(from)));
            if let Some(at) = near.map(|drone| drone.at) {
                game.aim(at);
            }
            let wish = Wish {
                fire: true,
                ..Wish::default()
            };
            game.advance(1.0 / 60.0, &wish);
            if game.phase != Phase::Playing {
                return;
            }
        }
    }

    #[test]
    fn a_mine_goes_off_against_the_player() {
        let mut game = Game::new(24.0, Vec::new(), Rig::default());
        let mine = &mut game.drones[3];
        (mine.there, mine.at) = (true, vec3(0.0, 1.5, 7.0));
        game.advance(1.0 / 60.0, &Wish::default());
        assert!(!game.drones[3].there);
        assert_eq!(game.health, HEALTH - KINDS[3].damage);
        assert_eq!(game.destroyed, 0);
    }

    #[test]
    fn shooting_every_drone_wins_and_standing_still_loses() {
        let mut game = Game::new(24.0, Vec::new(), Rig::default());
        play_aimed(&mut game, 120.0);
        assert_eq!((game.phase, game.destroyed), (Phase::Won, TO_DESTROY));
        game.restart();
        assert_eq!((game.health, game.destroyed), (HEALTH, 0));
        for _ in 0..60 * 120 {
            game.advance(1.0 / 60.0, &Wish::default());
        }
        assert_eq!(game.phase, Phase::Lost);
    }
}
