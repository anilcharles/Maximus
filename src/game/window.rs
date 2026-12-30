//! The window of a game, and taking pictures of it without one.

use std::{error::Error, path::PathBuf, sync::Arc, time::Duration, time::Instant};

use bevy_ecs::prelude::*;
use egui::{Align2, Color32, FontId, Id, LayerId, Order, Pos2, Rect, pos2, vec2};
use glam::{UVec2, Vec2};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition},
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::PhysicalKey,
    window::{Window, WindowId},
};

use super::{
    Game,
    draw::{self, Drawer},
    errors,
    files::Files,
    input::{Input, Key},
    prefabs::{Place, Sound, Text, Transform},
};
use crate::{
    camera::Camera,
    gpu::Gpu,
    picture::Canvas,
    renderer::{Frame, Renderer},
    scene::Scene,
    settings::Settings,
    sound::{Heard, Speakers},
    ui_painter::{Picture, UiPainter},
    widgets,
    window_target::{VIEWPORT, WindowTarget, create_viewport},
};

const USAGE: &str = "\
Options of a game made with Maximus:
  --picture FILE.png   save a picture instead of opening a window
  --after SECONDS      how long to play before that (default: 1)
  --hold KEYS          keys that are held meanwhile, such as D,Space
  --size WIDTHxHEIGHT  the size of the picture (default: 1280x720)
  --help               show this text";

/// What was asked for on the command line.
struct Options {
    picture: Option<PathBuf>,
    after: f32,
    hold: Vec<Key>,
    size: UVec2,
    help: bool,
}

impl Options {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut options = Self {
            picture: None,
            after: 1.0,
            hold: Vec::new(),
            size: UVec2::new(1280, 720),
            help: false,
        };
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or(format!("{arg} needs a value"));
            match arg.as_str() {
                "--picture" => options.picture = Some(value()?.into()),
                "--after" => {
                    let text = value()?;
                    let seconds = text
                        .parse()
                        .ok()
                        .filter(|time| (0.0..=600.0).contains(time));
                    options.after = seconds.ok_or(format!("not 0 to 600 seconds: {text:?}"))?;
                }
                "--hold" => {
                    options.hold = value()?
                        .split(',')
                        .map(str::parse)
                        .collect::<Result<_, _>>()?;
                }
                "--size" => {
                    let text = value()?;
                    let sides = text.split_once('x');
                    let sides = sides.and_then(|(x, y)| Some([x.parse().ok()?, y.parse().ok()?]));
                    let sides = sides.filter(|sides| sides.iter().all(|s| (1..=8192).contains(s)));
                    options.size = sides
                        .ok_or(format!("not a size such as 1280x720: {text:?}"))?
                        .into();
                }
                "--help" => options.help = true,
                _ => return Err(format!("unknown option: {arg}")),
            }
        }
        Ok(options)
    }
}

