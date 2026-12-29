//! What the editor does: commands, undo, selecting, and moving things in the viewport.
//!
//! The layout and the keys follow Blender, except that y is up. editor_ui.rs draws it.

use std::path::{Path, PathBuf};

use egui::{Event, Key, Modifiers, Pos2, Rect, pos2};
use glam::{Mat4, Quat, Vec3, Vec4Swizzles};

use crate::{
    camera::{Camera, NEAR},
    document::{Document, Library, Object, Shape},
    scene::Scene,
    scenes,
    settings::Settings,
};

/// Everything that a menu, a button or a key can do.
#[derive(Clone, PartialEq, Debug)]
pub enum Command {
    New,
    Open,
    OpenFile(PathBuf),
    OpenExample(&'static str),
    Save,
    SaveAs,
    Quit,
    Undo,
    Redo,
    Add(Shape),
    Duplicate,
    Delete,
    Select(Option<usize>),
    Hide,
    ShowAll,
    ClearLocation,
    ClearRotation,
    ClearScale,
    Transform(Change),
    FrameSelected,
    FrameAll,
    /// Looks at the scene from this side.
    LookFrom(Vec3),
    TogglePlay,
    Rewind,
    Walk,
    PlayGame,
    ToggleFullscreen,
}

/// What only the window can do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Request {
    Quit,
    ToggleFullscreen,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Move,
    Rotate,
    Scale,
}

/// What dragging in the viewport does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Change(Change),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Object,
    Material,
    World,
    Render,
}

/// An object that follows the mouse until a click.
pub struct Transform {
    pub change: Change,
    /// Only along or around x, y or z.
    pub axis: Option<usize>,
    index: usize,
    before: Object,
    start: Pos2,
    /// A distance, angle or factor typed instead of using the mouse.
    pub typed: String,
    /// Ends when the mouse button is let go, instead of with a click.
    dragged: bool,
}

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
    /// The name of an example. These are written in code, so they can only be looked at.
    pub example: Option<&'static str>,
    /// The document at the last step that can be undone.
    last: Document,
    /// The document that the last scene was made from.
    sent: Document,
    undo: Vec<Document>,
    redo: Vec<Document>,
    pub selected: Option<usize>,
    pub library: Library,
    pub settings: Settings,
    /// Follows light through the scene instead of using the techniques. Slow, but it shows light
    /// that bounces.
    pub path_tracing: bool,
    pub can_path_trace: bool,
    /// The samples in the path-traced picture, and how many it will get.
    pub path_samples: Option<(u32, u32)>,
    pub camera: Camera,
    /// From the camera to the point it turns around.
    distance: f32,
    pub viewport: Viewport,
    pub tool: Tool,
    pub tab: Tab,
    pub transform: Option<Transform>,
    pub playing: bool,
    /// Flying through the scene with the mouse and W A S D.
    pub walking: bool,
    /// Showing only the scene, as a player would see it.
    pub in_game: bool,
    camera_before_game: Option<Camera>,
    pub time: f32,
    pub show_toolbar: bool,
    pub show_sidebar: bool,
    pub show_timeline: bool,
    pub show_shortcuts: bool,
    pub show_about: bool,
    /// Where the Add menu was opened with Shift+A.
    pub add_menu: Option<Pos2>,
    /// What to do after asking about unsaved changes.
    pub waiting: Option<Command>,
    pub message: Option<String>,
    pub commands: Vec<Command>,
    /// The scene has to be sent to the graphics card again.
    changed: bool,
    pub triangles: usize,
}

