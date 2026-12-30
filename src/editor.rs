//! What the editor does: commands, undo, selecting, moving things in the viewport, and playing.
//!
//! editor_ui.rs and editor_windows.rs draw it.

use std::{
    f32::consts::TAU,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use egui::{Key, Modifiers, Pos2, Rect, Vec2, pos2};
use glam::{Mat4, Quat, Vec3, Vec4Swizzles};

use crate::{
    animation::{Moves, nearest_angles},
    bounced_light,
    camera::{Camera, NEAR},
    document::{self, Document, Library, Object, Shape},
    path_settings::PathSettings,
    preferences::Preferences,
    scene::Scene,
    scenes,
    settings::Settings,
    sound::{self, Heard},
    timeline::{Action, Timeline},
};

/// Everything that a menu, a button or a key can do.
#[derive(Clone, PartialEq, Debug)]
pub enum Command {
    New,
    Open,
    OpenFile(PathBuf),
    OpenExample(&'static str),
    /// Turns the example into a scene that can be edited.
    EditCopy,
    ShowStart,
    Save,
    SaveAs,
    Quit,
    Undo,
    Redo,
    /// Asks for a file with a 3D model, and adds what is in it.
    Import,
    ImportFile(PathBuf),
    /// Asks for a file that the selected object plays.
    ChooseSound,
    /// In the middle of the view, or at a point in the window.
    Add(Shape, Option<Pos2>),
    Duplicate,
    Delete,
    Rename,
    Select(Option<usize>),
    ToggleHidden(usize),
    ShowAll,
    /// Looks at the selected object, or at everything.
    Focus,
    Look(View),
    Play,
    PlayFullWindow,
    Pause,
    Step,
    Stop,
    ShowSettings(Page),
    ToggleFullscreen,
    Animate(Action),
}

/// What only the window can do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Request {
    Quit,
    ToggleFullscreen,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Move,
    Rotate,
    Scale,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Inspector,
    World,
    Render,
}

/// What is shown below the viewport.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Below {
    Assets,
    Console,
    Animation,
}

/// The pages of the settings window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Render,
    PathTracing,
    Controls,
}

/// How the scene is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// With the techniques, as fast as possible.
    Realtime,
    /// By following light. The game stands still for it.
    PathTraced,
}

impl Mode {
    pub const ALL: [Self; 2] = [Self::Realtime, Self::PathTraced];

    pub fn name(self) -> &'static str {
        match self {
            Self::Realtime => "Realtime",
            Self::PathTraced => "Path Traced",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Play {
    Stopped,
    Playing,
    Paused,
}

/// Where the camera looks from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Perspective,
    Front,
    Right,
    Top,
}

impl View {
    pub const ALL: [Self; 4] = [Self::Perspective, Self::Front, Self::Right, Self::Top];

    pub fn name(self) -> &'static str {
        match self {
            Self::Perspective => "Perspective",
            Self::Front => "Front",
            Self::Right => "Right",
            Self::Top => "Top",
        }
    }

    fn side(self) -> Vec3 {
        match self {
            Self::Perspective => Vec3::new(4.5, 2.8, 6.0),
            Self::Front => Vec3::Z,
            Self::Right => Vec3::X,
            // Exactly from above there is no "up" in the picture.
            Self::Top => Vec3::new(0.0, 1.0, 1e-3),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Warning,
    Error,
}

/// A line in the console.
pub struct Message {
    pub level: Level,
    pub text: String,
    /// In seconds since Maximus was started.
    pub time: u64,
}

/// The part of the selected object's handles that the mouse holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handle {
    Axis(usize),
    /// The middle: moves in any direction, or scales all sides alike.
    Middle,
}

/// An object that follows the mouse until its button is let go.
pub struct Drag {
    pub handle: Handle,
    tool: Tool,
    index: usize,
    /// As it was seen, and as it was in the document.
    before: Object,
    original: Object,
    start: Pos2,
    /// How far the mouse moves in the window for each radian around the axis.
    along_ring: Vec2,
}

/// The steps of snapping: meters, degrees, and parts of the size.
pub const STEPS: [f32; 3] = [0.25, 15.0, 0.1];
/// The length of an arrow and the radius of a ring, in points of the window.
const ARROW: f32 = 85.0;
const RING: f32 = 72.0;
/// Must be even. Enough for a smooth ring.
const RING_POINTS: usize = 64;

/// What the viewport shows, to go from the scene to the window and back.
#[derive(Clone, Copy)]
pub struct Viewport {
    pub rect: Rect,
    camera: Camera,
}

impl Viewport {
    fn aspect(&self) -> f32 {
        self.rect.width() / self.rect.height()
    }

    /// Where a point is in the window, or nothing if it is behind the camera.
    pub fn project(&self, point: Vec3) -> Option<Pos2> {
        let clip = self.camera.view_projection(self.aspect()) * point.extend(1.0);
        (clip.w > NEAR).then(|| {
            let place = clip.xy() / clip.w;
            pos2(
                self.rect.center().x + place.x * self.rect.width() / 2.0,
                self.rect.center().y - place.y * self.rect.height() / 2.0,
            )
        })
    }

    /// The part of a line that is in front of the camera.
    pub fn line(&self, from: Vec3, to: Vec3) -> Option<[Pos2; 2]> {
        let depth = |point: Vec3| (point - self.camera.position).dot(self.camera.forward());
        let (a, b, near) = (depth(from), depth(to), 2.0 * NEAR);
        let cut = || from.lerp(to, (near - a) / (b - a));
        let (from, to) = match (a > near, b > near) {
            (true, true) => (from, to),
            (true, false) => (from, cut()),
            (false, true) => (cut(), to),
            (false, false) => return None,
        };
        Some([self.project(from)?, self.project(to)?])
    }

    /// The direction from the camera to a point in the window.
    fn ray(&self, point: Pos2) -> Vec3 {
        let slopes = self.camera.slopes(self.aspect());
        let [right, up] = self.camera.sides();
        let place = (point - self.rect.center()) / (self.rect.size() / 2.0);
        self.camera.forward() + right * place.x * slopes.x - up * place.y * slopes.y
    }

