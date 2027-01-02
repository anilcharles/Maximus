//! Maximus: a small 3D game engine.

// Otherwise a black window opens with it. While working on the engine, that one is useful.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agents;
mod agents_ui;
mod air;
mod animation;
mod apart;
mod app_icon;
mod attached;
mod bench;
mod bus;
mod camera;
mod camera_ui;
mod cameras;
mod character_tools;
mod character_ui;
mod characters;
mod cloth;
mod code_editor;
mod code_ui;
mod controllers;
mod crowds;
mod cue_editor;
mod cue_graph;
mod cue_player;
mod cue_ui;
mod cues;
mod daylight;
mod decals;
mod demo_ui;
mod demos;
mod denoiser;
mod displacement;
mod dlss;
mod document;
mod editor;
mod editor_ui;
mod editor_windows;
mod environment;
mod export;
mod export_ui;
mod exposure;
mod faces;
mod feature_test;
mod figures;
mod file_assets;
mod file_ui;
mod file_window;
mod film;
mod find_ui;
mod fluids;
mod folder_ui;
mod folders;
mod foliage;
mod game;
mod gfx;
mod glass;
mod gpu;
mod graph_canvas;
mod graph_layout;
mod graph_ui;
mod hearing;
mod heights;
mod icons;
mod idle;
mod impostors;
mod install;
mod instancing;
mod lamp_shadows;
mod last_light;
mod lens;
mod limbs;
mod look_tools;
mod made;
mod made_tools;
mod many_lights;
mod material_editor;
mod material_functions;
mod material_graph;
mod material_preview;
mod material_tools;
mod material_ui;
mod material_values;
mod materials;
mod mcp;
mod measure;
mod memory;
mod mesh;
mod mesh_edit;
mod mesh_tools;
mod mesh_ui;
mod mixer;
mod mixer_tools;
mod mixer_ui;
mod model;
mod model_picture;
mod moments;
mod music;
mod music_player;
mod music_ui;
mod new_project;
mod occlusion;
mod packed;
mod particle_settings;
mod particle_tools;
mod particle_ui;
mod particles;
mod path_methods;
mod path_settings;
mod physics;
mod picture;
mod picture_ui;
mod pictures;
mod player;
mod preferences;
mod probes;
mod procedural;
mod procedural_tools;
mod procedural_ui;
mod processor;
mod processor_time;
mod processor_tracer;
mod profiler;
mod project_file;
mod ragdoll;
mod random;
mod rays;
mod read_files;
mod recovery;
mod reference;
mod reflections;
mod renderer;
mod reusable;
mod reusable_tools;
mod reusable_ui;
mod routes;
mod saves;
mod scene;
mod scene_data;
mod scene_tabs;
mod scenery_tools;
mod scenery_ui;
mod scenes;
mod screen_canvas;
mod screen_play;
mod screen_tools;

mod screen_ui;
mod screens;
mod script_tools;
mod scripts;
mod sculpt;
mod sculpt_ui;
mod setting_costs;
mod settings;
mod shadows;
mod shared;
mod skeleton;
mod skinning;
mod sky;
mod sky_ui;
mod solid;
mod sound_editor;
mod sound_files;
mod sound_tools;
mod sound_ui;
mod sound_walls;
mod sounds;
mod space;
mod speakers;
mod steam_audio;
mod still_denoiser;
mod streaming;
mod subsurface;
mod surfaces;
mod synth;
mod synth_player;
mod synth_ui;
mod technique_ui;
mod templates;
mod terminal;
mod terminal_ui;
mod terrain;
mod texture_cache;
mod timeline;
mod tools;
mod tracks;
mod ui_painter;
mod update;
mod update_ui;
mod upscaler;
mod virtual_shadows;
mod virtual_textures;
mod virtualized_geometry;
mod visibility;
mod volumes;
mod voxels;
mod walk;
mod water;
mod weather;
mod widgets;
mod window_target;
#[cfg(windows)]
mod windows_start;

use std::{collections::HashSet, error::Error, sync::Arc, time::Duration, time::Instant};

use glam::{UVec2, Vec3};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition},
    event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Fullscreen, Window, WindowId},
};

use code_editor::CodeAct;
use controllers::{Controllers, Pad, Way};
use editor::{Command, Editor, FrameRate, Level, Mode, Play, Request};
use game::Button;
use gpu::Gpu;
use material_editor::{Act, is_image};
use path_settings::{Device, NEEDED, PathSettings};
use player::Player;
use preferences::Preferences;
use renderer::Frame;
use settings::Settings;
use sound_editor::SoundAct;
use sounds::is_sound;
use ui_painter::Picture;
use window_target::WindowTarget;

/// How long the window stays as it is while nothing happens in a static picture, so about one frame
/// per second is left. What goes on in the background, such as a download, is noticed after this.
const LONGEST_SLEEP: Duration = Duration::from_secs(1);
/// The same for a window that isn't drawn.
const LONGEST_WAIT: Duration = Duration::from_secs(10);
/// How long a static picture waits at least before the interface looks at where the mouse is.
const FOLLOWS_MOUSE: Duration = Duration::from_millis(16);

/// How long the graphics card has to work before it is worth starting again.
const SETTLES: Duration = Duration::from_secs(20);
/// The same as `walk::KEYS`.
const WALK_KEYS: [KeyCode; 4] = [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD];

struct App {
    window: Option<Arc<Window>>,
    target: Option<WindowTarget>,
    /// The interface, and what turns the window's events into input for it.
    interface: egui::Context,
    input: Option<egui_winit::State>,
    editor: Editor,
    /// The keys that are held while flying.
    keys: HashSet<KeyCode>,
    controllers: Controllers,
    mouse_captured: bool,
    /// Where the hidden mouse pointer goes back to, on systems that can't hold it in place.
    pointer_home: Option<PhysicalPosition<f32>>,
    title: String,
    last_frame: Instant,
    /// When the graphics card got everything.
    started: Instant,
    /// How long the processor had worked when the last frame started.
    worked: Duration,
    /// Until when nothing has to be drawn, unless something happens.
    sleeps_until: Option<Instant>,
    /// Takes the calls of AI tools outside of the editor, while they may connect.
    server: Option<mcp::Server>,
    /// What the last server was started for, whether that worked or not.
    server_for: Option<(u16, u32)>,
    waker: EventLoopProxy<()>,
}

