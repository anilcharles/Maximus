//! Last Light, walked through: the camera follows the traveller through the maze that
//! docs/last_light_game.py builds. The rules are those of the game, in last_light/rules.rs.

mod rules;

use std::{collections::HashSet, error::Error, path::Path, sync::Arc, time::Instant};

use glam::{Mat4, UVec2, Vec3, uvec2, vec2, vec3};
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
    document::{Document, Library},
    gpu::Gpu,
    picture::{self, Canvas},
    renderer::{Frame, Renderer},
    scene::{Light as Lamp, LightKeys, Motion, Placed, Scene},
    settings::Settings,
    texture_cache::TextureCache,
    ui_painter::Picture,
    window_target::{VIEWPORT, WindowTarget},
};
use rules::{Block, Embers, Light};

const SCENE: &str = "target/last_light/game.json";
const LEVEL: &str = include_str!("../assets/last_light/level.json");

/// How far the middle of the traveller stays away from walls.
const RADIUS: f32 = 0.35;
const SPEED: f32 = 4.0;
/// What burns away in a second, of 100.
const BURN: f32 = 2.0;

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
    fn new() -> Result<Self, Box<dyn Error>> {
        let level: serde_json::Value = serde_json::from_str(LEVEL)?;
        let objects = level["objects"]
            .as_array()
            .ok_or("the level has no objects")?;
        let vector = |value: &serde_json::Value| serde_json::from_value::<Vec3>(value.clone());
        let of = |kind: &str| {
            let is = |o: &&serde_json::Value| {
                o["name"]
                    .as_str()
                    .is_some_and(|name| name.split(' ').next() == Some(kind))
            };
            objects.iter().filter(is).collect::<Vec<_>>()
        };
        let places = |kind: &str| -> Result<Vec<Vec3>, serde_json::Error> {
            of(kind)
                .iter()
                .map(|o| Ok(vector(&o["position"])?.with_y(0.0)))
                .collect()
        };
        let block = |o: &serde_json::Value| -> Result<Block, serde_json::Error> {
            let (at, half) = (vector(&o["position"])?, vector(&o["scale"])? / 2.0);
            Ok(Block {
                from: [at.x - half.x - RADIUS, at.z - half.z - RADIUS],
                to: [at.x + half.x + RADIUS, at.z + half.z + RADIUS],
            })
        };
        let first = |kind: &str| -> Result<Vec3, Box<dyn Error>> {
            Ok(*places(kind)?
                .first()
                .ok_or_else(|| format!("the level has no {kind}"))?)
        };
        let start = first("Start")?;
        let embers = places("Ember")?;
        Ok(Self {
            walls: of("Wall")
                .into_iter()
                .map(block)
                .collect::<Result<_, _>>()?,
            gate_block: block(of("Gate").first().ok_or("the level has no gate")?)?,
            gate: first("Gate")?,
            exit: first("Exit")?,
            at: start,
            facing: 0.0,
            light: Light::FULL,
            found: Embers::new(embers.len() as u32),
            embers: embers.into_iter().map(|at| (at, false)).collect(),
            shades: (places("Shade")?.into_iter())
                .map(|at| Shade {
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
        })
    }

    /// The scene, with everything that moves ready to be moved.
    fn scene(&mut self, gpu_largest: u64) -> Result<Scene, Box<dyn Error>> {
        let document = Document::open(Path::new(SCENE))
            .map_err(|error| format!("{error}\nRun python3 docs/last_light_game.py first."))?;
        let mut library = Library::new();
        library.largest_buffer = gpu_largest;
        library.cache = TextureCache::of_this_computer();
        if let Some(error) = library.load_all(&document).into_iter().next() {
            return Err(error.into());
        }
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
            } else if object.shape == crate::document::Shape::Lamp {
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

    fn restart(&mut self) -> Result<(), Box<dyn Error>> {
        let (groups, time) = (std::mem::take(&mut self.groups), self.time);
        *self = Self::new()?;
        (self.groups, self.time) = (groups, time);
        Ok(())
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
                        (Mat4::from_translation(Vec3::Y * bob), 1.0, 1.0)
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
                // shade most of the floor. An ember's lamp stays where it is. The shades' go
                // with their model.
                if group.name == "hero" {
                    lamp.position = self.at + vec3(0.3, 2.0, -0.6);
                } else if !group.name.starts_with("ember") {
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
            "Light {:.0}    Embers {} of {}",
            self.light.left().ceil(),
            self.found.found(),
            self.found.all()
        );
        let end = match self.phase {
            Phase::Won => Some("You got out. Enter plays again."),
            Phase::Lost => Some("Your light went out. Enter tries again."),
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
    let mut game = Game::new()?;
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
    game.at = game.embers[1].0 + vec3(-2.0, 0.0, 0.0);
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
        if self.pressed.contains(&KeyCode::Enter)
            && self.game.phase != Phase::Playing
            && let Err(error) = self.game.restart()
        {
            log::warn!("{error}");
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
            if !target.show(&frame, picture, Some(size), None, false) {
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
        crate::app_icon::show(&window);
        match self.game.scene(1 << 30) {
            Ok(scene) => {
                let target = pollster::block_on(WindowTarget::new(window.clone(), scene));
                self.shown = Some((window, target));
                self.last = Instant::now();
            }
            Err(error) => {
                eprintln!("error: {error}");
                #[cfg(windows)]
                crate::windows_start::say(&error.to_string());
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
        game: Game::new()?,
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

    #[test]
    fn walls_stop_the_traveller_and_embers_are_found() {
        let mut game = Game::new().unwrap();
        for _ in 0..600 {
            game.advance(1.0 / 60.0, Vec3::NEG_Z, false);
        }
        assert!(rules::is_free([game.at.x, game.at.z], &game.walls));
        game.restart().unwrap();
        game.at = game.embers[0].0;
        game.advance(1.0 / 60.0, Vec3::ZERO, false);
        assert_eq!(game.found.found(), 1);
    }
}
