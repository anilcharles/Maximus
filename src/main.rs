//! Maximus: a small 3D game engine.

mod bench;
mod camera;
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
mod upscaler;
mod visibility;
mod window_target;

use std::{collections::HashSet, error::Error, sync::Arc, time::Duration, time::Instant};

use glam::Vec3;
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window, WindowId},
};

use camera::Camera;
use gpu::Gpu;
use renderer::Frame;
use scene::Scene;
use settings::Settings;
use window_target::WindowTarget;

struct App {
    window: Option<Arc<Window>>,
    target: Option<WindowTarget>,
    /// What the window will show once it opens.
    scene: Option<Scene>,
    settings: Settings,
    camera: Camera,
    keys: HashSet<KeyCode>,
    mouse_captured: bool,
    started: Instant,
    last_frame: Instant,
}

impl App {
    fn new(scene: Scene, settings: Settings) -> Self {
        let now = Instant::now();
        Self {
            window: None,
            target: None,
            camera: (scene.path)(0.9),
            scene: Some(scene),
            settings,
            keys: HashSet::new(),
            mouse_captured: false,
            started: now,
            last_frame: now,
        }
    }

    fn set_mouse_captured(&mut self, capture: bool) {
        let Some(window) = &self.window else { return };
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

    fn frame(&mut self) {
        let now = Instant::now();
        // Cap the step so a long pause does not fling the camera away.
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;

        let input = Vec3::new(
            self.axis(KeyCode::KeyD, KeyCode::KeyA),
            self.axis(KeyCode::Space, KeyCode::ShiftLeft),
            self.axis(KeyCode::KeyW, KeyCode::KeyS),
        );
        let fast = self.keys.contains(&KeyCode::KeyE);
        self.camera.fly(input, fast, dt);

        let frame = Frame {
            camera: self.camera,
            time: (now - self.started).as_secs_f32(),
            settings: self.settings,
        };
        if let Some(target) = &mut self.target
            && !target.show(&frame)
        {
            // Nothing was shown (e.g. minimized), so avoid spinning the CPU.
            std::thread::sleep(Duration::from_millis(10));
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
            .with_inner_size(LogicalSize::new(1280, 720));
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("could not open a window"),
        );
        let scene = self.scene.take().expect("the window opens only once");
        self.target = Some(pollster::block_on(WindowTarget::new(window.clone(), scene)));
        self.window = Some(window);
        self.last_frame = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(target) = &mut self.target {
                    target.resize(size);
                }
            }
            WindowEvent::Focused(false) => {
                // Key releases are not delivered while unfocused.
                self.keys.clear();
                self.set_mouse_captured(false);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.set_mouse_captured(true),
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(key) = event.physical_key else {
                    return;
                };
                if event.state == ElementState::Released {
                    self.keys.remove(&key);
                } else if key == KeyCode::Escape {
                    self.set_mouse_captured(false);
                } else if key == KeyCode::KeyP {
                    if !event.repeat {
                        println!("preset: {}", self.settings.next_preset());
                    }
                } else if let Some(index) = technique_key(key) {
                    if !event.repeat
                        && let Some((name, on)) = self.settings.toggle(index)
                    {
                        println!("{name}: {}", if on { "on" } else { "off" });
                    }
                } else {
                    self.keys.insert(key);
                }
            }
            WindowEvent::RedrawRequested => self.frame(),
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (x, y) } = event
            && self.mouse_captured
        {
            self.camera.look(x as f32, y as f32);
        }
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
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
  (none)               open the window
  --gpu-info           describe the graphics card and what it supports
  --bench              measure speed, and compare with the reference pictures
  --reference          make the reference pictures, in target/reference
  --help               show this text

Options:
  --scene NAMES        the scene, or scenes to measure, separated by commas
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
            let known = scenes::SCENES.map(|(name, _)| name).join(", ");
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
                for (name, _) in scenes::SCENES {
                    println!("  {name}");
                }
                println!("\nPresets, changed with the key P in the window:");
                for (name, techniques) in settings::PRESETS {
                    println!("  {name:<8} {techniques}");
                }
                println!("\nTechniques, switched with the keys 1 to 9 in the window:");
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
                let name = self.scenes.first().map_or("demo", String::as_str);
                let scene = scenes::by_name(name).ok_or("unknown scene")?;
                let event_loop = EventLoop::new()?;
                event_loop.run_app(&mut App::new(scene, self.settings()?))?;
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
