//! Maximus: a small 3D game engine.

mod bench;
mod camera;
mod gpu;
mod mesh;
mod renderer;
mod window_target;

use std::{collections::HashSet, sync::Arc, time::Duration, time::Instant};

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
use window_target::WindowTarget;

struct App {
    window: Option<Arc<Window>>,
    target: Option<WindowTarget>,
    camera: Camera,
    keys: HashSet<KeyCode>,
    mouse_captured: bool,
    started: Instant,
    last_frame: Instant,
}

impl App {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            window: None,
            target: None,
            camera: Camera::new(Vec3::new(3.0, 2.2, 5.0), Vec3::new(0.0, 1.0, 0.0)),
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

        let time = (now - self.started).as_secs_f32();
        let frame = Frame::demo(self.camera, time);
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
        self.target = Some(pollster::block_on(WindowTarget::new(window.clone())));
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

const USAGE: &str = "\
Usage: maximus [OPTION]

  (no option)      open the window
  --gpu-info       describe the graphics card and what it supports
  --bench [DIR]    measure rendering, and save the results in DIR
                   (default: target/bench)
  --help           show this text";

fn main() {
    env_logger::init();
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None => open_window(),
        Some("--gpu-info") => {
            print!(
                "{}",
                pollster::block_on(Gpu::new(Gpu::instance(), None)).report()
            );
        }
        Some("--bench") => {
            let dir = args.next().unwrap_or_else(|| "target/bench".into());
            if let Err(error) = bench::run(dir.as_ref()) {
                eprintln!("the benchmark failed: {error}");
                std::process::exit(1);
            }
        }
        Some("--help") => println!("{USAGE}"),
        Some(other) => {
            eprintln!("unknown option: {other}\n\n{USAGE}");
            std::process::exit(2);
        }
    }
}

fn open_window() {
    let event_loop = EventLoop::new().expect("could not start the event loop");
    event_loop
        .run_app(&mut App::new())
        .expect("the event loop failed");
}