impl Editor {
    pub fn new(settings: Settings) -> Self {
        let document = Document::default();
        let library = Library::new();
        let camera = (library.scene(&document).path)(0.0);
        Self {
            saved: document.clone(),
            last: document.clone(),
            sent: document.clone(),
            document,
            path: None,
            example: None,
            undo: Vec::new(),
            redo: Vec::new(),
            selected: Some(1),
            library,
            settings,
            path_tracing: false,
            can_path_trace: false,
            path_samples: None,
            camera,
            distance: camera.position.length(),
            viewport: Viewport {
                rect: Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0)),
                camera,
            },
            tool: Tool::Select,
            tab: Tab::Object,
            transform: None,
            playing: false,
            walking: false,
            in_game: false,
            camera_before_game: None,
            time: 0.0,
            show_toolbar: true,
            show_sidebar: true,
            show_timeline: true,
            show_shortcuts: false,
            show_about: false,
            add_menu: None,
            waiting: None,
            message: None,
            commands: Vec::new(),
            changed: false,
            triangles: 0,
        }
    }

    pub fn title(&self) -> String {
        let name = match (self.example, &self.path) {
            (Some(name), _) => format!("{name} (example)"),
            (None, Some(path)) => path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
            (None, None) => "Untitled".into(),
        };
        let mark = if self.is_unsaved() { "*" } else { "" };
        format!("{name}{mark} - Maximus")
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

    pub fn scene(&self) -> Scene {
        self.example
            .and_then(scenes::by_name)
            .unwrap_or_else(|| self.library.scene(&self.document))
    }

    /// The scene, if it is not the one that was asked for last.
    pub fn take_changed_scene(&mut self) -> Option<Scene> {
        std::mem::take(&mut self.changed).then(|| {
            self.sent = self.document.clone();
            self.scene()
        })
    }

    /// Call after every frame. Whatever changed since the last step becomes a new one, unless
    /// the change is still going on.
    pub fn finish_frame(&mut self, busy: bool) {
        if self.example.is_some() {
            return;
        }
        self.changed |= self.document != self.sent;
        if self.document == self.last {
            return;
        }
        if !busy && self.transform.is_none() {
            let before = std::mem::replace(&mut self.last, self.document.clone());
            self.undo.push(before);
            // Enough steps to go back, without ever filling the memory.
            if self.undo.len() > 200 {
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
                | Command::Quit
        );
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
            Command::New => self.show_document(Document::default(), None),
            Command::Open => {
                if let Some(path) = file_dialog().pick_file() {
                    self.open(&path);
                }
            }
            Command::OpenFile(path) => self.open(&path),
            Command::OpenExample(name) => {
                self.example = Some(name);
                self.selected = None;
                self.reset_view();
            }
            Command::Save => {
                self.save(false);
            }
            Command::SaveAs => {
                self.save(true);
            }
            Command::Quit => return Some(Request::Quit),
            Command::ToggleFullscreen => return Some(Request::ToggleFullscreen),
            Command::FrameSelected => {
                if let Some(object) = self.selected_object() {
                    let size = self.size_of(object);
                    self.look_at(object.position, size);
                }
            }
            Command::FrameAll => {
                if self.example.is_some() {
                    self.reset_view();
                } else {
                    // Without the ground, which is usually much larger than what stands on it.
                    let objects = || {
                        let objects = self.document.objects.iter();
                        objects.filter(|object| object.shape != Shape::Plane)
                    };
                    let count = objects().count().max(1) as f32;
                    let center = objects().map(|object| object.position).sum::<Vec3>() / count;
                    let reach =
                        |object: &Object| object.position.distance(center) + self.size_of(object);
                    let size = objects().map(reach).fold(1.0, f32::max);
                    self.look_at(center, size);
                }
            }
            Command::LookFrom(side) => {
                let center = self.camera.position + self.camera.forward() * self.distance;
                // Exactly from above there is no "up" in the picture.
                let side = (side + Vec3::Z * 1e-3).normalize();
                self.camera = Camera::new(center + side * self.distance, center);
            }
            Command::TogglePlay => self.playing = !self.playing,
            Command::Rewind => self.time = 0.0,
            Command::Walk => self.walking = true,
            Command::PlayGame => {
                self.camera_before_game = Some(self.camera);
                self.in_game = true;
                self.walking = true;
                self.playing = true;
                self.time = 0.0;
            }
            Command::Select(index) => self.selected = index,
            _ if self.example.is_some() => {
                self.message = Some(
                    "Examples are written in code and can't be edited. Use File > New to make \
                     a scene of your own."
                        .into(),
                );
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
            Command::Add(shape) => {
                let mut object = Object::new(shape);
                if shape == Shape::Lamp {
                    object.position.y = 2.0;
                } else {
                    // Standing on the ground.
                    let [low, _] = self.library.corners(shape);
                    object.position.y = (-low.y * object.scale.y).max(0.0);
                }
                self.add(object);
            }
            Command::Duplicate => {
                if let Some(object) = self.selected_object().cloned() {
                    self.add(object);
                    self.start_transform(Change::Move, None, false);
                }
            }
            Command::ShowAll => {
                for object in &mut self.document.objects {
                    object.hidden = false;
                }
            }
            Command::Transform(change) => self.start_transform(change, None, false),
            Command::Delete
            | Command::Hide
            | Command::ClearLocation
            | Command::ClearRotation
            | Command::ClearScale => self.change_selected(&command),
        }
        None
    }

    fn change_selected(&mut self, command: &Command) {
        let Some(index) = self.selected else { return };
        let Some(object) = self.document.objects.get_mut(index) else {
            return;
        };
        match command {
            Command::Delete => {
                self.document.objects.remove(index);
                self.selected = None;
            }
            Command::Hide => object.hidden = true,
            Command::ClearLocation => object.position = Vec3::ZERO,
            Command::ClearRotation => object.rotation = Vec3::ZERO,
            Command::ClearScale => object.scale = Vec3::ONE,
            _ => {}
        }
    }

    fn add(&mut self, mut object: Object) {
        object.name = self.document.free_name(&object.name);
        self.document.objects.push(object);
        self.selected = Some(self.document.objects.len() - 1);
    }

    fn go_to(&mut self, document: Document) {
        self.document = document;
        self.last = self.document.clone();
        self.transform = None;
        self.selected = self
            .selected
            .filter(|index| *index < self.document.objects.len());
        self.changed = true;
    }

    fn show_document(&mut self, document: Document, path: Option<PathBuf>) {
        self.example = None;
        self.saved = document.clone();
        self.path = path;
        self.undo.clear();
        self.redo.clear();
        self.go_to(document);
        self.selected = None;
        self.reset_view();
    }

    /// Starts to look at a scene that was just opened.
    fn reset_view(&mut self) {
        let start = if self.example.is_some() { 0.9 } else { 0.0 };
        self.camera = (self.scene().path)(start);
        self.distance = self.camera.position.length().clamp(2.0, 12.0);
        self.time = 0.0;
        self.playing = false;
        self.changed = true;
    }

    fn open(&mut self, path: &Path) {
        match Document::open(path) {
            Ok(document) => self.show_document(document, Some(path.into())),
            Err(error) => self.message = Some(error),
        }
    }

    /// Returns false if nothing was saved.
    fn save(&mut self, elsewhere: bool) -> bool {
        if self.example.is_some() {
            return false;
        }
        let path = match &self.path {
            Some(path) if !elsewhere => Some(path.clone()),
            _ => file_dialog().set_file_name("scene.json").save_file(),
        };
        let Some(path) = path else { return false };
        match self.document.save(&path) {
            Ok(()) => {
                self.saved = self.document.clone();
                self.path = Some(path);
                true
            }
            Err(error) => {
                self.message = Some(error);
                false
            }
        }
    }

    /// The radius of a ball around an object.
    fn size_of(&self, object: &Object) -> f32 {
        let corners = self.library.corners(object.shape);
        corners
            .map(|corner| (corner * object.scale).length())
            .into_iter()
            .fold(0.1, f32::max)
    }

    fn look_at(&mut self, center: Vec3, size: f32) {
        self.distance = size * 2.6;
        self.camera.position = center - self.camera.forward() * self.distance;
    }

    /// Ends walking, and the game if there is one.
    pub fn stop_walking(&mut self) {
        self.walking = false;
        if std::mem::take(&mut self.in_game) {
            self.playing = false;
            self.time = 0.0;
        }
        if let Some(camera) = self.camera_before_game.take() {
            self.camera = camera;
        }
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
        if self.example.is_some() {
            return None;
        }
        let direction = self.viewport.ray(point);
        let objects = self.document.objects.iter().enumerate();
        let hits = objects.filter(|(_, object)| !object.hidden);
        let hits = hits.filter_map(|(index, object)| {
            let inverse = object.transform_at(self.time).inverse();
            let from = inverse.transform_point3(self.camera.position);
            let along = inverse.transform_vector3(direction);
            hit_box(from, along, self.library.corners(object.shape))?;
            Some((index, self.library.hit(object.shape, from, along)?))
        });
        hits.min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }

    /// The corners of the box around the selected object, each with the index of its corner.
    pub fn selected_box(&self) -> Option<[Vec3; 8]> {
        let object = self.selected_object().filter(|object| !object.hidden)?;
        let corners = self.library.corners(object.shape);
        let transform = object.transform_at(self.time);
        Some(std::array::from_fn(|index| {
            let side = |axis: usize| corners[index >> axis & 1][axis];
            transform.transform_point3(Vec3::new(side(0), side(1), side(2)))
        }))
    }

    /// The end of each arrow of the selected object, always as long in the window.
    pub fn arrows(&self) -> Option<(Vec3, [Vec3; 3])> {
        let object = self.selected_object().filter(|object| !object.hidden)?;
        let length = 85.0 * self.viewport.point_size(object.position);
        Some((
            object.position,
            Vec3::AXES.map(|axis| object.position + axis * length),
        ))
    }

    /// The arrow at a point in the window.
    pub fn arrow_at(&self, point: Pos2) -> Option<usize> {
        let (center, ends) = self.arrows()?;
        ends.iter().position(|&end| {
            let line = self.viewport.line(center, end);
            line.is_some_and(|[from, to]| {
                let along = to - from;
                let part = (point - from).dot(along) / along.length_sq().max(1.0);
                // The middle belongs to all of them.
                part > 0.2 && point.distance(from + along * part.min(1.0)) < 9.0
            })
        })
    }

    pub fn start_transform(&mut self, change: Change, axis: Option<usize>, dragged: bool) {
        let (Some(index), Some(object)) = (self.selected, self.selected_object()) else {
            return;
        };
        self.transform = Some(Transform {
            change,
            axis,
            index,
            before: object.clone(),
            start: Pos2::ZERO,
            typed: String::new(),
            dragged,
        });
    }

    /// Lets the selected object follow the mouse.
    pub fn update_transform(&mut self, input: &egui::InputState) {
        let Some(transform) = &mut self.transform else {
            return;
        };
        let pointer = input.pointer.latest_pos().unwrap_or(transform.start);
        if transform.start == Pos2::ZERO {
            transform.start = input.pointer.press_origin().unwrap_or(pointer);
        }
        let mut end = None;
        for event in &input.events {
            let Event::Key {
                key, pressed: true, ..
            } = event
            else {
                if let Event::Text(text) = event {
                    let digits = text.chars().filter(|c| c.is_ascii_digit() || *c == '.');
                    transform.typed.extend(digits);
                }
                continue;
            };
            let axis = [Key::X, Key::Y, Key::Z].iter().position(|k| k == key);
            match key {
                Key::Enter => end = Some(true),
                Key::Escape => end = Some(false),
                Key::Backspace => {
                    transform.typed.pop();
                }
                // The sign can be changed at any time, as in Blender.
                Key::Minus => match transform.typed.strip_prefix('-') {
                    Some(rest) => transform.typed = rest.into(),
                    None => transform.typed.insert(0, '-'),
                },
                Key::G => transform.change = Change::Move,
                Key::R => transform.change = Change::Rotate,
                Key::S => transform.change = Change::Scale,
                _ if axis.is_some() => {
                    transform.axis = axis.filter(|_| transform.axis != axis);
                }
                _ => {}
            }
        }
        if input.pointer.secondary_pressed() {
            end = Some(false);
        } else if transform.dragged && !input.pointer.primary_down()
            || !transform.dragged && input.pointer.primary_pressed()
        {
            end = end.or(Some(true));
        }
        let object = if end == Some(false) {
            transform.before.clone()
        } else {
            transform.apply(&self.viewport, pointer)
        };
        self.document.objects[transform.index] = object;
        if end.is_some() {
            self.transform = None;
        }
    }

    /// The keys that work whenever nobody is typing.
    pub fn shortcuts(&mut self, input: &egui::InputState) {
        for event in &input.events {
            if let Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } = event
                && let Some(command) = shortcut(*key, *modifiers)
            {
                self.commands.push(command);
            }
        }
        let pressed = |key| input.modifiers.is_none() && input.key_pressed(key);
        if pressed(Key::T) {
            self.show_toolbar = !self.show_toolbar;
        }
        if pressed(Key::N) {
            self.show_sidebar = !self.show_sidebar;
        }
        if input.modifiers.shift_only() && input.key_pressed(Key::A) {
            self.add_menu = input
                .pointer
                .latest_pos()
                .or(Some(self.viewport.rect.center()));
        }
    }
}

