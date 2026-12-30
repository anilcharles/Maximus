//! The program: its window, input and main loop, and its command line.

use std::{
    collections::HashSet, error::Error, path::PathBuf, sync::Arc, time::Duration, time::Instant,
};

use glam::{UVec2, Vec3};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Fullscreen, Window, WindowId},
};

use crate::{
    bench,
    editor::{Command, Editor, Level, Play, Request},
    gpu::Gpu,
    long_run,
    preferences::Preferences,
    renderer::Frame,
    scene_file, scenes,
    settings::{self, Settings},
    sound::Speakers,
    ui_painter::Picture,
    widgets,
    window_target::WindowTarget,
};

struct App {
    window: Option<Arc<Window>>,
    target: Option<WindowTarget>,
    /// The interface, and what turns the window's events into input for it.
    interface: egui::Context,
    input: Option<egui_winit::State>,
    editor: Editor,
    speakers: Speakers,
    /// The keys that are held while flying.
    keys: HashSet<KeyCode>,
    mouse_captured: bool,
    /// Where the hidden mouse pointer goes back to, on systems that can't hold it in place.
    pointer_home: Option<PhysicalPosition<f32>>,
    title: String,
    last_frame: Instant,
    /// Where the times of all frames are written.
    frame_log: Option<PathBuf>,
    /// The window's size in pixels, if it was chosen.
    size: Option<UVec2>,
}

impl App {
    fn new(editor: Editor, frame_log: Option<PathBuf>) -> Self {
        let interface = egui::Context::default();
        widgets::apply_style(&interface);
        // A second pass for one frame would do everything twice.
        interface.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
        Self {
            window: None,
            target: None,
            interface,
            input: None,
            editor,
            speakers: Speakers::default(),
            keys: HashSet::new(),
            mouse_captured: false,
            pointer_home: None,
            title: String::new(),
            last_frame: Instant::now(),
            frame_log,
            size: None,
        }
    }