pub fn run(game: Game) {
    // An error is already there if the game uses its own logger.
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn"))
        .try_init();
    errors::install();
    let result = match Options::parse(std::env::args().skip(1)) {
        Err(error) => {
            eprintln!("{error}\n\n{USAGE}");
            std::process::exit(2);
        }
        Ok(options) if options.help => {
            println!("{USAGE}");
            Ok(())
        }
        Ok(options) => match &options.picture {
            Some(_) => save_picture(game, &options),
            None => open(game),
        },
    };
    if let Err(error) = result {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn open(game: Game) -> Result<(), Box<dyn Error>> {
    let mut app = App {
        game,
        interface: interface(),
        speakers: Speakers::default(),
        shown: None,
        pointer: None,
        last_frame: Instant::now(),
    };
    EventLoop::new()?.run_app(&mut app)?;
    Ok(())
}

fn interface() -> egui::Context {
    let interface = egui::Context::default();
    widgets::apply_style(&interface);
    interface
}

struct App {
    game: Game,
    interface: egui::Context,
    speakers: Speakers,
    /// From when the window opens.
    shown: Option<(Arc<Window>, WindowTarget)>,
    pointer: Option<PhysicalPosition<f64>>,
    last_frame: Instant,
}

impl App {
    fn frame(&mut self) {
        let Some((window, target)) = &mut self.shown else {
            return;
        };
        let now = Instant::now();
        // Cap the step, so that nothing jumps through a wall after a long pause.
        let delta = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;

        let size = window.inner_size();
        let size = UVec2::new(size.width, size.height);
        if size.min_element() == 0 {
            // The game stands still, and so do its sounds.
            play_sounds(&mut self.speakers, self.game.world(), true);
            std::thread::sleep(Duration::from_millis(10));
            return;
        }
        let ray = self.pointer.map(|at| {
            let camera = draw::camera(self.game.world());
            let at = Vec2::new(at.x as f32, at.y as f32) / size.as_vec2();
            pointer_ray(&camera, at, size)
        });
        self.game.world().resource_mut::<Input>().ray = ray;
        self.game.advance(delta);
        for problem in play_sounds(&mut self.speakers, self.game.world(), false) {
            eprintln!("error: {problem}");
        }

        self.game.show();
        if let Some(scene) = new_meshes(self.game.world()) {
            target.set_scene(scene, 0.0);
        }
        let frame = frame(self.game.world());
        let scale = window.scale_factor() as f32;
        let picture = draw_interface(&self.interface, self.game.world(), size, scale);
        target.swap_world(&mut self.game.simulation);
        let shown = target.show(now, &frame, picture, size, None);
        target.swap_world(&mut self.game.simulation);
        if !shown {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.shown.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title(&self.game.title)
            .with_inner_size(LogicalSize::new(1280, 720));
        let window = event_loop.create_window(attributes);
        let window = Arc::new(window.expect("could not open a window"));
        // The first frame happens before the graphics card is asked for anything, so that it is only
        // asked once.
        self.game.advance(0.0);
        self.game.show();
        let scene = new_meshes(self.game.world()).expect("nothing was drawn before");
        let target = pollster::block_on(WindowTarget::new(window.clone(), scene));
        self.shown = Some((window, target));
        self.last_frame = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let mut input = self.game.world().resource_mut::<Input>();
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some((_, target)) = &mut self.shown {
                    target.resize(size);
                }
            }
            // Key releases are not delivered while unfocused.
            WindowEvent::Focused(false) => input.release_all(),
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key
                    && let Some(key) = Key::from_code(code)
                {
                    match event.state {
                        ElementState::Pressed => input.press(key),
                        ElementState::Released => input.release(key),
                    }
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => input.click(state == ElementState::Pressed),
            WindowEvent::CursorMoved { position, .. } => self.pointer = Some(position),
            WindowEvent::CursorLeft { .. } => self.pointer = None,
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

/// Lets the sounds of the game be heard from the camera. Returns what went wrong.
fn play_sounds(speakers: &mut Speakers, world: &mut World, paused: bool) -> Vec<String> {
    let camera = draw::camera(world);
    let mut sounds = world.query::<(&Sound, &Transform)>();
    let heard = sounds.iter(world).map(|(sound, transform)| Heard {
        number: sound.number,
        file: &sound.file,
        volume: sound.volume,
        reach: sound.reach,
        repeats: sound.repeats,
        place: transform.position,
    });
    speakers.update(&camera, &heard.collect::<Vec<_>>(), paused)
}

/// All meshes, if the game uses some that the renderer doesn't know.
fn new_meshes(world: &mut World) -> Option<Scene> {
    let mut drawer = world.resource_mut::<Drawer>();
    std::mem::take(&mut drawer.new_meshes).then(|| drawer.scene())
}

fn frame(world: &mut World) -> Frame {
    Frame {
        camera: draw::camera(world),
        time: world.resource::<super::Time>().elapsed,
        settings: Settings::default(),
        grid: false,
    }
}

/// `at` is a place in the window, from 0 to 1 to the right and down.
fn pointer_ray(camera: &Camera, at: Vec2, size: UVec2) -> (glam::Vec3, glam::Vec3) {
    let slopes = camera.slopes(size.x as f32 / size.y as f32);
    let [right, up] = camera.sides();
    let side = (at * 2.0 - 1.0) * slopes;
    let along = camera.forward() + right * side.x - up * side.y;
    (camera.position, along.normalize())
}

/// The viewport, with the texts of the game and problems in its files above it.
fn draw_interface(context: &egui::Context, world: &mut World, size: UVec2, scale: f32) -> Picture {
    let size = size.as_vec2() / scale;
    let whole = Rect::from_min_size(Pos2::ZERO, vec2(size.x, size.y));
    let mut input = egui::RawInput {
        screen_rect: Some(whole),
        ..Default::default()
    };
    let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
    viewport.native_pixels_per_point = Some(scale);
    let mut texts: Vec<_> = world.query::<&Text>().iter(world).cloned().collect();
    let problems = world.resource::<Files>().problems();
    texts.extend(problems.map(|problem| Text {
        text: problem.into(),
        place: Place::BottomLeft,
        size: 15.0,
        color: [1.0, 0.45, 0.4],
    }));
    let output = context.run_ui(input, |ui| {
        let layer = LayerId::new(Order::Foreground, Id::unique("texts"));
        let painter = ui.ctx().layer_painter(layer);
        let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(VIEWPORT, whole, all, Color32::WHITE);
        draw_texts(&painter, whole.shrink(24.0), &texts);
    });
    Picture {
        primitives: context.tessellate(output.shapes, output.pixels_per_point),
        textures: output.textures_delta,
        pixels_per_point: output.pixels_per_point,
    }
}

fn draw_texts(painter: &egui::Painter, area: Rect, texts: &[Text]) {
    for (place, align) in [
        (Place::TopLeft, Align2::LEFT_TOP),
        (Place::Top, Align2::CENTER_TOP),
        (Place::TopRight, Align2::RIGHT_TOP),
        (Place::Center, Align2::CENTER_CENTER),
        (Place::BottomLeft, Align2::LEFT_BOTTOM),
        (Place::Bottom, Align2::CENTER_BOTTOM),
        (Place::BottomRight, Align2::RIGHT_BOTTOM),
    ] {
        let here = texts.iter().filter(|text| text.place == place);
        let lines: Vec<_> = here
            .map(|text| {
                let [red, green, blue] = text.color.map(|part| (part * 255.0) as u8);
                let color = Color32::from_rgb(red, green, blue);
                let font = FontId::proportional(text.size);
                painter.layout(text.text.clone(), font, color, area.width())
            })
            .collect();
        let height = lines.iter().map(|line| line.size().y).sum();
        let mut top = align.align_size_within_rect(vec2(0.0, height), area).top();
        for line in lines {
            let left = align.align_size_within_rect(line.size(), area).left();
            // A shadow, so that it can be read on any background.
            let at = pos2(left, top);
            let shadow = Color32::from_black_alpha(160);
            painter.galley_with_override_text_color(at + vec2(1.5, 1.5), line.clone(), shadow);
            top += line.size().y;
            painter.galley(at, line, Color32::WHITE);
        }
    }
}

fn save_picture(mut game: Game, options: &Options) -> Result<(), Box<dyn Error>> {
    const FRAME: f32 = 1.0 / 60.0;
    let path = options.picture.as_ref().ok_or("no file for the picture")?;
    for key in &options.hold {
        game.hold(*key);
    }
    for _ in 0..(options.after / FRAME).round().max(1.0) as usize {
        game.advance(FRAME);
    }
    game.draw();
    let scene = new_meshes(game.world()).ok_or("there is nothing to draw")?;
    let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
    let canvas = Canvas::new(&gpu, options.size);
    let format = canvas.view.texture().format();
    let mut renderer = Renderer::new(&gpu, scene, format, options.size);
    let mut painter = UiPainter::new(&gpu.device, format);
    let viewport = create_viewport(&gpu.device, &mut painter, format, options.size);
    let frame = frame(game.world());
    // Upscaling gathers the picture over several frames.
    for _ in 0..16 {
        renderer.draw(&viewport, &frame, game.simulation.snapshot(), None);
    }
    let mut picture = draw_interface(&interface(), game.world(), options.size, 1.0);
    painter.update_textures(&gpu.device, &gpu.queue, &mut picture.textures);
    painter.draw(
        &gpu.device,
        &gpu.queue,
        &canvas.view,
        options.size,
        &picture,
    );
    canvas.read(&gpu)?.save(path)?;
    println!("Saved {}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, String> {
        Options::parse(args.iter().map(ToString::to_string))
    }

    #[test]
    fn options_say_what_is_wrong() {
        let options = parse(&[
            "--picture",
            "a.png",
            "--hold",
            "d,Space",
            "--size",
            "640x360",
        ]);
        let options = options.unwrap();
        assert_eq!(options.hold, [Key::D, Key::Space]);
        assert_eq!(options.size, UVec2::new(640, 360));
        for wrong in [
            &["--after"][..],
            &["--after", "-1"],
            &["--hold", "Fire"],
            &["--size", "0x5"],
            &["--jump"],
        ] {
            assert!(parse(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn the_middle_of_the_window_is_where_the_camera_looks() {
        let target = glam::vec3(1.0, 0.0, -2.0);
        let camera = Camera::new(glam::vec3(4.0, 5.0, 6.0), target);
        let mut input = Input::default();
        input.ray = Some(pointer_ray(&camera, Vec2::splat(0.5), UVec2::new(800, 600)));
        let point = input.pointer_at_height(0.0).unwrap();
        assert!(point.abs_diff_eq(target, 1e-3), "{point}");
    }
}