fn file_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("Maximus scene", &["json"])
}

/// What a key does. The menus show these too.
fn shortcut(key: Key, modifiers: Modifiers) -> Option<Command> {
    let command = modifiers.command || modifiers.ctrl;
    Some(match (command, modifiers.shift, modifiers.alt, key) {
        (true, false, false, Key::N) => Command::New,
        (true, false, false, Key::O) => Command::Open,
        (true, false, false, Key::S) => Command::Save,
        (true, true, false, Key::S) => Command::SaveAs,
        (true, false, false, Key::Q) => Command::Quit,
        (true, false, false, Key::Z) => Command::Undo,
        (true, true, false, Key::Z) => Command::Redo,
        (false, true, false, Key::D) => Command::Duplicate,
        (false, false, false, Key::X | Key::Delete | Key::Backspace) => Command::Delete,
        (false, false, false, Key::H) => Command::Hide,
        (false, false, true, Key::H) => Command::ShowAll,
        (false, false, true, Key::A) => Command::Select(None),
        (false, false, true, Key::G) => Command::ClearLocation,
        (false, false, true, Key::R) => Command::ClearRotation,
        (false, false, true, Key::S) => Command::ClearScale,
        (false, false, false, Key::G) => Command::Transform(Change::Move),
        (false, false, false, Key::R) => Command::Transform(Change::Rotate),
        (false, false, false, Key::S) => Command::Transform(Change::Scale),
        (false, false, false, Key::Period) => Command::FrameSelected,
        (false, false, false, Key::Home) => Command::FrameAll,
        (false, false, false, Key::Num1) => Command::LookFrom(Vec3::Z),
        (false, false, false, Key::Num3) => Command::LookFrom(Vec3::X),
        (false, false, false, Key::Num7) => Command::LookFrom(Vec3::Y),
        (false, false, false, Key::Space) => Command::TogglePlay,
        (false, true, false, Key::F) => Command::Walk,
        (false, false, false, Key::F5) => Command::PlayGame,
        (false, false, false, Key::F11) => Command::ToggleFullscreen,
        _ => return None,
    })
}