    fn set_mouse_captured(&mut self, capture: bool) {
        let Some(window) = &self.window else { return };
        if capture == self.mouse_captured {
            return;
        }
        self.mouse_captured = if capture {
            // Not every platform supports both modes, so fall back to the other.
            let pointer = self.interface.pointer_latest_pos();
            let scale = self.interface.pixels_per_point();
            window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| {
                    let confined = window.set_cursor_grab(CursorGrabMode::Confined);
                    // It can still move around in the window, unseen.
                    confined.inspect(|()| {
                        self.pointer_home =
                            pointer.map(|at| PhysicalPosition::new(at.x * scale, at.y * scale));
                    })
                })
                .inspect_err(|e| log::warn!("could not capture the mouse: {e}"))
                .is_ok()
        } else {
            if let Some(home) = self.pointer_home.take() {
                let _ = window.set_cursor_position(home);
            }
            let _ = window.set_cursor_grab(CursorGrabMode::None);
            false
        };
        window.set_cursor_visible(!self.mouse_captured);
    }

    /// Returns 1, 0 or -1 depending on which of two opposing keys is held.
    fn axis(&self, positive: KeyCode, negative: KeyCode) -> f32 {
        f32::from(self.keys.contains(&positive)) - f32::from(self.keys.contains(&negative))
    }

    fn stop_flying(&mut self) {
        self.editor.stop_flying();
        self.keys.clear();
        self.set_mouse_captured(false);
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        // Cap the step so a long pause does not fling the camera away.
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        self.editor.advance(dt);
        if self.editor.flying {
            let input = Vec3::new(
                self.axis(KeyCode::KeyD, KeyCode::KeyA),
                self.axis(KeyCode::KeyE, KeyCode::KeyQ),
                self.axis(KeyCode::KeyW, KeyCode::KeyS),
            );
            let fast = [KeyCode::ShiftLeft, KeyCode::ShiftRight]
                .iter()
                .any(|key| self.keys.contains(key));
            self.editor.camera.fly(input, fast, dt);
        }

        let Some(picture) = self.draw_interface(event_loop) else {
            return;
        };
        let paused = self.editor.play == Play::Paused;
        let sounds = self.editor.sounds();
        let problems = (self.speakers).update(&self.editor.camera, &sounds, paused);
        for problem in problems {
            self.editor.say(Level::Warning, problem);
        }
        let title = self.editor.title();
        if let Some(window) = &self.window
            && title != self.title
        {
            window.set_title(&title);
            self.title = title;
        }
        let Some(target) = &mut self.target else {
            return;
        };
        if let Some(scene) = self.editor.take_changed_scene() {
            self.editor.triangles = scene.triangles();
            target.set_scene(scene, self.editor.shown_time());
        }
        let size = self.editor.viewport.rect.size() * picture.pixels_per_point;
        let size = UVec2::new(size.x.round() as u32, size.y.round() as u32);
        let frame = Frame {
            camera: self.editor.camera,
            time: self.editor.shown_time(),
            settings: self.editor.drawn_settings(),
            grid: self.editor.show_grid && self.editor.play == Play::Stopped,
        };
        let path_trace = self.editor.is_path_tracing() && !self.editor.show_start;
        let path_trace = path_trace.then_some(self.editor.path_settings);
        let shown = target.show(now, &frame, picture, size, path_trace);
        self.editor.path_samples = target.path_samples();
        if !shown {
            // Nothing was shown (e.g. minimized), so avoid spinning the CPU.
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Lets the editor react to what happened, and returns how it looks.
    fn draw_interface(&mut self, event_loop: &ActiveEventLoop) -> Option<Picture> {
        let (window, input) = (self.window.clone()?, self.input.as_mut()?);
        let editor = &mut self.editor;
        let context = self.interface.clone();
        let mut request = None;
        let output = context.run_ui(input.take_egui_input(&window), |ui| {
            // A menu closes with Esc, which should do nothing else then.
            let busy = ui.ctx().text_edit_focused() || egui::Popup::is_any_open(ui.ctx());
            if !busy && !editor.is_asking() && !editor.flying {
                ui.input(|input| editor.shortcuts(input));
            }
            request = editor.show(ui);
        });
        input.handle_platform_output(&window, output.platform_output);
        let busy = context.input(|input| input.pointer.any_down()) || context.text_edit_focused();

        for request in editor.run_commands().into_iter().chain(request) {
            match request {
                Request::Quit => event_loop.exit(),
                Request::ToggleFullscreen => {
                    let fullscreen = window.fullscreen().is_none();
                    window.set_fullscreen(fullscreen.then_some(Fullscreen::Borderless(None)));
                }
            }
        }
        editor.finish_frame(busy);
        if !busy {
            editor.remember();
        }
        let flying = editor.flying;
        self.set_mouse_captured(flying);
        let pixels_per_point = output.pixels_per_point;
        Some(Picture {
            primitives: context.tessellate(output.shapes, pixels_per_point),
            textures: output.textures_delta,
            pixels_per_point,
        })
    }

    /// A key while flying. All other keys belong to the editor.
    fn flying_key(&mut self, key: KeyCode, pressed: bool) {
        let settings = &mut self.editor.settings;
        if !pressed {
            self.keys.remove(&key);
        } else if key == KeyCode::Escape {
            self.stop_flying();
        } else if !self.editor.full_window {
            self.keys.insert(key);
        } else if key == KeyCode::KeyP {
            settings.next_preset();
        } else if key == KeyCode::KeyM {
            self.editor.switch_mode();
        } else if let Some(index) = technique_key(key) {
            settings.toggle(index);
        } else {
            self.keys.insert(key);
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Maximus")
            .with_inner_size(LogicalSize::new(1440, 860))
            .with_min_inner_size(LogicalSize::new(1040, 560));
        let attributes = match self.size {
            Some(size) => attributes.with_inner_size(PhysicalSize::new(size.x, size.y)),
            None => attributes,
        };
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("could not open a window"),
        );
        let scene = self.editor.scene();
        self.editor.triangles = scene.triangles();
        let mut target = pollster::block_on(WindowTarget::new(window.clone(), scene));
        if let Some(file) = &self.frame_log
            && let Err(error) = target.log_frames(file)
        {
            self.editor.say(Level::Warning, error);
        }
        self.input = Some(egui_winit::State::new(
            self.interface.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(target.largest_texture() as usize),
        ));
        self.editor.can_upscale = target.renderer.can_upscale();
        self.editor.set_largest_buffer(target.largest_buffer());
        self.editor.can_path_trace = target.can_path_trace();
        if !self.editor.can_path_trace {
            let text = "Path tracing is off: it needs a graphics card with ray queries and timers.";
            self.editor.say(Level::Warning, text);
        }
        self.target = Some(target);
        self.window = Some(window);
        self.last_frame = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let always = matches!(
            event,
            WindowEvent::ModifiersChanged(_)
                | WindowEvent::Focused(_)
                | WindowEvent::MouseInput {
                    state: ElementState::Released,
                    ..
                }
        );
        if let (Some(input), Some(window)) = (&mut self.input, &self.window)
            && (always || !self.editor.flying)
        {
            let _ = input.on_window_event(window, &event);
        }
        match event {
            WindowEvent::CloseRequested => self.editor.commands.push(Command::Quit),
            WindowEvent::Resized(size) => {
                if let Some(target) = &mut self.target {
                    target.resize(size);
                }
            }
            WindowEvent::DroppedFile(path) => {
                let is_scene = path.extension().is_some_and(|ending| ending == "json");
                self.editor.commands.push(if is_scene {
                    Command::OpenFile(path)
                } else {
                    Command::ImportFile(path)
                });
            }
            // Key releases are not delivered while unfocused.
            WindowEvent::Focused(false) => self.stop_flying(),
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Right,
                ..
            } if self.editor.flying && !self.editor.full_window => self.stop_flying(),
            WindowEvent::KeyboardInput { event, .. } if self.editor.flying => {
                if let PhysicalKey::Code(key) = event.physical_key
                    && !event.repeat
                {
                    self.flying_key(key, event.state == ElementState::Pressed);
                }
            }
            WindowEvent::RedrawRequested => self.frame(event_loop),
            _ => {}
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(target) = &mut self.target {
            target.finish_log();
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (x, y) } = event
            && self.mouse_captured
        {
            self.editor.look(x as f32, y as f32);
        }
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

/// On a Mac, the usual menu would quit without asking about unsaved changes.
fn event_loop() -> Result<EventLoop<()>, winit::error::EventLoopError> {
    let mut builder = EventLoop::builder();
    #[cfg(target_os = "macos")]
    winit::platform::macos::EventLoopBuilderExtMacOS::with_default_menu(&mut builder, false);
    builder.build()
}

/// The place in the list of techniques that a number key switches.
fn technique_key(key: KeyCode) -> Option<usize> {
    const KEYS: [KeyCode; 9] = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    KEYS.iter().position(|known| *known == key)
}

const USAGE: &str = "\
Usage: maximus [COMMAND] [OPTION]...

Commands:
  (none)               open the start screen of the editor
  new NAME             make a new game in a folder of this name
  --gpu-info           describe the graphics card and what it supports
  --bench              measure speed, and compare with the reference pictures
  --reference          make the reference pictures, in target/reference
  --demo               play the demo room, or the scene from --open or --scene
  --screenshot FILE    save a picture of a scene
  --long-run SECONDS   time every frame of a scene, for each choice of --with
  --validate FILE      check a scene file, and say what is wrong with it
  --help               show this text

Options:
  --open FILE          a saved scene to edit, play, time, or make a picture of
  --scene NAMES        an example, room or a .json file to look at, or several
                       to measure, separated by commas
  --with TECHNIQUES    what to draw with: a preset such as ultra, or techniques
                       such as high-sky or none+sun.
                       --bench and --long-run measure several, separated by
                       commas. The demo room has bounced light without it,
                       and so has everything in the editor
  --frame-log FILE     write the time of every frame to a CSV file
  --size WIDTHxHEIGHT  of a screenshot, a long run or the window of the demo
                       (default: 1920x1080, the window is at least 1040x560)
  --time SECONDS       the moment of a screenshot, since the scene started
  --path-traced        make the screenshot with path tracing
  --out DIR            where results are saved (default: target/bench or
                       target/long-run)
  --pictures-only      let --bench skip the timing
  --quick              let --bench use short runs and one picture for each scene
  --samples NUMBER     the paths of light for each pixel of a reference or a
                       path-traced screenshot (default: 1024)";

/// How the demo room is drawn, unless `--with` says otherwise: with both ways to find bounced
/// light. Without one, the sky would light the closed room.
const ROOM_SETTINGS: [&str; 2] = ["high+lampshadows+probes", "high+lampshadows+screengi"];

fn seconds(text: &str) -> Result<f32, String> {
    let number = text.parse().ok();
    number
        .filter(|seconds| (0.0..=1.0e6).contains(seconds))
        .ok_or(format!("not a number of seconds: {text:?}"))
}

fn size(text: &str) -> Result<UVec2, String> {
    let sides = text.split_once('x');
    sides
        .and_then(|(x, y)| Some(UVec2::new(x.parse().ok()?, y.parse().ok()?)))
        .filter(|size| size.min_element() > 0 && size.max_element() <= 8192)
        .ok_or(format!("not a size such as 1920x1080: {text:?}"))
}

/// What was asked for on the command line.
struct Arguments {
    command: Option<String>,
    file: Option<String>,
    scenes: Vec<String>,
    settings: Vec<String>,
    out: Option<String>,
    screenshot: Option<PathBuf>,
    length: f32,
    size: UVec2,
    time: f32,
    path_traced: bool,
    frame_log: Option<PathBuf>,
    pictures_only: bool,
    quick: bool,
    samples: u32,
}

impl Arguments {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut parsed = Self {
            command: None,
            file: None,
            scenes: Vec::new(),
            settings: Vec::new(),
            out: None,
            screenshot: None,
            length: 0.0,
            size: UVec2::new(1920, 1080),
            time: 0.0,
            path_traced: false,
            frame_log: None,
            pictures_only: false,
            quick: false,
            samples: 1024,
        };
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or(format!("{arg} needs a value"));
            let list = |text: String| text.split(',').map(String::from).collect();
            match arg.as_str() {
                "--gpu-info" | "--bench" | "--reference" | "--demo" | "--help" => {
                    parsed.command = Some(arg);
                }
                "--validate" => {
                    parsed.file = Some(value()?);
                    parsed.command = Some(arg);
                }
                "--screenshot" => {
                    parsed.screenshot = Some(value()?.into());
                    parsed.command = Some(arg);
                }
                "--long-run" => {
                    parsed.length = seconds(&value()?)?;
                    parsed.command = Some(arg);
                }
                "--size" => parsed.size = size(&value()?)?,
                "--time" => parsed.time = seconds(&value()?)?,
                "--path-traced" => parsed.path_traced = true,
                "--open" => parsed.file = Some(value()?),
                "--scene" => parsed.scenes = list(value()?),
                "--with" => parsed.settings = list(value()?),
                "--frame-log" => parsed.frame_log = Some(value()?.into()),
                "--out" => parsed.out = Some(value()?),
                "--pictures-only" => parsed.pictures_only = true,
                "--quick" => parsed.quick = true,
                "--samples" => {
                    let text = value()?;
                    parsed.samples = text
                        .parse()
                        .ok()
                        .filter(|samples| *samples > 0)
                        .ok_or(format!("not a number of samples: {text:?}"))?;
                }
                _ => return Err(format!("unknown option: {arg}")),
            }
        }
        if let Some(name) = parsed.scenes.iter().find(|name| !scene_file::exists(name)) {
            let known = scenes::SCENES.map(|(name, ..)| name).join(", ");
            return Err(format!(
                "unknown scene: {name:?} (known: {known}, room, and .json files)"
            ));
        }
        Ok(parsed)
    }

    fn settings(&self) -> Result<Settings, String> {
        match self.settings.first() {
            Some(text) => Settings::parse(text),
            None if self.shows_room() => Settings::parse(ROOM_SETTINGS[0]),
            None => Ok(Settings::default()),
        }
    }

    /// True for the commands that show the demo room if no other scene is named.
    fn shows_room(&self) -> bool {
        let command = self.command.as_deref();
        matches!(command, Some("--demo" | "--screenshot" | "--long-run"))
            && self.one_scene() == "room"
    }

    /// The scene file or example that was named, or the demo room.
    fn one_scene(&self) -> &str {
        let named = self.file.as_ref().or(self.scenes.first());
        named.map_or("room", String::as_str)
    }

    /// The scenes that were named, or all test scenes.
    fn scenes(&self) -> Vec<String> {
        if self.scenes.is_empty() {
            scenes::TEST_SCENES.map(String::from).to_vec()
        } else {
            self.scenes.clone()
        }
    }

    fn run(&self) -> Result<(), Box<dyn Error>> {
        match self.command.as_deref() {
            Some("--help") => {
                println!("{USAGE}\n\nScenes:");
                for (name, about, _) in scenes::SCENES {
                    println!("  {name:<8} {about}");
                }
                println!("  room     A closed room with a moving lamp, from scenes/room.json");
                println!(
                    "\nPresets, changed in the Render menu, or with the key P in the full window:"
                );
                for (name, techniques) in settings::PRESETS {
                    println!("  {name:<8} {techniques}");
                }
                println!(
                    "\nTechniques, switched in the settings, and the first nine with 1 to 9 in the full\n\
                     window:"
                );
                for (name, purpose) in settings::TECHNIQUES {
                    println!("  {name:<20} {purpose}");
                }
                println!(
                    "  {:<20} draw at 67% of the final size, or any from 33 to 100",
                    "scale67"
                );
            }
            Some("--gpu-info") => {
                let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
                print!("{}", gpu.report());
            }
            Some("--bench") => bench::run(&bench::Options {
                dir: self.out.as_deref().unwrap_or("target/bench").into(),
                scenes: self.scenes(),
                settings: if self.settings.is_empty() {
                    vec!["default".into()]
                } else {
                    self.settings.clone()
                },
                pictures_only: self.pictures_only,
                quick: self.quick,
            })?,
            Some("--reference") => {
                if let Some(file) = &self.file {
                    return bench::picture_of(file.as_ref(), self.settings()?, self.samples);
                }
                bench::make_references(&self.scenes(), self.settings()?, self.samples)?;
            }
            Some("--validate") => {
                let file = PathBuf::from(self.file.as_deref().unwrap_or_default());
                let report = scene_file::check(&file)?;
                if !report.problems.is_empty() {
                    return Err(report.problems.join("\n").into());
                }
                println!("{} is right: {}", file.display(), report.summary);
            }
            Some("--screenshot") => {
                let shot = long_run::Shot {
                    scene: self.one_scene(),
                    size: self.size,
                    time: self.time,
                    path_traced: self.path_traced.then_some(self.samples),
                };
                let file = self.screenshot.as_deref().ok_or("no file to save")?;
                long_run::screenshot(&shot, self.settings()?, file)?;
            }
            Some("--long-run") => {
                let usual = if self.shows_room() {
                    &ROOM_SETTINGS[..]
                } else {
                    &["default"]
                };
                let usual: Vec<_> = usual.iter().map(|text| String::from(*text)).collect();
                long_run::run(&long_run::Options {
                    scene: self.one_scene(),
                    settings: if self.settings.is_empty() {
                        &usual
                    } else {
                        &self.settings
                    },
                    size: self.size,
                    length: Duration::from_secs_f32(self.length),
                    dir: self.out.as_deref().unwrap_or("target/long-run").into(),
                })?;
            }
            _ => {
                // Without a choice on the command line, it is the one from last time.
                let demo = self.command.is_some();
                let chosen = !self.settings.is_empty() || self.shows_room();
                let settings = chosen.then(|| self.settings()).transpose()?;
                let mut editor = Editor::new(settings, Preferences::file());
                editor.show_start = !demo && self.file.is_none() && self.scenes.is_empty();
                let named = self.scenes.first();
                if let Some(file) = &self.file {
                    editor.commands.push(Command::OpenFile(file.into()));
                } else if named.map_or(demo, |name| name == "room") {
                    let file = scene_file::room_file()?;
                    editor.commands.push(Command::OpenFile(file));
                } else if let Some(name) = named.filter(|name| name.ends_with(".json")) {
                    editor.commands.push(Command::OpenFile(name.into()));
                } else if let Some(name) = named {
                    let mut known = scenes::SCENES.iter().map(|(name, ..)| *name);
                    let name = known.find(|known| known == name).ok_or("unknown scene")?;
                    editor.commands.push(Command::OpenExample(name));
                }
                if demo {
                    editor.commands.push(Command::PlayFullWindow);
                }
                let mut app = App::new(editor, self.frame_log.clone());
                app.size = demo.then_some(self.size);
                event_loop()?.run_app(&mut app)?;
            }
        }
        Ok(())
    }
}

/// Runs Maximus with the options on the command line.
pub fn run() {
    env_logger::init();
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("new") {
        let path = args.next().unwrap_or_default();
        match crate::game::project::create(path.as_ref()) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("error: {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    let arguments = match Arguments::parse(std::env::args().skip(1)) {
        Ok(arguments) => arguments,
        Err(error) => {
            eprintln!("{error}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    if let Err(error) = arguments.run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
