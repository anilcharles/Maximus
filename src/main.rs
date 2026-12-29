//! Maximus: a small 3D game engine.

mod bench;
mod camera;
mod document;
mod editor;
mod editor_ui;
mod gfx;
mod gpu;
mod mesh;
mod picture;
mod profiler;
mod random;
mod reference;
mod renderer;
mod scene;
mod scene_data;
mod scenes;
mod settings;
mod shadows;
mod ui_painter;
mod upscaler;
mod visibility;
mod window_target;

use std::{collections::HashSet, error::Error, sync::Arc, time::Duration, time::Instant};

use glam::{UVec2, Vec3};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{DeviceEvent, DeviceId, ElementState, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Fullscreen, Window, WindowId},
};

use editor::{Command, Editor, Request};
use gpu::Gpu;
use renderer::Frame;
use settings::Settings;
use ui_painter::Picture;
use window_target::WindowTarget;

struct App {
    window: Option<Arc<Window>>,
    target: Option<WindowTarget>,
    /// The interface, and what turns the window's events into input for it.
    interface: egui::Context,
    input: Option<egui_winit::State>,
    editor: Editor,
    /// The keys that are held while walking.
    keys: HashSet<KeyCode>,
    mouse_captured: bool,
    title: String,
    last_frame: Instant,
}

impl App {
    fn new(editor: Editor) -> Self {
        let interface = egui::Context::default();
        editor_ui::apply_style(&interface);
        // A second pass for one frame would do everything twice.
        interface.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
        Self {
            window: None,
            target: None,
            interface,
            input: None,
            editor,
            keys: HashSet::new(),
            mouse_captured: false,
            title: String::new(),
            last_frame: Instant::now(),
        }
    }

    fn set_mouse_captured(&mut self, capture: bool) {
        let Some(window) = &self.window else { return };
        if capture == self.mouse_captured {
            return;
        }
        self.mouse_captured = if capture {
            // Not every platform supports both modes, so fall back to the other.
            window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
                .inspect_err(|e| log::warn!("could not capture the mouse: {e}"))
                .is_ok()
        } else {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
            false
        };
        window.set_cursor_visible(!self.mouse_captured);
    }

    /// Returns 1, 0 or -1 depending on which of two opposing keys is held.
    fn axis(&self, positive: KeyCode, negative: KeyCode) -> f32 {
        f32::from(self.keys.contains(&positive)) - f32::from(self.keys.contains(&negative))
    }

