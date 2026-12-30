//! Last Light, walked through: the camera follows the traveller through a maze that is new every
//! time, built from the pieces of docs/last_light_game.py. The rules are in last_light/rules.rs.

mod maze;
mod rules;

use std::{collections::HashSet, error::Error, path::Path, sync::Arc, time::Instant};

use glam::{Mat4, Quat, UVec2, Vec3, uvec2, vec2, vec3};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

use crate::{
    animation::Moves,
    camera::Camera,
    document::{Document, Library, Object, Shape},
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
use maze::{COLUMNS, Maze, ROWS, SIZE};
use rules::{Block, Embers, Light};

const SCENE: &str = "target/last_light/game.json";

/// How far the middle of the traveller stays away from walls.
const RADIUS: f32 = 0.35;
const SPEED: f32 = 4.0;
/// What burns away in a second, of 100.
const BURN: f32 = 1.2;

/// What moves together: the traveller, an ember, a shade or the gate.
#[derive(Default)]
struct Group {
    name: String,
    objects: Vec<usize>,
    lamps: Vec<(usize, Lamp)>,
}

struct Shade {
    at: Vec3,
    facing: f32,
    afraid: f32,
}

#[derive(PartialEq)]
enum Phase {
    Playing,
    Won,
    Lost,
}

struct Game {
    maze: Maze,
    seed: u64,
    /// The pieces that mazes are built from, loaded once.
    kit: Option<(Document, Library)>,
    walls: Vec<Block>,
    /// The gate blocks the way until every ember is found.
    gate_block: Block,
    gate: Vec3,
    exit: Vec3,
    at: Vec3,
    facing: f32,
    light: Light,
    embers: Vec<(Vec3, bool)>,
    found: Embers,
    shades: Vec<Shade>,
    flare: f32,
    gate_down: f32,
    time: f32,
    walked: f32,
    phase: Phase,
    groups: Vec<Group>,
}

impl Game {
    fn new(seed: u64) -> Self {
        let maze = Maze::new(seed);
        let block = |at: Vec3, half_x: f32, half_z: f32| Block {
            from: [at.x - half_x - RADIUS, at.z - half_z - RADIUS],
            to: [at.x + half_x + RADIUS, at.z + half_z + RADIUS],
        };
        let mut walls = Vec::new();
        for c in 0..COLUMNS {
            for r in 0..ROWS {
                if maze.is_wall(Some(c), Some(r)) {
                    walls.push(block(maze::middle(c, r), SIZE / 2.0, SIZE / 2.0));
                }
            }
        }
        Self {
            seed,
            kit: None,
            walls,
            gate_block: block(maze.gate, 0.25, SIZE / 2.0),
            gate: maze.gate,
            exit: maze.exit,
            at: maze.start,
            facing: 0.0,
            light: Light::FULL,
            found: Embers::new(maze.embers.len() as u32),
            embers: maze.embers.iter().map(|&at| (at, false)).collect(),
            shades: (maze.shades.iter())
                .map(|&at| Shade {
                    at,
                    facing: 0.0,
                    afraid: 0.0,
                })
                .collect(),
            flare: 0.0,
            gate_down: 0.0,
            time: 0.0,
            walked: 0.0,
            phase: Phase::Playing,
            groups: Vec::new(),
            maze,
        }
    }

    /// The scene, with everything that moves ready to be moved.
    fn scene(&mut self, gpu_largest: u64) -> Result<Scene, Box<dyn Error>> {
        if self.kit.is_none() {
            let kit = Document::open(Path::new(SCENE))
                .map_err(|error| format!("{error}\nRun python3 docs/last_light_game.py first."))?;
            let mut library = Library::new();
            library.largest_buffer = gpu_largest;
            library.cache = TextureCache::of_this_computer();
            if let Some(error) = library.load_all(&kit).into_iter().next() {
                return Err(error.into());
            }
            if !kit
                .objects
                .iter()
                .any(|object| object.name.starts_with("core|"))
            {
                return Err(
                    format!("{SCENE} is old. Run python3 docs/last_light_game.py again.").into(),
                );
            }
            self.kit = Some((kit, library));
        }
        let (kit, library) = self.kit.as_ref().expect("loaded above");
        let mut document = kit.clone();
        document.objects = build(&self.maze, self.seed, &kit.objects);
        let mut scene = library.scene(&document, Moves::Nothing);
        self.groups.clear();
        let mut lamps = 0;
        let mut bulbs = Vec::new();
        for object in &document.objects {
            let group = object.name.split('|').next().unwrap_or_default();
            let index = self.groups.iter().position(|known| known.name == group);
            let index = index.unwrap_or_else(|| {
                let name = group.into();
                self.groups.push(Group {
                    name,
                    ..Group::default()
                });
                self.groups.len() - 1
            });
            if let Some(mesh) = &object.mesh {
                let drawn = &mesh.drawn().mesh;
                for (at, instance) in scene.objects.iter().enumerate() {
                    if Arc::ptr_eq(&scene.meshes[instance.mesh], drawn) && !group.is_empty() {
                        self.groups[index].objects.push(at);
                    }
                }
            } else if object.shape == Shape::Lamp {
                bulbs.push(object.position);
                if !group.is_empty() {
                    let lamp = scene.lights[lamps].clone();
                    self.groups[index].lamps.push((lamps, lamp));
                }
                lamps += 1;
            }
        }
        // Lamps would be drawn as glowing balls. The flames that are modelled stand for them.
        for instance in &mut scene.objects {
            let place = instance.transform.w_axis.truncate();
            if bulbs.iter().any(|bulb| bulb.distance_squared(place) < 1e-6) {
                instance.transform = Mat4::from_scale(Vec3::ZERO);
            }
        }
        for group in &self.groups {
            for &at in &group.objects {
                let placed = Placed::new(at, Vec3::ZERO, Mat4::IDENTITY);
                scene.objects[at].motion = Some(Motion::Placed(Box::new(placed)));
            }
        }
        // Lamps that move have to say so before the renderer is made.
        for (at, first) in self.groups.iter().flat_map(|group| &group.lamps) {
            scene.lights[*at].keys = Some(fixed(first.clone()));
        }
        Ok(scene)
    }

    /// Goes on to another maze. Its scene has to be made again.
    fn restart(&mut self) {
        let (kit, time) = (self.kit.take(), self.time);
        *self = Self::new(self.seed.wrapping_add(1));
        (self.kit, self.time) = (kit, time);
    }

    /// Plays a step: `way` is where the keys point, along x and z.
    fn advance(&mut self, seconds: f32, way: Vec3, flare: bool) {
        self.time += seconds;
        debug_assert!(self.light.is_valid() && self.found.is_valid());
        if self.phase != Phase::Playing {
            return;
        }
        let way = way.normalize_or_zero() * SPEED * seconds;
        if way != Vec3::ZERO {
            let mut blocks = self.walls.clone();
            if !self.found.open_the_gate() {
                blocks.push(self.gate_block);
            }
            let [x, z] = rules::step([self.at.x, self.at.z], [way.x, way.z], &blocks);
            self.walked += vec2(x - self.at.x, z - self.at.z).length();
            self.at = vec3(x, 0.0, z);
            // The model faces away from the camera, towards -z.
            let wanted = (-way.x).atan2(-way.z);
            let turn = (wanted - self.facing + 3.0 * std::f32::consts::PI)
                .rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            self.facing += turn * (seconds * 12.0).min(1.0);
        }
        self.light = self.light.burn(BURN * seconds);
        for (at, found) in &mut self.embers {
            if !*found && at.distance(self.at) < 0.8 {
                *found = true;
                self.found = self.found.find();
                self.light = self.light.feed(20.0);
            }
        }
        self.flare = (self.flare - seconds).max(0.0);
        if flare && let Some(left) = self.light.flare(12.0) {
            self.light = left;
            self.flare = 0.5;
            for shade in &mut self.shades {
                if shade.at.distance(self.at) < 6.0 {
                    shade.afraid = 3.0;
                }
            }
        }
        for shade in &mut self.shades {
            shade.afraid = (shade.afraid - seconds).max(0.0);
            let to = self.at - shade.at;
            let distance = to.length();
            if distance > 8.0 {
                continue;
            }
            // Its model looks towards +z.
            shade.facing = to.x.atan2(to.z);
            let step = to.normalize_or_zero() * 2.0 * seconds;
            if shade.afraid > 0.0 {
                shade.at -= step;
            } else if distance > 0.9 {
                shade.at += step;
            } else {
                self.light = self.light.burn(20.0 * seconds);
            }
        }
        if self.found.open_the_gate() {
            self.gate_down = (self.gate_down + seconds).min(1.5);
        }
        if self.at.distance(self.exit) < 1.0 {
            self.phase = Phase::Won;
        } else if self.light.is_out() {
            self.phase = Phase::Lost;
        }
    }

    /// Moves what is drawn to where the game has it.
    fn place(&self, scene: &mut Scene) {
        for group in &self.groups {
            let number = group
                .name
                .split(' ')
                .nth(1)
                .and_then(|n| n.parse::<usize>().ok());
            let (place, power, range) = match (group.name.split(' ').next(), number) {
                (Some("hero"), _) => {
                    let bob = (self.walked * 7.0).sin().abs() * 0.035;
                    let part = self.light.left() / 100.0;
                    let flicker = 1.0 + 0.06 * (self.time * 11.0).sin() * (self.time * 4.3).sin();
                    (
                        Mat4::from_translation(self.at + Vec3::Y * bob)
                            * Mat4::from_rotation_y(self.facing),
                        (0.6 + 1.8 * part + 12.0 * self.flare) * flicker,
                        0.45 + 0.55 * part + self.flare,
                    )
                }
                (Some("ember"), Some(n)) if n < self.embers.len() => {
                    if self.embers[n].1 {
                        (Mat4::from_scale(Vec3::ZERO), 0.0, 1.0)
                    } else {
                        let bob = (self.time * 2.0 + n as f32).sin() * 0.08;
                        (
                            Mat4::from_translation(self.embers[n].0 + Vec3::Y * bob),
                            1.0,
                            1.0,
                        )
                    }
                }
                (Some("shade"), Some(n)) if n < self.shades.len() => {
                    let shade = &self.shades[n];
                    let float = 0.06 * (self.time * 1.7 + n as f32).sin();
                    let place = Mat4::from_translation(shade.at + Vec3::Y * float)
                        * Mat4::from_rotation_y(shade.facing);
                    (place, 1.0, 1.0)
                }
                (Some("gate"), _) => {
                    let down = self.gate - Vec3::Y * self.gate_down;
                    (Mat4::from_translation(down), 1.0, 1.0)
                }
                _ => continue,
            };
            for &at in &group.objects {
                if let Some(Motion::Placed(placed)) = &mut scene.objects[at].motion {
                    placed.add(self.time, place);
                }
            }
            for (at, first) in &group.lamps {
                let mut lamp = first.clone();
                // The traveller's light is above them: inside the lantern, its own frame would
                // shade most of the floor. Those of embers and shades go with their model.
                if group.name == "hero" {
                    lamp.position = self.at + vec3(0.3, 2.0, -0.6);
                } else {
                    lamp.position = place.transform_point3(first.position);
                }
                lamp.color *= power;
                lamp.range *= range;
                // Keys say that it changes, so that it is sent again in every frame.
                lamp.keys = Some(fixed(lamp.clone()));
                scene.lights[*at] = lamp;
            }
        }
    }

    fn camera(&self) -> Camera {
        let target = self.at + vec3(0.0, 0.8, -1.2);
        Camera::new(self.at + vec3(0.0, 3.5, 3.1), target)
    }

    fn text(&self) -> (String, Option<&'static str>) {
        let line = format!(
            "Light {:.0}    Embers {} of {}    {}",
            self.light.left().ceil(),
            self.found.found(),
            self.found.all(),
            if self.found.open_the_gate() {
                "The gate is open: leave on the right"
            } else {
                "Find the embers to open the gate"
            }
        );
        let end = match self.phase {
            Phase::Won => Some("You got out. Enter starts a new maze."),
            Phase::Lost => Some("Your light went out. Enter starts a new maze."),
            Phase::Playing => None,
        };
        (line, end)
    }

    fn frame(&self, settings: Settings) -> Frame {
        Frame {
            camera: self.camera(),
            time: self.time,
            settings,
            grid: false,
        }
    }
}

/// The objects of a game: the pieces of the kit, copied to where the maze has its walls.
fn build(maze: &Maze, seed: u64, kit: &[Object]) -> Vec<Object> {
    let mut random = Random::new(seed ^ 0x5eed);
    let group = |object: &Object| {
        object
            .name
            .split('|')
            .next()
            .unwrap_or_default()
            .to_string()
    };
    let is_piece = |name: &str| {
        let kind = name.split(' ').next().unwrap_or_default();
        [
            "face", "core", "link", "rubble", "barrel", "crate", "fire", "arch",
        ]
        .contains(&kind)
    };
    let mut objects: Vec<Object> = (kit.iter())
        .filter(|object| !is_piece(&group(object)))
        .cloned()
        .collect();
    let mut put = |piece: &str, at: Vec3, turn: f32, scale: f32| {
        for object in kit.iter().filter(|object| group(object) == piece) {
            let mut object = object.clone();
            // Without a group: it stays where it is.
            object.name = format!("|{piece}");
            object.position = at + Quat::from_rotation_y(turn.to_radians()) * object.position;
            object.rotation.y += turn;
            object.scale *= scale;
            objects.push(object);
        }
    };
    // The sides of a square: where the next one is, and how a face is turned towards it.
    let sides = [
        (0, 1, 0.0),
        (1, 0, 90.0),
        (0, -1, 180.0),
        (-1, 0, 270.0_f32),
    ];
    let mut faces = Vec::new();
    for c in 0..COLUMNS {
        for r in 0..ROWS {
            if !maze.is_wall(Some(c), Some(r)) {
                continue;
            }
            let at = maze::middle(c, r);
            put("core", at, 0.0, 1.0);
            for (x, y, turn) in sides {
                let next = (c.checked_add_signed(x), r.checked_add_signed(y));
                if maze.is_wall(next.0, next.1) {
                    // Once for each pair of walls.
                    if turn < 180.0 {
                        let between = at + vec3(x as f32, 0.0, y as f32) * SIZE / 2.0;
                        put("link", between, turn + 90.0, 1.0);
                    }
                    continue;
                }
                put(&format!("face {}", random.below(4)), at, turn, 1.0);
                // Only faces inside of the maze have things in front of them.
                if next.0.is_some_and(|c| c < COLUMNS) && next.1.is_some_and(|r| r < ROWS) {
                    faces.push((at, turn));
                }
            }
        }
    }
    let before = |random: &mut Random, off: f32| {
        let (at, turn) = faces[random.below(faces.len())];
        let along = vec3(random.between(-0.8, 0.8), 0.0, SIZE / 2.0 + off);
        at + Quat::from_rotation_y(turn.to_radians()) * along
    };
    for _ in 0..160 {
        let at = before(&mut random, 0.08);
        let piece = format!("rubble {}", random.below(12));
        put(
            &piece,
            at,
            random.between(0.0, 360.0),
            random.between(0.1, 0.3),
        );
    }
    for piece in ["barrel", "crate", "barrel", "crate"] {
        let at = before(&mut random, 0.3);
        put(piece, at, random.between(0.0, 360.0), 1.0);
    }
    for _ in 0..5 {
        let at = before(&mut random, 0.35);
        put("fire", at, random.between(0.0, 360.0), 1.0);
    }
    put("arch", maze.gate, 0.0, 1.0);
    objects
}

/// Keys say that a lamp changes, so that it is sent again in every frame.
// `LightKeys` is an `Arc`, and a lamp is only ever used on the thread that draws.
#[allow(clippy::arc_with_non_send_sync)]
fn fixed(lamp: Lamp) -> LightKeys {
    Arc::new(move |_| lamp.clone())
}

fn settings() -> Result<Settings, String> {
    Settings::parse("high")
}

/// Walks a little without a window, saves what is seen, and says how long a frame takes.
pub fn pictures(out: &Path) -> Result<(), Box<dyn Error>> {
    let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
    let mut game = Game::new(7);
    let scene = game.scene(gpu.largest_buffer())?;
    println!("{} triangles", scene.triangles());
    let size = uvec2(2560, 1440);
    let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
    let canvas = Canvas::new(&gpu, size);
    std::fs::create_dir_all(out)?;
    let settings = settings()?;
    let mut shot =
        |game: &mut Game, way: Vec3, frames: u32, name: &str| -> Result<(), Box<dyn Error>> {
            let start = Instant::now();
            for _ in 0..frames {
                game.advance(1.0 / 60.0, way, false);
                game.place(&mut renderer.scene);
                renderer.draw(&canvas.view, &game.frame(settings), None);
                gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
            }
            let each = start.elapsed().as_secs_f64() * 1000.0 / f64::from(frames);
            println!("{name}: {each:.1} ms a frame, {:.0} fps", 1000.0 / each);
            canvas.read(&gpu)?.save(&out.join(format!("{name}.png")))?;
            Ok(())
        };
    shot(&mut game, Vec3::ZERO, 60, "game-start")?;
    shot(&mut game, Vec3::X, 100, "game-walking")?;
    game.at = game.embers[1].0 + vec3(-0.9, 0.0, 0.0);
    shot(&mut game, Vec3::ZERO, 90, "game-ember")?;
    Ok(())
}

struct App {
    game: Game,
    keys: HashSet<KeyCode>,
    pressed: HashSet<KeyCode>,
    shown: Option<(Arc<Window>, WindowTarget)>,
    interface: egui::Context,
    last: Instant,
    /// Frames and seconds since the frame rate was last worked out.
    counted: (u32, f32),
    fps: f32,
}

impl App {
    fn hud(&self, size: UVec2, scale: f32) -> Picture {
        let (line, end) = self.game.text();
        let fps = self.fps;
        self.interface.set_pixels_per_point(scale);
        let screen = egui::vec2(size.x as f32, size.y as f32) / scale;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
            ..Default::default()
        };
        let output = self.interface.run_ui(input, |ui| {
            let painter = ui.painter();
            let area = ui.ctx().content_rect();
            // The scene is drawn to an image of its own, so it has to be painted under the text.
            let whole = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            painter.image(VIEWPORT, area, whole, egui::Color32::WHITE);
            let write = |at, align, text: &str, size| {
                let font = egui::FontId::proportional(size);
                painter.text(at, align, text, font, egui::Color32::WHITE);
            };
            let corner = area.left_top() + egui::vec2(16.0, 12.0);
            write(corner, egui::Align2::LEFT_TOP, &line, 18.0);
            let help =
                format!("W A S D or arrows walk, Space throws a flare, Esc quits    {fps:.0} fps");
            let bottom = area.left_bottom() + egui::vec2(16.0, -12.0);
            write(bottom, egui::Align2::LEFT_BOTTOM, &help, 14.0);
            if let Some(end) = end {
                write(area.center(), egui::Align2::CENTER_CENTER, end, 32.0);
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
            println!("{:.0} fps", self.fps);
            self.counted = (0, 0.0);
        }
        let held = |a, b| f32::from(self.keys.contains(&a) || self.keys.contains(&b));
        let way = vec3(
            held(KeyCode::KeyD, KeyCode::ArrowRight) - held(KeyCode::KeyA, KeyCode::ArrowLeft),
            0.0,
            held(KeyCode::KeyS, KeyCode::ArrowDown) - held(KeyCode::KeyW, KeyCode::ArrowUp),
        );
        let flare = self.pressed.contains(&KeyCode::Space);
        if self.pressed.contains(&KeyCode::Enter) && self.game.phase != Phase::Playing {
            self.game.restart();
            match self.game.scene(1 << 30) {
                Ok(scene) => {
                    if let Some((_, target)) = &mut self.shown {
                        target.set_scene(scene, self.game.time);
                    }
                }
                Err(error) => log::warn!("{error}"),
            }
        }
        self.pressed.clear();
        self.game.advance(real.min(0.05), way, flare);
        let Some((window, _)) = &self.shown else {
            return;
        };
        let size = window.inner_size();
        let size = UVec2::new(size.width, size.height);
        let picture = self.hud(size, window.scale_factor() as f32);
        let frame = settings().map(|settings| self.game.frame(settings));
        if let (Some((_, target)), Ok(frame)) = (&mut self.shown, frame) {
            self.game.place(&mut target.renderer.scene);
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
            .with_title("Last Light")
            .with_inner_size(LogicalSize::new(1280, 720));
        let opened = event_loop.create_window(attributes);
        let window = Arc::new(opened.expect("could not open a window"));
        match self.game.scene(1 << 30) {
            Ok(scene) => {
                let target = pollster::block_on(WindowTarget::new(window.clone(), scene));
                self.shown = Some((window, target));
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
                if let Some((_, target)) = &mut self.shown {
                    target.resize(size);
                }
            }
            WindowEvent::Focused(false) => self.keys.clear(),
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    if event.state == ElementState::Released {
                        self.keys.remove(&key);
                    } else if !event.repeat {
                        self.keys.insert(key);
                        self.pressed.insert(key);
                        if key == KeyCode::Escape {
                            event_loop.exit();
                        }
                    }
                }
            }
            WindowEvent::RedrawRequested => self.frame(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some((window, _)) = &self.shown {
            window.request_redraw();
        }
    }
}

/// Opens a window and plays until it is closed.
pub fn play() -> Result<(), Box<dyn Error>> {
    let mut app = App {
        game: Game::new(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos() as u64,
        ),
        keys: HashSet::new(),
        pressed: HashSet::new(),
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

    /// Every place that one can walk to from where one stands, in steps of half a meter.
    fn reachable(game: &Game, gate_is_shut: bool) -> HashSet<(i32, i32)> {
        let mut blocks = game.walls.clone();
        if gate_is_shut {
            blocks.push(game.gate_block);
        }
        let mut seen = HashSet::from([half(game.at)]);
        let mut next = vec![half(game.at)];
        while let Some((x, z)) = next.pop() {
            for (x, z) in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
                let at = [x as f32 / 2.0, z as f32 / 2.0];
                let near = at[0].abs() <= 16.0 && at[1].abs() <= 12.0;
                if near && rules::is_free(at, &blocks) && seen.insert((x, z)) {
                    next.push((x, z));
                }
            }
        }
        seen
    }

    fn half(at: Vec3) -> (i32, i32) {
        ((at.x * 2.0).round() as i32, (at.z * 2.0).round() as i32)
    }

    #[test]
    fn every_maze_can_be_won() {
        for seed in 0..2000 {
            let game = Game::new(seed);
            let shut = reachable(&game, true);
            assert_eq!(game.embers.len(), 5);
            for (ember, _) in &game.embers {
                assert!(shut.contains(&half(*ember)), "ember, seed {seed}");
            }
            // In front of the gate, but not out before it opens.
            assert!(shut.contains(&half(game.gate - Vec3::X)), "gate, {seed}");
            assert!(!shut.contains(&half(game.exit)), "way around, {seed}");
            assert!(reachable(&game, false).contains(&half(game.exit)), "{seed}");
            assert_eq!(game.shades.len(), 3);
            for shade in &game.shades {
                assert!(shade.at.distance(game.at) >= 10.0, "shade, seed {seed}");
            }
        }
    }

    #[test]
    fn mazes_differ() {
        let walls = |seed| {
            let maze = Maze::new(seed);
            let all = (0..COLUMNS).flat_map(|c| (0..ROWS).map(move |r| (c, r)));
            all.map(|(c, r)| maze.is_wall(Some(c), Some(r)))
                .collect::<Vec<_>>()
        };
        assert_ne!(walls(1), walls(2));
    }

    #[test]
    fn walls_stop_the_traveller_and_embers_are_found() {
        let mut game = Game::new(1);
        for _ in 0..600 {
            game.advance(1.0 / 60.0, Vec3::NEG_Z, false);
        }
        assert!(rules::is_free([game.at.x, game.at.z], &game.walls));
        game.restart();
        game.at = game.embers[0].0;
        game.advance(1.0 / 60.0, Vec3::ZERO, false);
        assert_eq!(game.found.found(), 1);
    }
}