    /// How large one point of the window is, at the depth of `place`.
    fn point_size(&self, place: Vec3) -> f32 {
        let depth = (place - self.camera.position).dot(self.camera.forward());
        2.0 * self.camera.slopes(1.0).y * depth.max(NEAR) / self.rect.height()
    }
}

pub struct Editor {
    pub document: Document,
    /// The document as it is in its file.
    saved: Document,
    path: Option<PathBuf>,
    /// The name of an example. These are written in code, so only a copy can be edited.
    pub example: Option<&'static str>,
    /// The document at the last step that can be undone.
    last: Document,
    /// The document that the last scene was made from.
    sent: Document,
    sent_moves: Moves,
    undo: Vec<Document>,
    redo: Vec<Document>,
    pub selected: Option<usize>,
    pub library: Library,
    pub settings: Settings,
    /// Follows light through the scene instead of using the techniques. Slow, but it shows light
    /// as it really bounces.
    pub path_tracing: bool,
    /// The same while the game is paused. Playing on ends it.
    path_tracing_pause: bool,
    pub path_settings: PathSettings,
    pub can_path_trace: bool,
    pub can_upscale: bool,
    /// The samples in the path-traced picture, and how many it will get.
    pub path_samples: Option<(u32, u32)>,
    pub camera: Camera,
    pub view: View,
    /// From the camera to the point it turns around.
    distance: f32,
    pub viewport: Viewport,
    pub tool: Tool,
    pub snapping: bool,
    pub tab: Tab,
    pub drag: Option<Drag>,
    pub play: Play,
    /// Flying through the scene with the mouse and W A S D.
    pub flying: bool,
    /// Playing without the editor around it.
    pub full_window: bool,
    camera_before_play: Option<(Camera, View)>,
    pub time: f32,
    pub show_grid: bool,
    /// The screen to choose a scene, instead of the editor.
    pub show_start: bool,
    pub below: Below,
    pub timeline: Timeline,
    pub settings_page: Option<Page>,
    pub show_about: bool,
    /// The name in the inspector should get the keyboard.
    pub rename: bool,
    /// What the hierarchy, the assets and the console are searched for.
    pub searches: [String; 3],
    /// Which folder of the assets is open.
    pub folder: usize,
    /// Which levels the console shows.
    pub levels: [bool; 3],
    /// The setting that is explained in the settings window.
    pub explained: usize,
    /// What to do after asking about unsaved changes.
    pub waiting: Option<Command>,
    pub alert: Option<String>,
    pub messages: Vec<Message>,
    started: Instant,
    pub commands: Vec<Command>,
    /// The scene has to be sent to the graphics card again.
    changed: bool,
    pub triangles: usize,
    pub preferences: Preferences,
    preferences_file: Option<PathBuf>,
    /// Settings from the command line are only for this time.
    remember_settings: bool,
}

impl Editor {
    pub fn new(settings: Option<Settings>, preferences_file: Option<PathBuf>) -> Self {
        let preferences = preferences_file
            .as_deref()
            .map_or_else(Preferences::default, Preferences::open);
        let known = preferences
            .rendering
            .as_deref()
            .and_then(|text| Settings::parse(text).ok());
        let document = Document::default();
        let library = Library::new();
        let camera = (library.scene(&document, Moves::Game).path)(0.0);
        let mut editor = Self {
            saved: document.clone(),
            last: document.clone(),
            sent: document.clone(),
            sent_moves: Moves::Game,
            document,
            path: None,
            example: None,
            undo: Vec::new(),
            redo: Vec::new(),
            selected: Some(1),
            library,
            remember_settings: settings.is_none(),
            path_tracing: preferences.path_tracing && settings.is_none(),
            path_tracing_pause: false,
            path_settings: preferences.path_settings.checked(),
            settings: settings.or(known).unwrap_or_default(),
            can_path_trace: false,
            can_upscale: false,
            path_samples: None,
            camera,
            view: View::Perspective,
            distance: camera.position.length(),
            viewport: Viewport {
                rect: Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0)),
                camera,
            },
            tool: Tool::Move,
            snapping: preferences.snapping,
            tab: Tab::Inspector,
            drag: None,
            play: Play::Stopped,
            flying: false,
            full_window: false,
            camera_before_play: None,
            time: 0.0,
            show_grid: true,
            show_start: false,
            below: Below::Assets,
            timeline: Timeline::default(),
            settings_page: None,
            show_about: false,
            rename: false,
            searches: Default::default(),
            folder: 1,
            levels: [true; 3],
            explained: 1,
            waiting: None,
            alert: None,
            messages: Vec::new(),
            started: Instant::now(),
            commands: Vec::new(),
            changed: false,
            triangles: 0,
            preferences,
            preferences_file,
        };
        let version = concat!("Maximus ", env!("CARGO_PKG_VERSION"));
        editor.say(Level::Info, version);
        editor
    }

    /// Adds a line to the console.
    pub fn say(&mut self, level: Level, text: impl Into<String>) {
        self.messages.push(Message {
            level,
            text: text.into(),
            time: self.started.elapsed().as_secs(),
        });
        if self.messages.len() > 1000 {
            self.messages.remove(0);
        }
    }

    /// Says that something did not work, also to those who don't look at the console.
    fn fail(&mut self, text: String) {
        self.say(Level::Error, text.clone());
        self.alert = Some(text);
    }

    /// Writes down what should be the same next time, if it changed.
    pub fn remember(&mut self) {
        let Some(file) = &self.preferences_file else {
            return;
        };
        let mut known = self.preferences.clone();
        known.snapping = self.snapping;
        if self.remember_settings {
            known.rendering = Some(self.settings.to_string());
            known.path_tracing = self.path_tracing;
            known.path_settings = self.path_settings;
        }
        if known == self.preferences {
            return;
        }
        let saved = known.save(file);
        self.preferences = known;
        if let Err(error) = saved {
            // Once is enough: it would fail after every change.
            self.preferences_file = None;
            let text = format!("The settings can't be remembered: {error}");
            self.say(Level::Warning, text);
        }
    }

    fn used(&mut self, path: &Path) {
        let Some(file) = &self.preferences_file else {
            return;
        };
        self.preferences.used(path);
        if let Err(error) = self.preferences.save(file) {
            log::warn!("could not remember the scene: {error}");
        }
    }

    /// The name of the scene, without its folder and ending.
    pub fn name(&self) -> String {
        match (self.example, &self.path) {
            (Some(name), _) => scenes::title(name),
            (None, Some(path)) => path
                .file_stem()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
            (None, None) => "Untitled".into(),
        }
    }

    /// Objects can only be changed in scenes from a file, and not while they play.
    pub fn can_edit(&self) -> bool {
        self.example.is_none() && self.play == Play::Stopped
    }

    pub fn title(&self) -> String {
        if self.show_start {
            return "Maximus".into();
        }
        let mark = if self.is_unsaved() { "*" } else { "" };
        format!("{}{mark} - Maximus", self.name())
    }

    pub fn is_unsaved(&self) -> bool {
        self.example.is_none() && self.document != self.saved
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn selected_object(&self) -> Option<&Object> {
        self.document.objects.get(self.selected?)
    }

    /// Tells how much detail models can have.
    pub fn set_largest_buffer(&mut self, bytes: u64) {
        self.library.largest_buffer = bytes;
    }

    pub fn scene(&self) -> Scene {
        self.example
            .and_then(scenes::by_name)
            .unwrap_or_else(|| self.library.scene(&self.document, self.moves()))
    }

    /// The scene, if it is not the one that was asked for last.
    pub fn take_changed_scene(&mut self) -> Option<Scene> {
        std::mem::take(&mut self.changed).then(|| {
            self.sent = self.document.clone();
            self.sent_moves = self.moves();
            self.scene()
        })
    }

    /// Call after every frame. Whatever changed since the last step becomes a new one, unless
    /// the change is still going on.
    pub fn finish_frame(&mut self, busy: bool) {
        if self.example.is_some() {
            return;
        }
        self.changed |= self.document != self.sent || self.moves() != self.sent_moves;
        if self.document == self.last {
            return;
        }
        if !busy && self.drag.is_none() && !self.timeline.is_dragging() {
            let before = std::mem::replace(&mut self.last, self.document.clone());
            self.undo.push(before);
            // Enough steps to go back, without ever filling the memory.
            while self.undo.len() > 200
                || self.undo.len() > 10
                    && self
                        .undo
                        .iter()
                        .map(|step| step.objects.len())
                        .sum::<usize>()
                        > 1_000_000
            {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
    }

    /// Does everything that was asked for, and returns what the window has to do.
    pub fn run_commands(&mut self) -> Vec<Request> {
        let commands = std::mem::take(&mut self.commands);
        let requests = commands.into_iter().filter_map(|command| self.run(command));
        requests.collect()
    }

    fn run(&mut self, command: Command) -> Option<Request> {
        let leaves_document = matches!(
            command,
            Command::New
                | Command::Open
                | Command::OpenFile(_)
                | Command::OpenExample(_)
                | Command::ShowStart
                | Command::Quit
        );
        let works_anywhere = matches!(
            command,
            Command::ShowSettings(_) | Command::ToggleFullscreen
        );
        if self.show_start && matches!(command, Command::ImportFile(_)) {
            self.run_now(Command::New);
        }
        if self.show_start && !leaves_document && !works_anywhere {
            return None;
        }
        if leaves_document && self.is_unsaved() {
            self.waiting = Some(command);
            return None;
        }
        self.run_now(command)
    }

    /// Goes on with what was waiting for an answer about unsaved changes.
    pub fn answer(&mut self, save: bool) -> Option<Request> {
        let command = self.waiting.take()?;
        if save && !self.save(false) {
            return None;
        }
        self.run_now(command)
    }

    fn run_now(&mut self, command: Command) -> Option<Request> {
        match command {
            Command::New => {
                self.show_document(Document::default(), None);
                self.selected = Some(1);
            }
            Command::Open => {
                if let Some(path) = self.ask_for_file(&SCENE_FILES, |dialog| dialog.pick_file()) {
                    self.open(&path);
                }
            }
            Command::OpenFile(path) => self.open(&path),
            Command::OpenExample(name) => {
                self.stop();
                self.example = Some(name);
                self.selected = None;
                self.show_start = false;
                self.reset_view();
                self.say(Level::Info, format!("Opened the example {}", self.name()));
            }
            Command::EditCopy => self.edit_copy(),
            Command::ShowStart => {
                self.show_document(Document::default(), None);
                self.show_start = true;
            }
            Command::Save => {
                self.save(false);
            }
            Command::SaveAs => {
                self.save(true);
            }
            Command::Quit => return Some(Request::Quit),
            Command::ToggleFullscreen => return Some(Request::ToggleFullscreen),
            Command::ShowSettings(page) => self.settings_page = Some(page),
            Command::Focus => self.focus(),
            Command::Look(view) => {
                let center = self.camera.position + self.camera.forward() * self.distance;
                let side = view.side().normalize();
                self.camera = Camera::new(center + side * self.distance, center);
                self.view = view;
            }
            Command::Play => self.start(false),
            Command::PlayFullWindow => self.start(true),
            Command::Pause => {
                self.play = match self.play {
                    Play::Stopped => Play::Stopped,
                    Play::Playing => Play::Paused,
                    Play::Paused => {
                        self.path_tracing_pause = false;
                        Play::Playing
                    }
                }
            }
            Command::Step => {
                if self.play != Play::Stopped {
                    self.play = Play::Paused;
                    self.time += 1.0 / 60.0;
                }
            }
            Command::Stop => self.stop(),
            Command::Select(index) => {
                self.selected = index;
                self.timeline.select_nothing();
                self.tab = Tab::Inspector;
            }
            _ if self.example.is_some() => {
                let text = "Examples can't be edited. Use File > Edit a Copy to change a copy of \
                            this one.";
                self.say(Level::Warning, text);
            }
            _ if self.play != Play::Stopped => {
                self.say(Level::Warning, "Stop playing to edit the scene.");
            }
            Command::Undo => {
                if let Some(document) = self.undo.pop() {
                    self.redo.push(self.document.clone());
                    self.go_to(document);
                }
            }
            Command::Redo => {
                if let Some(document) = self.redo.pop() {
                    self.undo.push(self.document.clone());
                    self.go_to(document);
                }
            }
            Command::Import => {
                if let Some(path) = self.ask_for_file(&MODEL_FILES, |dialog| dialog.pick_file()) {
                    self.import(&path);
                }
            }
            Command::ImportFile(path) => self.import(&path),
            Command::ChooseSound => {
                if self.selected_object().is_some()
                    && let Some(path) = self.ask_for_file(&SOUND_FILES, |dialog| dialog.pick_file())
                {
                    self.give_sound(&path);
                }
            }
            Command::Add(shape, point) => {
                let mut object = Object::new(shape);
                object.position = self.free_place(&object, point);
                self.add(object);
            }
            Command::Animate(action) => self.animate(action),
            Command::Duplicate if self.timeline.has_selected_keys() => {
                self.animate(Action::DuplicateKeys);
            }
            Command::Delete if self.timeline.has_selected_keys() => {
                self.animate(Action::DeleteKeys);
            }
            Command::Duplicate => {
                if let Some(object) = self.selected_object() {
                    self.add(Self::moved_aside(object, Vec3::X));
                }
            }
            Command::Rename => {
                self.rename = self.selected.is_some();
                self.tab = Tab::Inspector;
            }
            Command::ToggleHidden(index) => {
                if let Some(object) = self.document.objects.get_mut(index) {
                    object.hidden = !object.hidden;
                }
            }
            Command::ShowAll => {
                for object in &mut self.document.objects {
                    object.hidden = false;
                }
            }
            Command::Delete => {
                if self.selected_object().is_some()
                    && let Some(index) = self.selected.take()
                {
                    // It may still be held.
                    self.drag = None;
                    self.timeline.select_nothing();
                    self.document.objects.remove(index);
                }
            }
        }
        None
    }

    /// Looks at the selected object. If there is none, at all of them.
    fn focus(&mut self) {
        if let Some(object) = self.selected_object() {
            let object = self.shown(object);
            let size = self.size_of(&object);
            self.look_at(object.position, size);
        } else if self.example.is_some() {
            self.reset_view();
        } else {
            // Without the ground, which is usually much larger than what stands on it.
            let objects = || {
                let objects = self.document.objects.iter();
                let objects = objects.filter(|object| object.shape != Shape::Plane);
                objects.map(|object| self.shown(object))
            };
            let count = objects().count().max(1) as f32;
            let center = objects().map(|object| object.position).sum::<Vec3>() / count;
            let reach = |object: Object| object.position.distance(center) + self.size_of(&object);
            let size = objects().map(reach).fold(1.0, f32::max);
            self.look_at(center, size);
        }
    }

    fn start(&mut self, full_window: bool) {
        if self.play == Play::Stopped {
            self.end_drag(false);
            self.end_key_drag(false);
            self.timeline.playing = false;
            self.timeline.recording = false;
            self.timeline.select_nothing();
            self.camera_before_play = Some((self.camera, self.view));
            self.time = 0.0;
        }
        self.path_tracing_pause = false;
        self.play = Play::Playing;
        self.full_window = full_window;
        self.flying = full_window;
    }

    /// How the scene is drawn now. A game always plays in real time.
    pub fn mode(&self) -> Mode {
        let path_tracing = match self.play {
            Play::Stopped => self.path_tracing,
            Play::Playing => false,
            Play::Paused => self.path_tracing_pause,
        };
        match path_tracing && self.can_path_trace {
            true => Mode::PathTraced,
            false => Mode::Realtime,
        }
    }

    /// Path tracing pauses the game. After it stops, the mode is the one from before.
    pub fn set_mode(&mut self, mode: Mode) {
        let path_tracing = mode == Mode::PathTraced;
        if path_tracing && !self.can_path_trace {
            let text = "Path tracing needs a graphics card with ray queries and timers.";
            self.alert = Some(text.into());
        } else if self.play == Play::Stopped {
            self.path_tracing = path_tracing;
        } else {
            self.path_tracing_pause = path_tracing;
            if path_tracing {
                self.play = Play::Paused;
            }
        }
    }

    /// Pauses the game for a path-traced picture, or goes on playing. For the full window, which
    /// has no other way to do that.
    pub fn switch_mode(&mut self) {
        if self.mode() == Mode::PathTraced {
            self.start(true);
        } else if self.can_path_trace {
            self.set_mode(Mode::PathTraced);
        }
    }

    /// The settings that the scene is drawn with. The editor always has bounced light, so that a
    /// scene looks the same while it is edited and played: from probes, unless another way to find
    /// it is on.
    pub fn drawn_settings(&self) -> Settings {
        Self::with_bounced_light(self.settings)
    }

    /// True if a technique is on, whatever is chosen for it.
    pub fn is_needed(&self, name: &str) -> bool {
        let mut without = self.settings;
        without.switch(name, false);
        Self::with_bounced_light(without).has(name)
    }

    fn with_bounced_light(mut settings: Settings) -> Settings {
        if bounced_light::method(settings).is_none() {
            settings.switch("probes", true);
        }
        settings
    }

    /// Ends playing, and puts everything back as it was.
    pub fn stop(&mut self) {
        self.flying = false;
        self.full_window = false;
        self.play = Play::Stopped;
        self.time = 0.0;
        if let Some((camera, view)) = self.camera_before_play.take() {
            (self.camera, self.view) = (camera, view);
        }
    }

    /// Ends flying with the mouse. Without the editor around it, that also ends playing.
    pub fn stop_flying(&mut self) {
        self.flying = false;
        if self.full_window {
            self.stop();
        }
    }

    /// Turns the camera while flying.
    pub fn look(&mut self, dx: f32, dy: f32) {
        self.camera.look(dx, dy);
        self.view = View::Perspective;
    }

    /// Where a new object goes: standing on what is at a point in the window, or on the floor in
    /// the middle of the view, next to what is there.
    fn free_place(&self, object: &Object, point: Option<Pos2>) -> Vec3 {
        let shape = object.shape;
        let [low, _] = self.library.corners(object);
        // Lamps hang above.
        let above = match shape {
            Shape::Lamp => 2.0,
            _ => (-low.y * object.scale.y).max(0.0),
        };
        if let Some(point) = point {
            let from = self.camera.position;
            let along = self.viewport.ray(point);
            let floor = Some(-from.y / along.y).filter(|&far| far > 0.0 && far < 200.0);
            let hit = self.hit(point).map(|(_, far)| far);
            let far = hit.into_iter().chain(floor).fold(f32::INFINITY, f32::min);
            let far = if far.is_finite() { far } else { self.distance };
            let mut place = from + along * far;
            if self.snapping {
                place = snapped(place, STEPS[0]);
            }
            return place + Vec3::Y * above;
        }
        let center = self.camera.position + self.camera.forward() * self.distance;
        let mut place = Vec3::new(center.x.round(), above, center.z.round());
        let taken = |place: Vec3| {
            let mut others = self.document.objects.iter();
            others.any(|other| {
                let room = match other.shape {
                    Shape::Plane => return false,
                    // Things can stand in grass, which can be everywhere.
                    Shape::Grass => 0.1,
                    _ => 0.9,
                };
                (other.position - place).with_y(0.0).length() < room
            })
        };
        while shape != Shape::Plane && taken(place) {
            place.x += 1.5;
        }
        place
    }

    /// Adds the pieces of a model, as far from each other as in the file.
    fn import(&mut self, path: &Path) {
        let (objects, notes) = match self.library.import(path) {
            Ok(found) => found,
            Err(error) => return self.fail(error),
        };
        let Some(first) = objects.first() else { return };
        let place = self.free_place(first, None);
        let moved = (place - first.position).with_y(0.0);
        let lowest = |object: &Object| object.position.y + self.library.corners(object)[0].y;
        let lowest = objects.iter().map(lowest).fold(f32::INFINITY, f32::min);
        // Nothing starts below the floor.
        let moved = moved + Vec3::Y * (-lowest).max(0.0);
        let text = format!("Imported {}", path.display());
        self.say(Level::Info, text);
        for note in notes {
            self.say(Level::Warning, note);
        }
        for mut object in objects {
            object.position += moved;
            self.add(object);
        }
    }

    /// Lets the selected object play a file. How loud it is and the rest stay as they were.
    fn give_sound(&mut self, path: &Path) {
        if let Err(error) = sound::read(path) {
            return self.fail(error);
        }
        let object = self
            .selected
            .and_then(|index| self.document.objects.get_mut(index));
        if let (Some(object), Ok(path)) = (object, std::path::absolute(path)) {
            object.sound.get_or_insert_default().file = path;
            self.tab = Tab::Inspector;
        }
    }

    /// What is heard at this moment of the game. Hidden objects are silent.
    pub fn sounds(&self) -> Vec<Heard<'_>> {
        if self.play == Play::Stopped || self.example.is_some() {
            return Vec::new();
        }
        let objects = self.document.objects.iter().enumerate();
        let heard = objects.filter(|(_, object)| !object.hidden);
        let heard = heard.filter_map(|(index, object)| {
            let sound = object.sound.as_ref()?;
            let place = self.shown(object).transform_at(self.time).w_axis;
            Some(Heard {
                number: index as u64,
                file: &sound.file,
                volume: sound.volume,
                reach: sound.reach,
                repeats: sound.repeats,
                place: place.truncate(),
            })
        });
        heard.collect()
    }

    fn add(&mut self, mut object: Object) {
        object.name = self.document.free_name(&object.name);
        self.document.objects.push(object);
        self.timeline.select_nothing();
        self.selected = Some(self.document.objects.len() - 1);
        self.tab = Tab::Inspector;
    }

    fn go_to(&mut self, document: Document) {
        self.document = document;
        self.last = self.document.clone();
        self.drag = None;
        self.selected = self
            .selected
            .filter(|index| *index < self.document.objects.len());
        self.check_selected_keys();
        self.changed = true;
    }

    /// Returns which models could not be read.
    fn show_document(&mut self, document: Document, path: Option<PathBuf>) -> Vec<String> {
        let errors = self.library.load_all(&document);
        self.stop();
        self.show_start = false;
        self.example = None;
        self.saved = document.clone();
        self.path = path;
        self.undo.clear();
        self.redo.clear();
        self.timeline = Timeline::default();
        self.go_to(document);
        self.selected = None;
        self.reset_view();
        errors
    }

    /// Shows a copy of the example as a new scene, seen from the same place.
    fn edit_copy(&mut self) {
        let Some((name, scene)) = self
            .example
            .and_then(|name| Some((name, scenes::by_name(name)?)))
        else {
            return;
        };
        self.stop();
        let view = (self.camera, self.distance, self.view);
        let document = Document::from_example(&scene, scenes::shapes(name));
        self.show_document(document, None);
        (self.camera, self.distance, self.view) = view;
        // It is in no file yet, so closing it has to ask.
        self.saved = Document::default();
        let title = scenes::title(name);
        let mut text = format!(
            "Opened a copy of the example {title}. Save it to keep it. It is made of the shapes in \
             Assets, so some objects can look a little different."
        );
        if (scene.sky)(0.0) != (scene.sky)(5.0) {
            text += " The sun stands still in the copy.";
        }
        self.say(Level::Info, text);
    }

    /// Starts to look at a scene that was just opened.
    fn reset_view(&mut self) {
        let start = if self.example.is_some() { 0.9 } else { 0.0 };
        self.camera = (self.scene().path)(start);
        self.distance = self.camera.position.length().clamp(2.0, 12.0);
        self.view = View::Perspective;
        self.changed = true;
    }

    fn open(&mut self, path: &Path) {
        match Document::open(path) {
            Ok(mut document) => {
                let view = document.view.take();
                let sounds = document.missing_sounds();
                let mut errors = self.show_document(document, Some(path.into()));
                errors.extend(sounds);
                if let Some(view) = view {
                    self.camera = view.camera();
                    self.distance = view.from.distance(view.to);
                }
                self.used(path);
                self.say(Level::Info, format!("Opened {}", path.display()));
                if !errors.is_empty() {
                    self.fail(errors.join("\n"));
                }
            }
            Err(error) => self.fail(error),
        }
    }

    /// Returns false if nothing was saved.
    fn save(&mut self, elsewhere: bool) -> bool {
        if self.example.is_some() {
            return false;
        }
        let path = match &self.path {
            Some(path) if !elsewhere => Some(path.clone()),
            _ => self.ask_where_to_save(),
        };
        let Some(path) = path else { return false };
        let mut file = self.document.clone();
        file.view = Some(document::View {
            from: self.camera.position,
            to: self.camera.position + self.camera.forward() * self.distance,
        });
        match file.save(&path) {
            Ok(()) => {
                self.saved = self.document.clone();
                self.used(&path);
                self.say(Level::Info, format!("Saved {}", path.display()));
                self.path = Some(path);
                true
            }
            Err(error) => {
                self.fail(error);
                false
            }
        }
    }

    /// Shows the system's window to choose a file.
    fn ask_for_file(
        &mut self,
        (name, endings): &(&str, &[&str]),
        ask: impl FnOnce(rfd::FileDialog) -> Option<PathBuf>,
    ) -> Option<PathBuf> {
        let start = Instant::now();
        let path = ask(rfd::FileDialog::new().add_filter(*name, endings));
        // On Linux it comes from another program, and a missing one looks like a "no". Nobody
        // says no this fast, and the first try takes the longest, about 300 ms.
        let missing = path.is_none() && start.elapsed() < Duration::from_millis(400);
        if cfg!(target_os = "linux") && missing {
            let text = "The window to choose a file could not be opened. Install zenity, or \
                        xdg-desktop-portal with the part for your desktop, and try again.";
            self.fail(text.into());
        }
        path
    }

    fn ask_where_to_save(&mut self) -> Option<PathBuf> {
        let chosen = self.ask_for_file(&SCENE_FILES, |dialog| {
            dialog.set_file_name("scene.json").save_file()
        })?;
        let path = with_ending(&chosen);
        // The system only asked about replacing the name that was typed.
        if path != chosen && path.exists() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let text = format!(
                "{name} already exists, so nothing was saved. To replace it, choose it with its \
                 full name."
            );
            self.fail(text);
            return None;
        }
        Some(path)
    }

    /// The radius of a ball around an object.
    fn size_of(&self, object: &Object) -> f32 {
        let corners = self.library.corners(object);
        corners
            .map(|corner| (corner * object.scale).length())
            .into_iter()
            .fold(0.1, f32::max)
    }

    fn look_at(&mut self, center: Vec3, size: f32) {
        self.distance = size * 2.6;
        self.camera.position = center - self.camera.forward() * self.distance;
    }

    pub fn set_viewport(&mut self, rect: Rect) {
        self.viewport = Viewport {
            rect,
            camera: self.camera,
        };
    }

    /// Turns around, moves along or goes closer to what is in the middle.
    pub fn orbit(&mut self, moved: egui::Vec2) {
        self.camera
            .orbit(moved.x * 3.0, moved.y * 3.0, self.distance);
        self.view = View::Perspective;
    }

    pub fn pan(&mut self, moved: egui::Vec2) {
        let center = self.camera.position + self.camera.forward() * self.distance;
        let size = self.viewport.point_size(center);
        let [right, up] = self.camera.sides();
        self.camera.position += (up * moved.y - right * moved.x) * size;
    }

    pub fn zoom(&mut self, factor: f32) {
        let center = self.camera.position + self.camera.forward() * self.distance;
        self.distance = (self.distance / factor).clamp(0.2, 500.0);
        self.camera.position = center - self.camera.forward() * self.distance;
    }

    /// The object at a point in the window that is closest to the camera.
    pub fn pick(&self, point: Pos2) -> Option<usize> {
        self.hit(point).map(|(index, _)| index)
    }

    /// Also how far away it is, in lengths of the viewport's ray.
    fn hit(&self, point: Pos2) -> Option<(usize, f32)> {
        if self.example.is_some() {
            return None;
        }
        let direction = self.viewport.ray(point);
        let objects = self.document.objects.iter().enumerate();
        let hits = objects.filter(|(_, object)| !object.hidden);
        let hits = hits.filter_map(|(index, object)| {
            let inverse = self.shown(object).transform_at(self.time).inverse();
            let from = inverse.transform_point3(self.camera.position);
            let along = inverse.transform_vector3(direction);
            hit_box(from, along, self.library.corners(object))?;
            Some((index, self.library.hit(object, from, along)?))
        });
        hits.min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The line around the selected object, as seen in the window. `None` if a part of it is
    /// behind the camera.
    pub fn outline(&self) -> Option<Vec<Pos2>> {
        let object = self.selected_object().filter(|object| !object.hidden)?;
        let transform = self.shown(object).transform_at(self.time);
        let points = self.library.outer_points(object).iter();
        let points: Option<Vec<_>> = points
            .map(|&point| self.viewport.project(transform.transform_point3(point)))
            .collect();
        Some(around(points?))
    }

    /// The corners of the box around the selected object, each with the index of its corner.
    pub fn selected_box(&self) -> Option<[Vec3; 8]> {
        let object = self.selected_object().filter(|object| !object.hidden)?;
        let corners = self.library.corners(object);
        let transform = self.shown(object).transform_at(self.time);
        Some(std::array::from_fn(|index| {
            let side = |axis: usize| corners[index >> axis & 1][axis];
            transform.transform_point3(Vec3::new(side(0), side(1), side(2)))
        }))
    }

    /// The directions that the handles of the selected object point in. Its size changes along its
    /// own sides.
    fn handle_axes(&self, object: &Object) -> [Vec3; 3] {
        match self.tool {
            Tool::Scale => Vec3::AXES.map(|axis| object.turn() * axis),
            _ => Vec3::AXES,
        }
    }

    /// The selected object, if the tool has handles for it.
    fn handled(&self) -> Option<Object> {
        let object = self.selected_object().filter(|object| !object.hidden)?;
        (self.tool != Tool::Select && self.can_edit()).then(|| self.shown(object))
    }

    /// The middle and the end of each arrow of the selected object, always as long in the window.
    pub fn arrows(&self) -> Option<(Vec3, [Vec3; 3])> {
        let object = self.handled().filter(|_| self.tool != Tool::Rotate)?;
        let length = ARROW * self.viewport.point_size(object.position);
        let axes = self.handle_axes(&object);
        let ends = axes.map(|axis| object.position + axis * length);
        Some((object.position, ends))
    }

    /// The ring around an axis of the selected object, if the tool turns it. Going along it turns
    /// the object in the same direction.
    pub fn ring(&self, axis: usize) -> Option<Vec<Pos2>> {
        let object = self.handled().filter(|_| self.tool == Tool::Rotate)?;
        let radius = RING * self.viewport.point_size(object.position);
        let [first, second] = [1, 2].map(|next| Vec3::AXES[(axis + next) % 3] * radius);
        (0..RING_POINTS)
            .map(|step| {
                let (sin, cos) = (step as f32 / RING_POINTS as f32 * TAU).sin_cos();
                let place = object.position + first * cos + second * sin;
                self.viewport.project(place)
            })
            .collect()
    }

    /// The handle at a point in the window.
    pub fn handle_at(&self, point: Pos2) -> Option<Handle> {
        let Some((center, ends)) = self.arrows() else {
            let rings = (0..3).filter_map(|axis| Some((axis, self.ring(axis)?)));
            let near = rings.map(|(axis, ring)| {
                let distances = ring.iter().map(|place| place.distance(point));
                (axis, distances.fold(f32::INFINITY, f32::min))
            });
            let nearest = near.min_by(|a, b| a.1.total_cmp(&b.1))?;
            return (nearest.1 < 8.0).then_some(Handle::Axis(nearest.0));
        };
        if self.viewport.project(center)?.distance(point) < 9.0 {
            return Some(Handle::Middle);
        }
        let near = ends.iter().map(|&end| {
            let line = self.viewport.line(center, end);
            line.map_or(f32::INFINITY, |[from, to]| {
                let along = to - from;
                let part = (point - from).dot(along) / along.length_sq().max(1.0);
                point.distance(from + along * part.clamp(0.0, 1.1))
            })
        });
        let nearest = near.enumerate().min_by(|a, b| a.1.total_cmp(&b.1))?;
        (nearest.1 < 9.0).then_some(Handle::Axis(nearest.0))
    }

    pub fn start_drag(&mut self, handle: Handle, start: Pos2) {
        self.pause();
        let (Some(index), Some(before)) = (self.selected, self.handled()) else {
            return;
        };
        let along_ring = match handle {
            Handle::Axis(axis) => self.ring(axis).map_or(Vec2::ZERO, |ring| {
                let near = |a: &usize, b: &usize| {
                    ring[*a]
                        .distance(start)
                        .total_cmp(&ring[*b].distance(start))
                };
                let nearest = (0..RING_POINTS).min_by(near).unwrap_or(0);
                let next = ring[(nearest + 1) % RING_POINTS];
                let last = ring[(nearest + RING_POINTS - 1) % RING_POINTS];
                (next - last) / (2.0 * TAU / RING_POINTS as f32)
            }),
            Handle::Middle => Vec2::ZERO,
        };
        self.drag = Some(Drag {
            handle,
            tool: self.tool,
            index,
            before,
            original: self.document.objects[index].clone(),
            start,
            along_ring,
        });
    }

    /// Lets the held object follow the mouse.
    pub fn drag_to(&mut self, pointer: Pos2, snap: bool) {
        if let Some(drag) = &self.drag {
            let mut object = drag.apply(&self.viewport, pointer - drag.start, snap);
            let (index, turns) = (drag.index, drag.tool == Tool::Rotate);
            let known = &self.document.objects[index];
            if turns && self.previewed_clip().is_some() {
                object.rotation = nearest_angles(object.rotation, self.shown(known).rotation);
            }
            object.tracks.clone_from(&known.tracks);
            self.change(index, object);
        }
    }

    /// Lets go of the held object, or puts it back.
    pub fn end_drag(&mut self, keep: bool) {
        if let Some(drag) = self.drag.take()
            && !keep
        {
            self.document.objects[drag.index] = drag.original;
        }
    }

    /// The keys that work whenever nobody is typing.
    pub fn shortcuts(&mut self, input: &egui::InputState) {
        for event in &input.events {
            let egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            if *key == Key::Escape {
                if self.drag.is_some() {
                    self.end_drag(false);
                } else if self.timeline.is_dragging() {
                    self.end_key_drag(false);
                } else if self.timeline.has_selected_keys() {
                    self.timeline.select_nothing();
                } else if self.play != Play::Stopped {
                    self.commands.push(Command::Stop);
                } else {
                    self.commands.push(Command::Select(None));
                }
            } else if let Some(command) = shortcut(*key, *modifiers) {
                self.commands.push(command);
            } else if modifiers.is_none() && self.can_edit() && self.drag.is_none() {
                match key {
                    Key::Q => self.tool = Tool::Select,
                    Key::W => self.tool = Tool::Move,
                    Key::E => self.tool = Tool::Rotate,
                    Key::R => self.tool = Tool::Scale,
                    Key::H => self
                        .commands
                        .extend(self.selected.map(Command::ToggleHidden)),
                    Key::K => self.commands.push(Command::Animate(Action::AddKeys)),
                    _ if self.previewed_clip().is_some() => {
                        let action = match key {
                            Key::Space => Action::Preview,
                            Key::ArrowRight => Action::Forward,
                            Key::ArrowLeft => Action::Back,
                            Key::Period => Action::NextKey,
                            Key::Comma => Action::PreviousKey,
                            _ => continue,
                        };
                        self.commands.push(Command::Animate(action));
                    }
                    _ => {}
                }
            }
        }
    }
}

/// What can be chosen in the system's window: the name, and the endings of the files.
const SCENE_FILES: (&str, &[&str]) = ("Maximus scene", &["json"]);
const MODEL_FILES: (&str, &[&str]) = ("glTF model", &["gltf", "glb"]);
const SOUND_FILES: (&str, &[&str]) = ("Sound", sound::ENDINGS);

/// Not every system adds the ending to a name typed without it, and then the scene would not be
/// listed when opening one.
fn with_ending(path: &Path) -> PathBuf {
    let has_ending = path
        .extension()
        .is_some_and(|ending| ending.eq_ignore_ascii_case("json"));
    let mut path = path.as_os_str().to_owned();
    if !has_ending {
        path.push(".json");
    }
    path.into()
}

/// What a key does. The menus show these too.
fn shortcut(key: Key, modifiers: Modifiers) -> Option<Command> {
    let command = modifiers.command || modifiers.ctrl;
    if modifiers.alt {
        return None;
    }
    Some(match (command, modifiers.shift, key) {
        (true, false, Key::N) => Command::New,
        (true, false, Key::O) => Command::Open,
        (true, false, Key::S) => Command::Save,
        (true, true, Key::S) => Command::SaveAs,
        (true, false, Key::Comma) => Command::ShowSettings(Page::Render),
        (true, false, Key::Q) => Command::Quit,
        (true, false, Key::Z) => Command::Undo,
        (true, true, Key::Z) => Command::Redo,
        (true, false, Key::D) => Command::Duplicate,
        (_, false, Key::Delete | Key::Backspace) => Command::Delete,
        (false, false, Key::F2) => Command::Rename,
        (false, false, Key::F) => Command::Focus,
        (false, false, Key::F5) => Command::Play,
        (false, true, Key::F5) => Command::PlayFullWindow,
        (false, false, Key::F11) => Command::ToggleFullscreen,
        _ => return None,
    })
}

/// The smallest line around points that has no dents, from "Another efficient algorithm for convex
/// hulls in two dimensions" (Andrew, 1979).
fn around(mut points: Vec<Pos2>) -> Vec<Pos2> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let half = |points: &mut dyn Iterator<Item = &Pos2>| {
        let mut line: Vec<Pos2> = Vec::new();
        for &point in points {
            while let [.., a, b] = line[..] {
                let (ab, ap) = (b - a, point - a);
                if ab.x * ap.y - ab.y * ap.x > 0.0 {
                    break;
                }
                line.pop();
            }
            line.push(point);
        }
        // The other half starts with it.
        line.pop();
        line
    };
    let mut line = half(&mut points.iter());
    line.extend(half(&mut points.iter().rev()));
    line
}