/// How far a ray goes until it is in a box, in lengths of `along`.
fn hit_box(from: Vec3, along: Vec3, [low, high]: [Vec3; 2]) -> Option<f32> {
    let (a, b) = ((low - from) / along, (high - from) / along);
    let (enter, leave) = (a.min(b).max_element(), a.max(b).min_element());
    (enter <= leave && leave > 0.0).then_some(enter.max(0.0))
}

impl Transform {
    fn apply(&self, viewport: &Viewport, pointer: Pos2) -> Object {
        let mut object = self.before.clone();
        let typed = self.typed.parse::<f32>().ok().filter(|n| n.is_finite());
        let axis = self.axis.map(|index| Vec3::AXES[index]);
        let center = viewport
            .project(object.position)
            .unwrap_or(viewport.rect.center());
        let moved = pointer - self.start;
        let (from, to) = (self.start - center, pointer - center);
        match self.change {
            Change::Move => {
                let size = viewport.point_size(object.position);
                object.position += match (typed, axis) {
                    (Some(distance), axis) => axis.unwrap_or(Vec3::X) * distance,
                    (None, None) => {
                        let [right, up] = viewport.camera.sides();
                        (right * moved.x - up * moved.y) * size
                    }
                    (None, Some(axis)) => {
                        let end = viewport.project(object.position + axis * size * 50.0);
                        let along = end.map_or(egui::Vec2::ZERO, |end| end - center);
                        // An axis towards the camera is too short to follow.
                        let part = moved.dot(along) / along.length_sq().max(25.0);
                        axis * part * size * 50.0
                    }
                };
            }
            Change::Rotate => {
                let towards = -viewport.camera.forward();
                let axis = axis.unwrap_or(towards);
                let angle = typed.map(f32::to_radians).unwrap_or_else(|| {
                    // Down is positive in the window, so angles go the other way.
                    let turned = from.angle() - to.angle();
                    if axis.dot(towards) < 0.0 {
                        -turned
                    } else {
                        turned
                    }
                });
                object.set_turn(Quat::from_axis_angle(axis, angle) * self.before.turn());
            }
            Change::Scale => {
                let factor = typed.unwrap_or(to.length() / from.length().max(1.0));
                let factors = axis.map_or(Vec3::splat(factor), |axis| {
                    Vec3::ONE + axis * (factor - 1.0)
                });
                object.scale = (object.scale * factors).clamp(Vec3::splat(0.001), Vec3::splat(1e4));
            }
        }
        object
    }