    fn stop_walking(&mut self) {
        self.editor.stop_walking();
        self.keys.clear();
        self.set_mouse_captured(false);
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        // Cap the step so a long pause does not fling the camera away.
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        if self.editor.playing {
            self.editor.time += dt;
        }
        if self.editor.walking {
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
            target.set_scene(scene, self.editor.time);
        }
        let size = self.editor.viewport.rect.size() * picture.pixels_per_point;
        let size = UVec2::new(size.x.round() as u32, size.y.round() as u32);
        let frame = Frame {
            camera: self.editor.camera,
            time: self.editor.time,
            settings: self.editor.settings,
        };
        let shown = target.show(&frame, picture, size, self.editor.path_tracing);
        self.editor.path_samples = target.path_samples();
        if !shown {
            // Nothing was shown (e.g. minimized), so avoid spinning the CPU.
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Lets the editor react to what happened, and returns how it looks.
    fn draw_interface(&mut self, event_loop: &ActiveEventLoop) -> Option<Picture> {
        let (window, input) = (self.window.clone()?, self.input.as_mut()?);
        let can_upscale = self.target.as_ref()?.renderer.can_upscale();
        let can_path_trace = self.target.as_ref()?.can_path_trace();
        let editor = &mut self.editor;
        editor.can_path_trace = can_path_trace;
        let context = self.interface.clone();
        let mut request = None;
        let output = context.run_ui(input.take_egui_input(&window), |ui| {
            let typing = ui.ctx().egui_wants_keyboard_input();
            if editor.transform.is_some() {
                ui.input(|input| editor.update_transform(input));
            } else if !typing && !editor.is_asking() && !editor.walking {
                ui.input(|input| editor.shortcuts(input));
            }
            request = editor.show(ui, can_upscale);
        });
        input.handle_platform_output(&window, output.platform_output);
        let busy =
            context.input(|input| input.pointer.any_down()) || context.egui_wants_keyboard_input();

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
        let walking = editor.walking;
        self.set_mouse_captured(walking);
        let pixels_per_point = output.pixels_per_point;
        Some(Picture {
            primitives: context.tessellate(output.shapes, pixels_per_point),
            textures: output.textures_delta,
            pixels_per_point,
        })
    }

    /// A key while walking. All other keys belong to the editor.
    fn walking_key(&mut self, key: KeyCode, pressed: bool) {
        let settings = &mut self.editor.settings;
        if !pressed {
            self.keys.remove(&key);
        } else if key == KeyCode::Escape {
            self.stop_walking();
        } else if key == KeyCode::KeyP {
            settings.next_preset();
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
            .with_min_inner_size(LogicalSize::new(720, 480));
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("could not open a window"),
        );
        let scene = self.editor.scene();
        self.editor.triangles = scene.triangles();
        let target = pollster::block_on(WindowTarget::new(window.clone(), scene));
        self.input = Some(egui_winit::State::new(
            self.interface.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(target.largest_texture() as usize),
        ));
        self.target = Some(target);
        self.window = Some(window);
        self.last_frame = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let always = matches!(
            event,
            WindowEvent::ModifiersChanged(_) | WindowEvent::Focused(_)
        );
        if let (Some(input), Some(window)) = (&mut self.input, &self.window)
            && (always || !self.editor.walking)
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
            // Key releases are not delivered while unfocused.
            WindowEvent::Focused(false) => self.stop_walking(),
            WindowEvent::KeyboardInput { event, .. } if self.editor.walking => {
                if let PhysicalKey::Code(key) = event.physical_key
                    && !event.repeat
                {
                    self.walking_key(key, event.state == ElementState::Pressed);
                }
            }
            WindowEvent::RedrawRequested => self.frame(event_loop),
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (x, y) } = event
            && self.mouse_captured
        {
            self.editor.camera.look(x as f32, y as f32);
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
  (none)               open the editor
  --gpu-info           describe the graphics card and what it supports
  --bench              measure speed, and compare with the reference pictures
  --reference          make the reference pictures, in target/reference
  --help               show this text

Options:
  --open FILE          a saved scene to edit
  --scene NAMES        an example to look at, or scenes to measure, separated by
                       commas
  --with TECHNIQUES    what to draw with: a preset such as ultra, or techniques
                       such as high-sky or none+sun.
                       --bench measures several, separated by commas
  --out DIR            where --bench saves its results (default: target/bench)
  --pictures-only      let --bench skip the timing
  --quick              let --bench use short runs and one picture for each scene
  --samples NUMBER     the paths of light for each pixel of a reference
                       (default: 1024)";

/// What was asked for on the command line.
struct Arguments {
    command: Option<String>,
    file: Option<String>,
    scenes: Vec<String>,
    settings: Vec<String>,
    out: String,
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
            out: "target/bench".into(),
            pictures_only: false,
            quick: false,
            samples: 1024,
        };
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or(format!("{arg} needs a value"));
            let list = |text: String| text.split(',').map(String::from).collect();
            match arg.as_str() {
                "--gpu-info" | "--bench" | "--reference" | "--help" => parsed.command = Some(arg),
                "--open" => parsed.file = Some(value()?),
                "--scene" => parsed.scenes = list(value()?),
                "--with" => parsed.settings = list(value()?),
                "--out" => parsed.out = value()?,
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
        if let Some(name) = parsed.scenes.iter().find(|name| !scenes::exists(name)) {
            let known = scenes::SCENES.map(|(name, ..)| name).join(", ");
            return Err(format!("unknown scene: {name:?} (known: {known})"));
        }
        Ok(parsed)
    }

    fn settings(&self) -> Result<Settings, String> {
        self.settings
            .first()
            .map_or(Ok(Settings::default()), |text| Settings::parse(text))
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
                println!("\nPresets, changed in the Render menu, or with the key P while walking:");
                for (name, techniques) in settings::PRESETS {
                    println!("  {name:<8} {techniques}");
                }
                println!(
                    "\nTechniques, switched in the Render menu, or with 1 to 9 while walking:"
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
                dir: self.out.clone().into(),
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
                bench::make_references(&self.scenes(), self.settings()?, self.samples)?;
            }
            _ => {
                let mut editor = Editor::new(self.settings()?);
                if let Some(file) = &self.file {
                    editor.commands.push(Command::OpenFile(file.into()));
                } else if let Some(name) = self.scenes.first() {
                    let mut known = scenes::SCENES.iter().map(|(name, ..)| *name);
                    let name = known.find(|known| known == name).ok_or("unknown scene")?;
                    editor.commands.push(Command::OpenExample(name));
                }
                event_loop()?.run_app(&mut App::new(editor))?;
            }
        }
        Ok(())
    }
}

fn main() {
    env_logger::init();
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