impl App {
    fn new(mut editor: Editor, waker: EventLoopProxy<()>) -> Self {
        let wakes = waker.clone();
        editor.agents.wake_with(move || {
            let _ = wakes.send_event(());
        });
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
            keys: HashSet::new(),
            controllers: Controllers::open(),
            mouse_captured: false,
            pointer_home: None,
            title: String::new(),
            last_frame: Instant::now(),
            started: Instant::now(),
            worked: Duration::ZERO,
            sleeps_until: None,
            server: None,
            server_for: None,
            waker,
        }
    }

    /// A Mac tells the Maximus that runs already, which may be behind other windows.
    #[cfg(target_os = "macos")]
    fn open_double_clicked(&mut self) {
        // It would be lost while the editor waits for an answer, and it would stop the Render Queue.
        let editor = &self.editor;
        if editor.file_window.is_some() || editor.waiting.is_some() || editor.pictures.is_drawing()
        {
            return;
        }
        let Some(window) = &self.window else {
            return;
        };
        if let Some(path) = project_file::take_opened() {
            window.set_minimized(false);
            window.focus_window();
            self.editor.commands.push(Command::OpenFile(path));
            self.sleeps_until = None;
        }
    }

    /// Starts or stops the server for AI tools when the settings say so, and answers their calls.
    fn serve_ai_tools(&mut self) {
        let settings = &mut self.editor.ai_tools;
        let wanted = settings.wanted();
        if wanted != self.server_for {
            self.server_for = wanted;
            // The port has to be free before it is used again.
            self.server = None;
            settings.state = mcp::State::Off;
            if let Some((port, _)) = wanted {
                let new = std::mem::take(&mut settings.new_key);
                let waker = self.waker.clone();
                let wake = move || {
                    let _ = waker.send_event(());
                };
                let file = Preferences::file().map(|file| file.with_file_name("ai-tools-key"));
                let server = mcp::key(file.as_deref(), new)
                    .and_then(|key| mcp::Server::start(port, key, wake));
                settings.state = match server {
                    Ok(server) => {
                        let (address, key) = (server.address.clone(), server.key.clone());
                        self.server = Some(server);
                        mcp::State::On { address, key }
                    }
                    Err(error) => mcp::State::Failed(error),
                };
            }
        }
        let Some(target) = &self.target else {
            return;
        };
        // Nobody else changes what the person holds or types in. Only the front window has a text
        // field that is being typed in: see `Focused` below.
        let context = &self.interface;
        if self.editor.drag.is_some()
            || self.editor.timeline.is_dragging()
            || self.editor.is_following()
            || context.input(|input| input.pointer.any_down())
            || context.text_edit_focused()
        {
            return;
        }
        // One event can stand for several calls, so none may be left without a new one.
        let start = Instant::now();
        loop {
            let outside = self.server.as_ref().and_then(mcp::Server::next_call);
            let Some(call) = outside.or_else(|| self.editor.agents.next_call()) else {
                break;
            };
            self.sleeps_until = None;
            let editor = &mut self.editor;
            call.run(|tool, given| {
                tools::run(editor, tool, given, |order| {
                    let picture =
                        target.picture(order.scene, &order.frame, order.size, order.paths);
                    let mut file = Vec::new();
                    let written = picture.and_then(|picture| picture.write(&mut file));
                    written
                        .map(|()| file)
                        .map_err(|error| format!("Could not draw the picture: {error}"))
                })
            });
            // The window has to go on too.
            if start.elapsed() > Duration::from_millis(30) {
                let _ = self.waker.send_event(());
                break;
            }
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
        // Keys that are still held go on without the mouse.
        if self.editor.flying && !self.editor.full_window {
            self.editor.walk.held = WALK_KEYS.map(|key| self.keys.contains(&key));
        }
        if self.editor.player.is_some() {
            self.editor.open_player_menu();
        } else {
            self.editor.stop_flying();
        }
        self.keys.clear();
        self.set_mouse_captured(false);
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        // Cap the step so a long pause does not fling the camera away.
        let passed = (now - self.last_frame).as_secs_f32();
        let dt = passed.min(0.1);
        self.last_frame = now;
        let worked = processor_time::of_this_thread();
        let computed = worked.map(|worked| worked.saturating_sub(self.worked).as_secs_f32());
        self.worked = worked.unwrap_or_default();
        self.sleeps_until = None;
        self.use_controllers(dt);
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
            let [x, ahead] = self.flying_stick();
            let input = input + Vec3::new(x, 0.0, ahead);
            (self.editor.walk.way, self.editor.walk.fast) = (input, fast);
            self.editor.flew |= input != Vec3::ZERO;
        }
        self.editor.move_view(dt);

        let Some((picture, repaints_in)) = self.draw_interface(event_loop) else {
            return;
        };
        let title = self.editor.title();
        if let Some(window) = &self.window
            && title != self.title
        {
            window.set_title(&title);
            self.title = title;
        }
        self.start_again_if_needed();
        let Some(target) = &mut self.target else {
            return;
        };
        if target.is_making_still() && self.editor.pictures.current().is_none() {
            target.stop_still();
        }
        // Scripts can change what is there.
        self.editor.go_on_playing();
        self.editor.hear();
        if !target.is_tracing_still()
            && let Some(scene) = self.editor.take_changed_scene()
        {
            self.editor.triangles = scene.triangles();
            target.set_scene(scene, self.editor.shown_time());
        }
        target.draw_material_previews(self.editor.take_previews());
        if let Some(physics) = &self.editor.physics {
            // Nothing may move in a picture while it gets clearer.
            if !target.is_tracing_still() {
                physics.place(&mut target.renderer.scene, self.editor.time);
            }
        }
        if let Some(result) = target.continue_still() {
            self.editor.finish_still(result);
        }
        if let Some(still) = self.editor.pictures.next()
            && let Err(error) = target.start_still(still)
        {
            self.editor.finish_still(Err(error));
        }
        self.editor.pictures.progress = target.still_samples();
        if !target.is_tracing_still() {
            target.show_previews(&self.editor.preview_frames(picture.pixels_per_point));
        }
        let size = self.editor.viewport.rect.size() * picture.pixels_per_point;
        let size = UVec2::new(size.x.round() as u32, size.y.round() as u32);
        // The nodes of a material or code can be in the viewport's place.
        let size = (!self.editor.is_tab_open()).then_some(size);
        let mut settings = self.editor.settings;
        settings.frames = self.editor.shown_frames();
        if let Some(switched) = self.editor.measured_settings(Instant::now()) {
            settings = switched;
            // Made-up pictures would take time of the graphics card too.
            settings.frames = 1;
        }
        target.renderer.is_trying = self.editor.measuring.is_some();
        let frame = Frame {
            camera: self.editor.camera,
            time: self.editor.shown_time(),
            settings,
            grid: self.editor.show_grid && self.editor.play == Play::Stopped,
        };
        let path_trace = self.editor.is_path_tracing() && self.editor.is_scene_seen();
        // This denoiser takes too long to use while the scene plays.
        let is_playing = self.editor.play == Play::Playing;
        let path_trace = path_trace.then_some(PathSettings {
            denoise_static: self.editor.path_settings.denoise_static && !is_playing,
            ..self.editor.path_settings
        });
        let is_static = self.editor.mode() == Mode::Static;
        target.wait_for_screen(self.editor.vsync);
        self.editor.leave_tracks();
        target.renderer.marks.follow(&self.editor.marks);
        self.editor.can_hdr = target.show_brighter(self.editor.hdr, self.editor.hdr_limit);
        let is_measured = self.editor.measured_since.is_some();
        let times = self.editor.show_frame_rate || self.editor.shows_costs() || is_measured;
        if !target.time_frames(times) && self.editor.measuring.take().is_some() {
            let text = "This graphics card can't tell how long it works.";
            self.editor.say(Level::Warning, text);
        }
        let shown = target.show(&frame, picture, size, path_trace, is_static);
        // Nothing has to be shown again until the person or an AI tool does something.
        let is_busy = target.is_making_still()
            || target.is_catching_up()
            || self.editor.pictures.is_drawing()
            || self.editor.walk.is_moving()
            || self.editor.measuring.is_some()
            || self.editor.hearing.is_previewing()
            || self.editor.hearing.rings()
            || self.editor.flying && !self.keys.is_empty()
            // They wake nobody up.
            || (self.editor.player.is_some() || is_playing) && self.controllers.is_connected();
        if target.is_resting && shown && !is_busy {
            self.sleeps_until = Some(now + repaints_in.min(LONGEST_SLEEP));
        }
        if target.was_skipped {
            // The screen didn't slow it down, so it would go around as fast as it can.
            let soon = now + FOLLOWS_MOUSE;
            self.sleeps_until = Some(self.sleeps_until.map_or(soon, |until| until.max(soon)));
        }
        self.editor.path_samples = target.path_samples();
        if self.editor.measuring.is_none() {
            self.editor.idle.clone_from(&target.renderer.idle);
        }
        // It is gone after it failed.
        self.editor.can_dlss = target.renderer.has_dlss();
        let most_frames = target.renderer.most_frames();
        if most_frames < self.editor.most_frames {
            let text = match self.editor.can_dlss {
                true => "Frame Generation stopped working.",
                false => "DLSS stopped working. Maximus does the upscaling now.",
            };
            self.editor.say(Level::Warning, text);
        }
        self.editor.most_frames = most_frames;
        // It takes a while to ask.
        if most_frames > 1 && self.editor.settings.frames > 1 {
            self.editor.refresh_rate = target.refresh_rate();
        }
        self.editor.automatic_dlss = dlss::automatic(target.renderer.output_size());
        // A window that can't be seen draws nothing, and nothing is wrong with that.
        let works = shown || target.is_hidden;
        if let Some(text) = self.editor.updates.go_on(works) {
            self.editor.say(Level::Info, text);
        }
        self.editor.demo_goes_on();
        self.editor.is_cleaning = target.is_cleaning();
        if let Some(problem) = target.take_problem() {
            self.editor.say(Level::Warning, problem);
        }
        if self.editor.show_frame_rate || is_measured {
            target.follow_memory(&mut self.editor.memory);
        }
        if shown && target.is_resting {
            self.editor.frame_rate.rest(passed);
        } else if shown {
            self.editor
                .frame_rate
                .count(passed, computed, target.shown_frames);
            if path_trace.is_some() {
                self.editor.frame_rate.forget_work();
            } else if let Some(work) = target.work_time() {
                if self.editor.measuring.is_none() {
                    self.editor.frame_rate.worked(work.whole);
                }
                let is_ready = target.renderer.is_ready();
                self.editor.timed(&work, is_ready, Instant::now());
            }
        } else {
            self.editor.frame_rate = FrameRate::default();
            // Nothing was shown (e.g. minimized), so avoid spinning the CPU.
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Connects to the graphics card again after it gave up on a frame. Until then, the window would
    /// stay as it is.
    fn start_again_if_needed(&mut self) {
        let Some(target) = self.target.take_if(|target| {
            // If it gives up at once, it would only do the same again and again.
            target.gave_up() && self.started.elapsed() > SETTLES
        }) else {
            return;
        };
        log::error!("the graphics card gave up on a frame, so everything is loaded again");
        if self.editor.pictures.current().is_some() {
            self.editor
                .finish_still(Err("the graphics card gave up".into()));
        }
        let scene = self.editor.scene();
        self.target = Some(pollster::block_on(target.again(scene)));
        self.editor.materials.previews.forget();
        self.editor.say(
            Level::Warning,
            "The graphics card took too long for a frame and gave up. Everything was loaded \
             again. Lower quality or a smaller \"Drawn at\" helps.",
        );
        self.started = Instant::now();
    }

    /// Lets the editor react to what happened, and returns how it looks, and when it will look
    /// different by itself.
    fn draw_interface(&mut self, event_loop: &ActiveEventLoop) -> Option<(Picture, Duration)> {
        let (window, input) = (self.window.clone()?, self.input.as_mut()?);
        if let Some(target) = &self.target {
            // It can change while a scene is open.
            self.editor.clusters_fit = target.renderer.clusters_fit();
        }
        let editor = &mut self.editor;
        let context = self.interface.clone();
        let mut request = None;
        let mut events = input.take_egui_input(&window);
        editor.take_tab(&context, &mut events);
        if editor.is_in_terminal(&context) {
            terminal_ui::use_shift_keys(&mut events.events, || input.clipboard_text());
        }
        if editor.gives_keys_to_game() && !editor.is_typing(&context) {
            events.events.retain(is_for_editor);
        }
        // Esc ends typing before the frame starts, and should do nothing else then.
        let was_typing = editor.is_typing(&context);
        let was_flying = editor.flying;
        let output = context.run_ui(events, |ui| {
            let leaves = was_typing && ui.input(|input| input.key_pressed(egui::Key::Escape));
            let busy = leaves
                || editor.is_typing(ui.ctx())
                || editor.shown_graph().is_some() && editor.materials.menu.is_some();
            // While the camera's speeds are open, they can be tried.
            let can_walk = !busy && (editor.shows_speeds || !egui::Popup::is_any_open(ui.ctx()));
            // Esc closes a menu, and does nothing else then either.
            let busy = busy || egui::Popup::is_any_open(ui.ctx());
            let is_editor = editor.player.is_none();
            if is_editor && !busy && !editor.is_asking() && !editor.flying {
                ui.input(|input| editor.shortcuts(input));
            }
            if is_editor && !editor.flying {
                ui.input(|input| editor.walk_keys(can_walk.then_some(input)));
            }
            request = editor.show(ui);
        });
        input.handle_platform_output(&window, output.platform_output);
        if editor.flying && !was_flying {
            // These were pressed before the mouse button, and are still held.
            let held = WALK_KEYS.into_iter().zip(editor.walk.held);
            self.keys
                .extend(held.filter(|(_, held)| *held).map(|(key, _)| key));
        }
        let busy = context.input(|input| input.pointer.any_down()) || context.text_edit_focused();

        for request in editor.run_commands().into_iter().chain(request) {
            match request {
                Request::Quit => event_loop.exit(),
                Request::Copy(text) => context.copy_text(text),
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
        let captured = editor.flying || editor.grabbed;
        self.set_mouse_captured(captured);
        let pixels_per_point = output.pixels_per_point;
        let root = output.viewport_output.get(&egui::ViewportId::ROOT);
        let repaints_in = root.map_or(Duration::ZERO, |root| root.repaint_delay);
        let picture = Picture {
            primitives: context.tessellate(output.shapes, pixels_per_point),
            textures: output.textures_delta,
            pixels_per_point,
        };
        Some((picture, repaints_in))
    }

    /// A key or a button of the mouse for the scripts of the game. Letting go always counts, or it
    /// would be held forever.
    fn game_button(&mut self, button: Button, pressed: bool) {
        let is_free = self.editor.gives_keys_to_game() && !self.editor.is_typing(&self.interface);
        if pressed && !self.editor.is_typing(&self.interface) && self.editor.screen_by_key(button) {
            self.editor
                .uses_controller(matches!(button, Button::Pad(_)));
            return;
        }
        if pressed && is_free && self.editor.is_screen_asking() {
            self.editor
                .uses_controller(matches!(button, Button::Pad(_)));
            self.editor.screen_key(button);
            return;
        }
        if let Some(game) = &mut self.editor.game
            && (is_free || !pressed)
        {
            game.input.set(button, pressed);
            let by_controller = game.input.by_controller;
            self.editor.uses_controller(by_controller);
        }
    }

    /// The left stick, where there is only a place to walk through.
    fn flying_stick(&self) -> [f32; 2] {
        let is_free = self.editor.full_window && self.editor.game.is_none();
        let stick = self.controllers.state.sticks[0];
        if is_free { stick } else { [0.0; 2] }
    }

    /// Hands on what the controllers do: to the game, or to the menu of an exported one.
    fn use_controllers(&mut self, dt: f32) {
        let news = self.controllers.read();
        let has_focus = (self.window.as_ref()).is_some_and(|window| window.has_focus());
        if !has_focus {
            // Another program may be using them.
            self.controllers.state = controllers::State::default();
        }
        if news.is_gone && self.editor.by_controller && self.editor.is_player_busy() {
            // Nobody can go on playing until there is another one.
            self.stop_flying();
        }
        for (pad, pressed) in news.buttons {
            let counts = pressed && has_focus;
            if self.editor.is_player_menu_open() {
                match pad {
                    Pad::A if counts => self.press_menu_key(egui::Key::Enter),
                    Pad::B | Pad::Start if counts => self.editor.player_esc(),
                    _ => {}
                }
                if counts {
                    // The game that goes on with it must not get it too.
                    continue;
                }
            } else if pad == Pad::Start && counts && self.editor.open_pause_screen() {
                continue;
            } else if pad == Pad::Start
                && self.editor.player.is_some()
                && !self.editor.is_screen_asking()
            {
                if counts {
                    self.stop_flying();
                }
                continue;
            }
            if counts || !pressed {
                self.game_button(Button::Pad(pad), pressed);
            }
        }
        if self.editor.is_player_menu_open() {
            if let Some(way) = self.controllers.lead(dt) {
                self.press_menu_key(match way {
                    Way::Up => egui::Key::ArrowUp,
                    Way::Down => egui::Key::ArrowDown,
                    Way::Left => egui::Key::ArrowLeft,
                    Way::Right => egui::Key::ArrowRight,
                });
            }
            return;
        }
        if self.editor.is_screen_asking() {
            if let Some(way) = self.controllers.lead(dt) {
                self.editor.uses_controller(true);
                self.editor.move_in_screen(match way {
                    Way::Up => egui::vec2(0.0, -1.0),
                    Way::Down => egui::vec2(0.0, 1.0),
                    Way::Left => egui::vec2(-1.0, 0.0),
                    Way::Right => egui::vec2(1.0, 0.0),
                });
            }
            return;
        }
        self.controllers.lead_nowhere();
        let maker = self.controllers.maker;
        let state = &self.controllers.state;
        let plays = self.editor.gives_keys_to_game();
        let look = self.editor.chosen_look(state.sticks[1]);
        if plays && state.is_used() {
            self.editor.uses_controller(true);
        }
        if let Some(game) = &mut self.editor.game {
            let input = &mut game.input;
            if plays {
                (input.sticks, input.triggers, input.look) = (state.sticks, state.triggers, look);
                input.maker = maker;
            } else {
                input.let_go_of_sticks();
            }
        }
        if plays || self.editor.flying && self.editor.full_window {
            self.editor.turn_by_stick(look, dt);
        }
    }

    /// The menu of an exported game knows keys.
    fn press_menu_key(&mut self, key: egui::Key) {
        let Some(input) = &mut self.input else { return };
        for pressed in [true, false] {
            input.egui_input_mut().events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
        }
    }

    /// A key that means the same in every exported game. Returns if it was one.
    fn player_key(&mut self, key: KeyCode) -> bool {
        let (alt, command) = self
            .interface
            .input(|input| (input.modifiers.alt, input.modifiers.command));
        let is_taken = self.editor.flying || self.editor.grabbed;
        match key {
            KeyCode::F11 => self.editor.toggle_player_screen(),
            KeyCode::Enter if alt => self.editor.toggle_player_screen(),
            KeyCode::KeyQ if command && cfg!(target_os = "macos") => {
                self.editor.commands.push(Command::Quit);
            }
            KeyCode::Escape if is_taken => self.stop_flying(),
            KeyCode::Escape => self.editor.player_esc(),
            _ => return false,
        }
        true
    }

    /// A key while flying. All other keys belong to the editor.
    fn flying_key(&mut self, key: KeyCode, pressed: bool) {
        let settings = &mut self.editor.settings;
        if !pressed {
            self.keys.remove(&key);
        } else if key == KeyCode::Escape {
            self.stop_flying();
        } else if self.editor.player.is_some() {
            self.keys.insert(key);
        } else if key == KeyCode::F9 {
            self.editor.commands.push(Command::Screenshot(1));
        } else if !self.editor.full_window {
            self.keys.insert(key);
        } else if key == KeyCode::KeyP {
            settings.next_preset();
        } else if key == KeyCode::KeyM {
            self.editor.next_mode();
        } else if let Some(index) = technique_key(key) {
            settings.toggle(index);
        } else {
            self.keys.insert(key);
        }
    }
}

/// While a game has the keyboard, the editor only gets what stops it and what no game uses.
fn is_for_editor(event: &egui::Event) -> bool {
    match event {
        egui::Event::Key {
            key,
            pressed,
            modifiers,
            ..
        } => {
            // Letting go always counts, or it would be held forever.
            let is_function = (egui::Key::F1..=egui::Key::F20).contains(key);
            *key == egui::Key::Escape || is_function || modifiers.command || !pressed
        }
        egui::Event::Text(_) => false,
        _ => true,
    }
}

impl ApplicationHandler for App {
    /// Also when macOS ends Maximus itself, from the Dock or when logging out. `run_app` doesn't
    /// return then.
    fn exiting(&mut self, _: &ActiveEventLoop) {
        // What scripts kept a moment ago.
        self.editor.write_kept();
        self.editor.keep_before_exit();
        self.editor.updates.install_if_chosen();
        // Waits for the threads that path trace.
        self.target = None;
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Maximus")
            .with_inner_size(LogicalSize::new(1440, 860))
            .with_min_inner_size(LogicalSize::new(1040, 560));
        #[cfg(windows)]
        let attributes = windows_start::fit(attributes, event_loop.primary_monitor());
        let attributes = match &self.editor.player {
            Some(player) => {
                let full = Some(Fullscreen::Borderless(None));
                attributes
                    .with_title(&player.game.name)
                    .with_min_inner_size(LogicalSize::new(640, 360))
                    .with_fullscreen(full.filter(|_| !player.is_windowed()))
            }
            None => attributes,
        };
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("could not open a window"),
        );
        match self.editor.player.as_ref().and_then(|player| player.icon()) {
            Some(icon) => app_icon::show_picture(&window, icon),
            None => app_icon::show(&window),
        }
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
        self.editor.can_bounce_light = target.renderer.can_bounce_light();
        self.editor.can_page_shadows = target.renderer.can_page_shadows();
        self.editor.can_dlss = target.renderer.has_dlss();
        self.editor.most_frames = target.renderer.most_frames();
        self.editor.set_largest_buffer(target.largest_buffer());
        self.editor.devices = target.devices();
        self.editor.can_path_trace = !self.editor.devices.is_empty();
        self.editor.pictures.largest = target.largest_texture();
        if !self.editor.can_path_trace {
            self.editor.say(Level::Warning, NEEDED);
        }
        self.target = Some(target);
        self.editor.window = Some(window.clone());
        self.window = Some(window);
        self.last_frame = Instant::now();
        self.worked = processor_time::of_this_thread().unwrap_or_default();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        // The mouse alone changes nothing in a picture that is finished.
        let is_hovering = matches!(
            event,
            WindowEvent::CursorMoved { .. } | WindowEvent::AxisMotion { .. }
        ) && !self.interface.input(|input| input.pointer.any_down());
        let soon = self.last_frame + FOLLOWS_MOUSE;
        self.sleeps_until = (self.sleeps_until)
            .filter(|_| is_hovering)
            .map(|until| until.min(soon));
        let always = matches!(
            event,
            WindowEvent::ModifiersChanged(_)
                | WindowEvent::Focused(_)
                | WindowEvent::MouseInput {
                    state: ElementState::Released,
                    ..
                }
        ) || matches!(&event, WindowEvent::KeyboardInput { event, .. } if !event.state.is_pressed());
        if let (Some(input), Some(window)) = (&mut self.input, &self.window)
            && (always || !(self.editor.flying || self.editor.grabbed))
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
            WindowEvent::DroppedFile(path) if self.editor.player.is_none() => {
                self.editor
                    .commands
                    .push(if project_file::is_project(&path) {
                        Command::OpenFile(path)
                    } else if path.extension().is_some_and(|ending| ending == "rs") {
                        Command::Code(CodeAct::ImportFile(path))
                    } else if is_sound(&path) {
                        Command::Sound(SoundAct::ImportFile(path, Vec::new()))
                    } else if is_image(&path) {
                        Command::Material(Act::ImportFile(path))
                    } else {
                        Command::ImportFile(path)
                    });
            }
            // Key releases are not delivered while unfocused.
            WindowEvent::Focused(false) => {
                self.stop_flying();
                self.editor.walk.held = [false; 4];
                self.editor.let_go_of_mouse();
                if let Some(game) = &mut self.editor.game {
                    game.input.clear();
                }
                // A forgotten text field would keep AI tools waiting.
                // A terminal doesn't.
                if self.interface.text_edit_focused()
                    && (self.server.is_some() || self.editor.agents.need_server())
                {
                    self.interface.memory_mut(|memory| {
                        if let Some(field) = memory.focused() {
                            memory.surrender_focus(field);
                        }
                    });
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Right,
                ..
            } if self.editor.flying && !self.editor.full_window => self.stop_flying(),
            WindowEvent::MouseWheel { delta, .. } if self.editor.flying => {
                self.editor.walk.change_speed(match delta {
                    // With Shift, a Mac turns the wheel sideways.
                    MouseScrollDelta::LineDelta(aside, 0.0) => aside,
                    MouseScrollDelta::LineDelta(_, lines) => lines,
                    MouseScrollDelta::PixelDelta(moved) => moved.y as f32 / 40.0,
                });
            }
            WindowEvent::KeyboardInput { event, .. }
                if self.editor.player.is_some()
                    && event.state.is_pressed()
                    && !event.repeat
                    && matches!(event.physical_key, PhysicalKey::Code(key) if self.player_key(key)) =>
                {}
            WindowEvent::KeyboardInput { event, .. } if self.editor.flying => {
                if let PhysicalKey::Code(key) = event.physical_key
                    && !event.repeat
                {
                    let pressed = event.state == ElementState::Pressed;
                    if !(pressed && self.editor.screen_by_key(Button::Key(key))) {
                        self.flying_key(key, pressed);
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key
                    && (!event.repeat || self.editor.slides_with(key))
                {
                    let pressed = event.state == ElementState::Pressed;
                    match key {
                        KeyCode::Escape if self.editor.grabbed && pressed => {
                            self.editor.let_go_of_mouse();
                        }
                        KeyCode::F9
                            if self.editor.grabbed && pressed && self.editor.player.is_none() =>
                        {
                            self.editor.commands.push(Command::Screenshot(1));
                        }
                        _ => self.game_button(Button::Key(key), pressed),
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = state == ElementState::Pressed;
                let button = match button {
                    MouseButton::Left => Button::Mouse(0),
                    MouseButton::Right => Button::Mouse(1),
                    MouseButton::Middle => Button::Mouse(2),
                    _ => return,
                };
                // Otherwise the interface says if it was for the game.
                if self.editor.grabbed || !pressed {
                    self.game_button(button, pressed);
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
            self.sleeps_until = None;
            self.editor.move_mouse(x as f32, y as f32);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Not in `frame`, which doesn't run while the window is minimized.
        self.serve_ai_tools();
        #[cfg(target_os = "macos")]
        self.open_double_clicked();
        let editor = &mut self.editor;
        editor.agents.go_on();
        if editor.agents.take_news() {
            self.sleeps_until = None;
        }
        self.editor.keep_unsaved();
        if let Some(until) = self.sleeps_until.filter(|until| *until > Instant::now()) {
            event_loop.set_control_flow(ControlFlow::WaitUntil(until));
            return;
        }
        // A minimized window may get no events, but unsaved work is kept all the same.
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + LONGEST_WAIT));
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
    const KEYS: [KeyCode; 10] = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
        KeyCode::Digit0,
    ];
    KEYS.iter().position(|known| *known == key)
}

const USAGE: &str = "\
Usage: maximus [COMMAND] [OPTION]...

Commands:
  (none)               open the start screen of the editor
  --gpu-info           describe the graphics card and what it supports
  --bench              measure speed, and compare with the reference pictures
  --compare            measure a saved scene with each of --with, in turns with
                       the first of them. Results are added to the file --out
  --reference          make the reference pictures, in target/reference
  --register           let a double click on a project open this Maximus. A
                       release does that by itself. A Mac needs Maximus.app
  --version            show which version this is
  --export DIR         make a game of the project from --open that runs without
                       Maximus, in a folder in DIR, or an app there on a Mac. It has the
                       quality of --with, of the project, or of the Render tab
  --last-light         play Last Light: see docs/last_light_game.py. With
                       --pictures-only, save pictures of it to --out instead
  --help               show this text

Options:
  --open FILE          a saved project to edit, or to make a picture of with
                       --reference. Pictures and measurements show the scene
                       that was open when it was saved
  --camera NAME        with --reference and --open: the camera of the scene that takes
                       the picture. Its shape sets the height
  --scene NAMES        an example to look at, or scenes to measure, separated by
                       commas. --bench also measures saved ones, such as
                       forest.maximus
  --views PLACES       where --compare looks from, as name:x,y,z:x,y,z with the
                       camera and what it looks at, separated by semicolons
  --with TECHNIQUES    what to draw with: a preset such as ultra, or techniques
                       such as high-sky or none+sun.
                       --bench measures several, separated by commas
  --out DIR            where --bench saves its results, and --last-light its
                       pictures (default: target/bench)
  --pictures-only      let --bench and --compare skip the timing, or --last-light save
                       pictures instead of opening the game
  --quick              let --bench use short runs and one picture for each scene
  --size WIDTHxHEIGHT  how large the pictures of --bench and --reference are.
                       Both have to be the same (default: 2560x1440)
  --samples NUMBER     the paths of light for each pixel of a reference
                       (default: 1024)
  --device NAME        what --gpu-info describes and --reference draws with: gpu,
                       or cpu for the processor (default: gpu)";

/// What was asked for on the command line.
struct Arguments {
    command: Option<String>,
    file: Option<String>,
    scenes: Vec<String>,
    views: Vec<String>,
    settings: Vec<String>,
    out: String,
    pictures_only: bool,
    quick: bool,
    samples: u32,
    size: glam::UVec2,
    device: Device,
    camera: Option<String>,
    /// The folder for --export.
    export: Option<String>,
}

impl Arguments {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut parsed = Self {
            command: None,
            file: None,
            scenes: Vec::new(),
            views: Vec::new(),
            settings: Vec::new(),
            out: "target/bench".into(),
            pictures_only: false,
            quick: false,
            samples: 1024,
            size: bench::SIZE,
            device: Device::Gpu,
            camera: None,
            export: None,
        };
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or(format!("{arg} needs a value"));
            let list = |text: String| text.split(',').map(String::from).collect();
            match arg.as_str() {
                "--gpu-info" | "--bench" | "--compare" | "--reference" | "--register"
                | "--version" | "--help" | "--last-light" => {
                    parsed.command = Some(arg);
                }
                "--export" => {
                    parsed.export = Some(value()?);
                    parsed.command = Some(arg);
                }
                "--open" => parsed.file = Some(value()?),
                "--camera" => parsed.camera = Some(value()?),
                "--scene" => parsed.scenes = list(value()?),
                "--views" => parsed.views = value()?.split(';').map(String::from).collect(),
                "--with" => parsed.settings = list(value()?),
                "--out" => parsed.out = value()?,
                "--pictures-only" => parsed.pictures_only = true,
                "--quick" => parsed.quick = true,
                "--size" => {
                    let text = value()?;
                    let sides = text.split_once('x').and_then(|(width, height)| {
                        let size = glam::uvec2(width.parse().ok()?, height.parse().ok()?);
                        let is_right = size.min_element() >= 16 && size.max_element() <= 8192;
                        is_right.then_some(size)
                    });
                    parsed.size = sides.ok_or(format!("not a size: {text:?}"))?;
                }
                "--samples" => {
                    let text = value()?;
                    parsed.samples = text
                        .parse()
                        .ok()
                        .filter(|samples| *samples > 0)
                        .ok_or(format!("not a number of samples: {text:?}"))?;
                }
                "--device" => {
                    parsed.device = match value()?.as_str() {
                        "gpu" => Device::Gpu,
                        "cpu" => Device::Cpu,
                        other => return Err(format!("not a device: {other:?} (known: gpu, cpu)")),
                    }
                }
                _ => return Err(format!("unknown option: {arg}")),
            }
        }
        let is_bench = parsed.command.as_deref() == Some("--bench");
        let is_known = |name: &String| {
            scenes::exists(name)
                || is_bench
                    && project_file::is_project(name.as_ref())
                    && std::path::Path::new(name).is_file()
        };
        if let Some(name) = parsed.scenes.iter().find(|name| !is_known(name)) {
            let known = scenes::SCENES.map(|(name, ..)| name).join(", ");
            return Err(format!("unknown scene: {name:?} (known: {known})"));
        }
        if parsed.camera.is_some()
            && (parsed.file.is_none() || parsed.command.as_deref() != Some("--reference"))
        {
            return Err("--camera needs --reference and --open".into());
        }
        if parsed.export.is_some() && parsed.file.is_none() {
            return Err("--export needs --open".into());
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
                println!(
                    "\nPresets, changed in the Render menu, or with the key P in the full window:"
                );
                for (name, techniques) in settings::PRESETS {
                    println!("  {name:<8} {techniques}");
                }
                println!(
                    "\nTechniques, switched in the settings, or with 1 to 9 and 0 in the full window:"
                );
                for (name, purpose) in settings::TECHNIQUES {
                    println!("  {name:<20} {purpose}");
                }
                println!(
                    "  {:<20} with upscaling, draw at 67% of the final size, or any from 33 to 100",
                    "scale67"
                );
                if dlss::IS_BUILT_IN {
                    println!("  {:<20} let NVIDIA DLSS do the upscaling", "dlss");
                    println!(
                        "  {:<20} the same, in the mode that fits the picture",
                        "dlssauto"
                    );
                    println!(
                        "  {:<20} show 4 pictures for each that is drawn, or 2 to 6, with DLSS",
                        "frames4"
                    );
                }
            }
            // Also how an update checks that a new version runs: see install.rs.
            Some("--version") => println!("Maximus {}", update::VERSION),
            Some("--register") => {
                project_file::register()?;
                println!("A double click on a project opens this Maximus.");
            }
            Some("--gpu-info") => {
                let gpu = match self.device {
                    Device::Gpu => pollster::block_on(Gpu::new(Gpu::instance(), None, false)),
                    Device::Cpu => Gpu::of_processor()?,
                };
                print!("{}", gpu.report());
            }
            Some("--export") => {
                let (folder, file) = (self.export.as_deref(), self.file.as_deref());
                let (folder, file) = folder.zip(file).ok_or("--export needs --open")?;
                let mut editor = Editor::new(None, None);
                // As the Render tab was left in the editor, if nothing else is said.
                let known = Preferences::file().and_then(|file| Preferences::open(&file).rendering);
                let known = known.as_deref().and_then(Settings::remembered);
                editor.settings = match (self.settings.first(), known) {
                    (None, Some(known)) => known,
                    _ => self.settings()?,
                };
                let missing = editor.open_file(file.as_ref())?;
                if !missing.is_empty() {
                    return Err(missing.join("\n").into());
                }
                // What is said here counts more than what the project has.
                if !self.settings.is_empty() {
                    std::sync::Arc::make_mut(&mut editor.document.export).quality = None;
                }
                println!("{}", editor.export_now(folder.as_ref())?.display());
            }
            Some("--last-light") if self.pictures_only => last_light::pictures(self.out.as_ref())?,
            Some("--last-light") => last_light::play()?,
            Some("--compare") => feature_test::run(&feature_test::Options {
                file: self.out.clone().into(),
                scene: self.file.clone().ok_or("--compare needs --open")?.into(),
                settings: self.settings.clone(),
                views: self.views.clone(),
                size: self.size,
                pictures_only: self.pictures_only,
            })?,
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
                size: self.size,
            })?,
            Some("--reference") => {
                let gpu = match self.device {
                    Device::Gpu => pollster::block_on(Gpu::new(Gpu::instance(), None, true)),
                    Device::Cpu => Gpu::of_processor()?,
                };
                if let Some(file) = &self.file {
                    return bench::picture_of(
                        &gpu,
                        file.as_ref(),
                        self.camera.as_deref(),
                        self.settings()?,
                        self.samples,
                        self.size,
                    );
                }
                bench::make_references(
                    &gpu,
                    &self.scenes(),
                    self.settings()?,
                    self.samples,
                    self.size,
                )?;
            }
            _ => {
                if update::recover() {
                    return Ok(());
                }
                // Without a choice on the command line, it is the one from last time.
                let settings = self.settings.first().map(|_| self.settings());
                let mut editor = Editor::new(settings.transpose()?, Preferences::file());
                editor.set_cache(texture_cache::TextureCache::of_this_computer());
                editor.show_start = self.file.is_none() && self.scenes.is_empty();
                if let Some(file) = &self.file {
                    editor.commands.push(Command::OpenFile(file.into()));
                } else if let Some(name) = self.scenes.first() {
                    let mut known = scenes::SCENES.iter().map(|(name, ..)| *name);
                    let name = known.find(|known| known == name).ok_or("unknown scene")?;
                    editor.commands.push(Command::OpenExample(name));
                }
                project_file::register_at_start();
                let event_loop = event_loop()?;
                #[cfg(target_os = "macos")]
                project_file::listen();
                let waker = event_loop.create_proxy();
                let mut app = App::new(editor, waker);
                event_loop.run_app(&mut app)?;
                let order = app.editor.updates.order.take();
                // The window has to be gone before another version opens one.
                drop(app);
                if let Some(order) = order {
                    order.carry_out();
                }
            }
        }
        Ok(())
    }
}

/// Plays the exported game that belongs to this program, and nothing else.
fn play(files: &std::path::Path) -> Result<(), Box<dyn Error>> {
    let mut player = Player::open(files)?;
    let folder = player::own_folder(&player.game);
    if let Some(folder) = &folder
        && let Err(error) = player::start_log(folder)
    {
        eprintln!(
            "There is no log, because {} can't be used: {error}",
            folder.display()
        );
    }
    let game = &player.game;
    log::info!(
        "{} {}, made with Maximus {}",
        game.name,
        game.version,
        game.engine
    );
    // Otherwise its images would lie in there for everybody.
    let cache = texture_cache::TextureCache::of_program(&player::place_of(game));
    let cache = cache.map(texture_cache::TextureCache::encrypted);
    player.keep_in(folder);
    let mut editor = Editor::new(Some(Settings::default()), None);
    editor.set_cache(cache);
    editor.become_player(player);
    let event_loop = event_loop()?;
    let waker = event_loop.create_proxy();
    event_loop.run_app(&mut App::new(editor, waker))?;
    Ok(())
}

/// Shows why it ends to those who can't read the command line.
fn say_why(error: &str) {
    eprintln!("{error}");
    #[cfg(windows)]
    windows_start::say(error);
    #[cfg(target_os = "macos")]
    if player::files().is_some() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_description(error)
            .show();
    }
}

fn main() {
    #[cfg(windows)]
    windows_start::prepare();
    if let Some(files) = player::files() {
        if let Err(error) = play(&files) {
            log::error!("{error}");
            say_why(&error.to_string());
            std::process::exit(1);
        }
        return;
    }
    env_logger::init();
    let arguments = match Arguments::parse(std::env::args().skip(1)) {
        Ok(arguments) => arguments,
        Err(error) => {
            eprintln!("{error}\n\n{USAGE}");
            #[cfg(windows)]
            windows_start::say(&error);
            std::process::exit(2);
        }
    };
    if let Err(error) = arguments.run() {
        say_why(&error.to_string());
        std::process::exit(1);
    }
}