    /// What is happening, for the header of the viewport.
    pub fn describe(&self, object: &Object) -> String {
        let axis = self.axis.map_or(String::new(), |axis| {
            format!(" along {}", ["X", "Y", "Z"][axis])
        });
        let (name, value) = match self.change {
            Change::Move => ("Move", object.position - self.before.position),
            Change::Rotate => ("Rotate", object.rotation - self.before.rotation),
            Change::Scale => ("Scale", object.scale / self.before.scale),
        };
        let typed = if self.typed.is_empty() {
            String::new()
        } else {
            format!("  [{}]", self.typed)
        };
        format!(
            "{name}  X {:.3}  Y {:.3}  Z {:.3}{axis}{typed}",
            value.x, value.y, value.z
        )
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
        let mut editor = Editor::new(Settings::default());
        let rect = Rect::from_min_size(pos2(100.0, 50.0), egui::vec2(800.0, 600.0));
        editor.set_viewport(rect);
        editor
    }

    fn run(editor: &mut Editor, command: Command) {
        editor.commands.push(command);
        editor.run_commands();
        editor.finish_frame(false);
    }

    fn keys(editor: &mut Editor, text: &str, keys: &[Key]) {
        let mut events: Vec<_> = keys
            .iter()
            .map(|&key| Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            })
            .collect();
        events.insert(events.len() - 1, Event::Text(text.into()));
        let mut input = egui::InputState::default();
        input.events = events;
        editor.update_transform(&input);
        editor.finish_frame(false);
    }

    #[test]
    fn every_edit_can_be_undone_and_redone() {
        let mut editor = editor();
        let start = editor.document.clone();
        run(&mut editor, Command::Add(Shape::Tree));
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

    #[test]
    fn typing_moves_along_an_axis() {
        let mut editor = editor();
        let before = editor.document.objects[1].position;
        run(&mut editor, Command::Transform(Change::Move));
        keys(&mut editor, "2.5", &[Key::Z, Key::Enter]);
        assert!(editor.transform.is_none());
        assert_eq!(editor.document.objects[1].position, before + Vec3::Z * 2.5);
        run(&mut editor, Command::Transform(Change::Scale));
        keys(&mut editor, "3", &[Key::Escape]);
        assert_eq!(editor.document.objects[1].scale, Vec3::ONE);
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
    fn unsaved_changes_are_asked_about() {
        let mut editor = editor();
        run(&mut editor, Command::Add(Shape::Cube));
        run(&mut editor, Command::New);
        assert_eq!(editor.waiting, Some(Command::New));
        editor.answer(false);
        assert_eq!(editor.document, Document::default());
    }
}