/// The nearest place on a grid.
fn snapped(place: Vec3, step: f32) -> Vec3 {
    (place / step).round() * step
}

/// How far a ray goes until it is in a box, in lengths of `along`.
fn hit_box(from: Vec3, along: Vec3, [low, high]: [Vec3; 2]) -> Option<f32> {
    let (a, b) = ((low - from) / along, (high - from) / along);
    let (enter, leave) = (a.min(b).max_element(), a.max(b).min_element());
    (enter <= leave && leave > 0.0).then_some(enter.max(0.0))
}

impl Drag {
    fn apply(&self, viewport: &Viewport, moved: Vec2, snap: bool) -> Object {
        let mut object = self.before.clone();
        let axis = match self.handle {
            Handle::Axis(index) => Some(index),
            Handle::Middle => None,
        };
        // How far the mouse went along an axis, in lengths of its arrow.
        let part = |axis: Vec3| {
            let length = ARROW * viewport.point_size(self.before.position);
            let ends =
                [Vec3::ZERO, axis * length].map(|end| viewport.project(self.before.position + end));
            let along = match ends {
                [Some(from), Some(to)] => to - from,
                _ => Vec2::ZERO,
            };
            // An axis towards the camera is too short to follow.
            (moved.dot(along) / along.length_sq().max(200.0), length)
        };
        match self.tool {
            Tool::Select => {}
            Tool::Move => {
                let offset = match axis {
                    Some(index) => {
                        let (part, length) = part(Vec3::AXES[index]);
                        Vec3::AXES[index] * part * length
                    }
                    None => {
                        let [right, up] = viewport.camera.sides();
                        (right * moved.x - up * moved.y) * viewport.point_size(object.position)
                    }
                };
                object.position += offset;
                if snap {
                    let on_grid = snapped(object.position, STEPS[0]);
                    match axis {
                        Some(index) => object.position[index] = on_grid[index],
                        None => object.position = on_grid,
                    }
                }
            }
            Tool::Rotate => {
                let axis = Vec3::AXES[axis.unwrap_or(1)];
                let angle = moved.dot(self.along_ring) / self.along_ring.length_sq().max(1.0);
                let step = STEPS[1].to_radians();
                let angle = if snap {
                    (angle / step).round() * step
                } else {
                    angle
                };
                object.set_turn(Quat::from_axis_angle(axis, angle) * self.before.turn());
            }
            Tool::Scale => {
                match axis {
                    Some(index) => {
                        let (part, _) = part(self.before.turn() * Vec3::AXES[index]);
                        object.scale[index] *= 1.0 + part;
                    }
                    None => object.scale *= 1.0 + (moved.x - moved.y) / 100.0,
                }
                if snap {
                    let on_grid = snapped(object.scale, STEPS[2]).max(Vec3::splat(STEPS[2]));
                    match axis {
                        Some(index) => object.scale[index] = on_grid[index],
                        None => object.scale = on_grid,
                    }
                }
                object.scale = object.scale.clamp(Vec3::splat(0.001), Vec3::splat(1e4));
            }
        }
        object
    }
}

/// The world's directions as seen by the camera, for the small axes in the corner.
pub fn axes_in_view(camera: &Camera) -> [Vec3; 3] {
    let view: Mat4 = camera.view();
    Vec3::AXES.map(|axis| view.transform_vector3(axis))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Editor {
        let mut editor = Editor::new(None, None);
        let rect = Rect::from_min_size(pos2(100.0, 50.0), egui::vec2(800.0, 600.0));
        editor.set_viewport(rect);
        editor
    }

    fn run(editor: &mut Editor, command: Command) {
        editor.commands.push(command);
        editor.run_commands();
        editor.finish_frame(false);
    }

    #[test]
    fn every_edit_can_be_undone_and_redone() {
        let mut editor = editor();
        let start = editor.document.clone();
        run(&mut editor, Command::Add(Shape::Tree, None));
        run(&mut editor, Command::Delete);
        assert_eq!(editor.document, start);
        run(&mut editor, Command::Undo);
        assert_eq!(editor.document.objects.last().unwrap().name, "Tree");
        run(&mut editor, Command::Undo);
        assert!(editor.document == start && !editor.can_undo() && !editor.is_unsaved());
        run(&mut editor, Command::Redo);
        assert_eq!(editor.document.objects.len(), start.objects.len() + 1);
    }

    #[test]
    fn a_game_plays_in_real_time_and_pauses_for_path_tracing() {
        let mut editor = editor();
        editor.set_mode(Mode::PathTraced);
        assert_eq!(editor.mode(), Mode::Realtime, "it can't trace rays");
        editor.can_path_trace = true;
        for before in Mode::ALL {
            editor.set_mode(before);
            for command in [Command::Play, Command::PlayFullWindow] {
                run(&mut editor, command);
                assert_eq!(
                    (editor.play, editor.mode()),
                    (Play::Playing, Mode::Realtime)
                );
                run(&mut editor, Command::Pause);
                assert_eq!((editor.play, editor.mode()), (Play::Paused, Mode::Realtime));
                run(&mut editor, Command::Pause);
                editor.set_mode(Mode::PathTraced);
                assert_eq!(
                    (editor.play, editor.mode()),
                    (Play::Paused, Mode::PathTraced)
                );
                // The next moment is path traced too.
                run(&mut editor, Command::Step);
                assert_eq!(
                    (editor.play, editor.mode()),
                    (Play::Paused, Mode::PathTraced)
                );
                run(&mut editor, Command::Pause);
                assert_eq!(
                    (editor.play, editor.mode()),
                    (Play::Playing, Mode::Realtime)
                );
                editor.set_mode(Mode::PathTraced);
                run(&mut editor, Command::Stop);
                assert_eq!((editor.play, editor.mode()), (Play::Stopped, before));
            }
        }
        // M in the full window.
        run(&mut editor, Command::PlayFullWindow);
        for now in [
            (Play::Paused, Mode::PathTraced),
            (Play::Playing, Mode::Realtime),
        ] {
            editor.switch_mode();
            assert_eq!((editor.play, editor.mode()), now);
            assert!(editor.full_window && editor.flying);
        }
    }

    #[test]
    fn the_editor_has_bounced_light() {
        let mut editor = editor();
        let chosen = editor.settings;
        for command in [Command::Play, Command::Pause, Command::Stop] {
            assert!(editor.drawn_settings().has("probes"));
            run(&mut editor, command);
        }
        assert!(editor.drawn_settings().has("probes"));
        assert_eq!(editor.settings, chosen, "it is not remembered");
        editor.settings.switch("screengi", true);
        assert!(!editor.drawn_settings().has("probes"));
        // Somebody who chose probes too can still go over to the other kind.
        editor.settings.switch("probes", true);
        assert!(!editor.is_needed("probes"));
        editor.settings.switch("screengi", false);
        assert!(editor.is_needed("probes") && !editor.is_needed("gtao"));
    }

    #[test]
    fn an_object_can_be_deleted_while_it_is_held() {
        let mut editor = editor();
        editor.selected = Some(editor.document.objects.len() - 1);
        editor.start_drag(Handle::Middle, Pos2::ZERO);
        run(&mut editor, Command::Delete);
        let left = editor.document.clone();
        editor.drag_to(pos2(50.0, 0.0), false);
        editor.end_drag(false);
        assert_eq!(editor.document, left);
    }

    #[test]
    fn the_scene_is_only_made_again_after_a_change() {
        let mut editor = editor();
        editor.take_changed_scene();
        let before = editor.document.objects[1].position;
        editor.document.objects[1].position.x += 1.0;
        editor.finish_frame(true);
        assert!(editor.take_changed_scene().is_some());
        // Still holding the mouse, but not moving it.
        editor.finish_frame(true);
        assert!(editor.take_changed_scene().is_none());
        // Back to where it was, without letting go.
        editor.document.objects[1].position = before;
        editor.finish_frame(true);
        assert!(editor.take_changed_scene().is_some());
    }

    /// Pulls a handle of the cube, from where it is in the window.
    fn pull(editor: &mut Editor, tool: Tool, handle: Handle, by: Vec2, snap: bool) -> Object {
        editor.selected = Some(1);
        editor.tool = tool;
        let from = match (handle, editor.arrows()) {
            (Handle::Axis(axis), Some((_, ends))) => editor.viewport.project(ends[axis]).unwrap(),
            (Handle::Axis(axis), None) => editor.ring(axis).unwrap()[3],
            (Handle::Middle, _) => {
                let place = editor.document.objects[1].position;
                editor.viewport.project(place).unwrap()
            }
        };
        assert_eq!(editor.handle_at(from), Some(handle));
        editor.start_drag(handle, from);
        editor.drag_to(from + by, snap);
        editor.finish_frame(true);
        editor.document.objects[1].clone()
    }

    #[test]
    fn handles_change_only_their_axis() {
        let mut editor = editor();
        let before = editor.document.objects[1].clone();
        let up = egui::vec2(0.0, -60.0);
        let moved = pull(&mut editor, Tool::Move, Handle::Axis(1), up, true);
        assert!(moved.position.y > before.position.y);
        assert_eq!(moved.position.y % STEPS[0], 0.0);
        assert_eq!((moved.position.x, moved.position.z), (0.0, 0.0));
        // Escape puts it back.
        editor.end_drag(false);
        assert_eq!(editor.document.objects[1], before);

        let scaled = pull(&mut editor, Tool::Scale, Handle::Axis(1), up, false);
        assert!(scaled.scale.y > 1.0 && scaled.scale.x == 1.0);
        editor.end_drag(false);
        let larger = pull(&mut editor, Tool::Scale, Handle::Middle, up, false);
        assert!(larger.scale.x > 1.0 && larger.scale.x == larger.scale.y);
        editor.end_drag(false);

        let turned = pull(
            &mut editor,
            Tool::Rotate,
            Handle::Axis(1),
            egui::vec2(60.0, 0.0),
            true,
        );
        let steps = turned.rotation.y / STEPS[1];
        assert!(
            steps > 0.5 && (steps - steps.round()).abs() < 1e-3 && turned.rotation.x.abs() < 1e-3
        );
        editor.end_drag(true);
        editor.finish_frame(false);
        assert!(editor.can_undo());
    }

    #[test]
    fn stopping_puts_everything_back() {
        let mut editor = editor();
        let (camera, document) = (editor.camera, editor.document.clone());
        run(&mut editor, Command::Play);
        editor.time = 3.0;
        editor.orbit(egui::vec2(40.0, 10.0));
        run(&mut editor, Command::Delete);
        run(&mut editor, Command::Step);
        assert!(editor.play == Play::Paused && editor.time > 3.0);
        run(&mut editor, Command::Stop);
        assert!(editor.camera == camera && editor.document == document && editor.time == 0.0);
    }

    #[test]
    fn a_new_object_stands_where_it_was_dropped() {
        let mut editor = editor();
        let place = Vec3::new(-2.0, 0.0, 1.0);
        let point = editor.viewport.project(place).unwrap();
        run(&mut editor, Command::Add(Shape::Cube, Some(point)));
        let cube = editor.document.objects.last().unwrap();
        assert!((cube.position - place - Vec3::Y * 0.5).length() < 1e-3);
    }

    #[test]
    fn an_imported_model_stands_on_the_floor() {
        let path = crate::model::tests::write_square("import", [0, 1, 2, 0, 2, 3]);
        let mut editor = editor();
        let before = editor.document.objects.len();
        editor.show_start = true;
        run(&mut editor, Command::ImportFile(path.clone()));
        assert!(!editor.show_start);
        run(&mut editor, Command::ImportFile("nothing.glb".into()));
        assert!(editor.alert.is_some());
        assert_eq!(editor.document.objects.len(), before + 1);
        let object = editor.selected_object().unwrap();
        let low = editor.library.corners(object)[0].y;
        assert!(object.position.y + low >= 0.0);
        run(&mut editor, Command::Undo);
        assert_eq!(editor.document.objects.len(), before);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn an_object_is_heard_where_it_is_while_the_scene_plays() {
        let file = crate::sound::tests::write_tone("object.wav", 0.1);
        let mut editor = editor();
        editor.give_sound(&file);
        editor.finish_frame(false);
        assert!(editor.can_undo() && editor.alert.is_none());
        let cube = &mut editor.document.objects[1];
        (cube.circle, cube.circling) = ([3.0, 3.0], 90.0);
        assert!(editor.sounds().is_empty());
        run(&mut editor, Command::Play);
        let start = editor.sounds()[0].place;
        editor.advance(1.0);
        let heard = editor.sounds();
        assert_eq!((heard.len(), heard[0].file), (1, file.as_path()));
        assert!(heard[0].place.distance(start) > 2.0);
        run(&mut editor, Command::Stop);
        assert!(editor.sounds().is_empty());

        editor.document.objects[1].hidden = true;
        run(&mut editor, Command::Play);
        assert!(editor.sounds().is_empty());
        run(&mut editor, Command::Stop);
        let before = editor.document.clone();
        editor.give_sound(Path::new("nothing.wav"));
        assert!(editor.alert.is_some() && editor.document == before);
        // An example is shown instead of the scene that was open.
        editor.document.objects[1].hidden = false;
        run(&mut editor, Command::OpenExample("demo"));
        editor.answer(false);
        run(&mut editor, Command::Play);
        assert!(editor.example.is_some() && editor.sounds().is_empty());
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_click_selects_what_is_in_front() {
        let editor = editor();
        let cube = editor.document.objects[1].position;
        let point = editor.viewport.project(cube).unwrap();
        assert_eq!(editor.pick(point), Some(1));
        assert_eq!(editor.pick(pos2(110.0, 60.0)), None);
    }

    #[test]
    fn a_copy_of_an_example_can_be_edited() {
        let mut editor = editor();
        run(&mut editor, Command::OpenExample("demo"));
        run(&mut editor, Command::Delete);
        assert!(!editor.can_edit() && !editor.is_unsaved());
        let camera = editor.camera;
        run(&mut editor, Command::EditCopy);
        assert!(editor.can_edit() && editor.is_unsaved() && !editor.can_undo());
        assert!(editor.camera == camera && editor.name() == "Untitled");
        let copy = editor.document.clone();
        editor.selected = Some(0);
        run(&mut editor, Command::Delete);
        run(&mut editor, Command::Undo);
        assert_eq!(editor.document, copy);
        run(&mut editor, Command::New);
        assert_eq!(editor.waiting, Some(Command::New));
    }

    #[test]
    fn a_new_object_can_stand_in_grass() {
        let mut editor = editor();
        run(&mut editor, Command::OpenExample("outdoor"));
        run(&mut editor, Command::EditCopy);
        let center = editor.camera.position + editor.camera.forward() * editor.distance;
        run(&mut editor, Command::Add(Shape::Cube, None));
        let cube = editor.document.objects.last().unwrap();
        assert!((cube.position - center).with_y(0.0).length() < 5.0);
        // But two tufts are never in the same place.
        for _ in 0..2 {
            run(&mut editor, Command::Add(Shape::Grass, None));
        }
        let [.., first, second] = &editor.document.objects[..] else {
            panic!("two were added")
        };
        assert!(first.position.distance(second.position) > 1.0);
    }

    #[test]
    fn a_saved_scene_always_has_its_ending() {
        let cases = [
            ("/a/first", "/a/first.json"),
            ("/a/first.json", "/a/first.json"),
            ("/a/FIRST.JSON", "/a/FIRST.JSON"),
            ("/a/level 1.5", "/a/level 1.5.json"),
        ];
        for (typed, saved) in cases {
            assert_eq!(with_ending(Path::new(typed)), Path::new(saved));
        }
    }

    #[test]
    fn unsaved_changes_are_asked_about() {
        let mut editor = editor();
        run(&mut editor, Command::Add(Shape::Cube, None));
        run(&mut editor, Command::New);
        assert_eq!(editor.waiting, Some(Command::New));
        editor.answer(false);
        assert_eq!(editor.document, Document::default());
    }
}
