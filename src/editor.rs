//! What the editor does: commands, undo, selecting, moving things in the viewport, and playing.
//!
//! editor_ui.rs, editor_windows.rs, camera_ui.rs and picture_ui.rs draw it.

use std::{
    cell::RefCell,
    collections::HashSet,
    f32::consts::TAU,
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use egui::{Key, Modifiers, Pos2, Rect, Vec2, pos2};
use glam::{Mat4, Quat, Vec3, Vec4Swizzles};
use winit::window::Window;

use crate::mesh::hit_box;
use crate::{
    agents::Agents,
    animation::{Moves, nearest_angles},
    attached,
    camera::{Camera, NEAR},
    cameras::Pilot,
    code_editor::{CodeAct, CodeTabs},
    cue_editor::CueTabs,
    demos::{self, Demos},
    document::{self, Document, Library, LightType, Object, Shape},
    export::Exporting,
    export_ui::ExportWindow,
    file_assets::FileAct,
    file_window::{FileWindow, Purpose},
    find_ui::Finder,
    folder_ui::Renaming,
    folders::{FolderAct, Kind as FolderKind},
    game::{Game, Memories},
    hearing::Hearing,
    idle::Idle,
    install::Plan,
    material_editor::{Act, Asset, MaterialTabs},
    materials::Source,
    mcp::AiTools,
    measure::Measured,
    memory::MemoryUse,
    mesh_edit::{Held, MeshCommand, MeshEdit},
    mixer_ui::{MixerAct, MixerView},
    new_project::NewProject,
    path_settings::{Devices, NEEDED, PathSettings},
    physics::Physics,
    pictures::Pictures,
    player::Player,
    preferences::Preferences,
    recovery::Recovery,
    reusable::ReuseAct,
    saves::Shared,
    scene::Scene,
    scene_tabs::{SceneAct, SceneTabs},
    scenes,
    screen_play::Overlay,
    screen_ui::{ScreenAct, ScreenTabs},
    scripts::Builds,
    sculpt_ui::Sculpting,
    setting_costs::{Gains, Measuring},
    settings::{PRESETS, Settings},
    solid::MOST_POINTS,
    sound_editor::{SoundAct, SoundFacts},
    technique_ui::{Costs, Pointed, Seen},
    templates::Template,
    terrain::Terrain,
    texture_cache::TextureCache,
    timeline::{Action, Timeline},
    tracks::{Marks, Trackers},
    update::{Message as UpdateMessage, Updates, Window as UpdateWindow},
    walk::{USUAL_SCROLLING, USUAL_SPEED, Walk},
};

/// Everything that a menu, a button or a key can do.
#[derive(Clone, PartialEq, Debug)]
pub enum Command {
    /// A new project with one scene, which is in no file yet.
    New,
    /// Asks for the name of a new project and where it is stored.
    NewProject,
    /// A new project in this file.
    CreateProject(PathBuf, &'static Template),
    /// Adds, opens, renames or deletes one of the scenes of the project.
    Scene(SceneAct),
    Open,
    OpenFile(PathBuf),
    OpenExample(&'static str),
    /// Goes on with unsaved work from before Maximus stopped, by its file in `Recovery`.
    Recover(PathBuf),
    /// Deletes it.
    DropRecovered(PathBuf),
    /// Shows the demo, after downloading it the first time.
    OpenDemo,
    StopDemo,
    /// Turns the example into a scene that can be edited.
    EditCopy,
    ShowStart,
    Save,
    SaveAs,
    Quit,
    Undo,
    Redo,
    /// Puts a 3D model or an HDRI into the assets.
    ImportFile(PathBuf),
    File(FileAct),
    /// Asks for files with animations for the selected characters, and adds them.
    ChooseAnimations,
    AddAnimations(PathBuf),
    /// Lets characters move in the viewport while nothing plays, or no longer.
    PreviewCharacters,
    /// Asks for an HDRI for the sky.
    ChooseHdri,
    SetHdri(PathBuf),
    /// Turns the sun to the brightest place of the sky's HDRI.
    MatchSun,
    /// In the middle of the view, or at a point in the window.
    Add(Shape, Option<Pos2>),
    /// A lamp that shines like this.
    AddLamp(LightType),
    Duplicate,
    Delete,
    Rename,
    /// Only this one, or nothing.
    Select(Option<usize>),
    /// Adds an object to what is selected, or takes it out.
    ToggleSelected(usize),
    /// Adds objects to what is selected. The last one becomes the main one.
    AddSelected(Vec<usize>),
    SelectAll,
    ToggleHidden(usize),
    /// Hides everything that is selected, or shows it if all of it is hidden.
    HideSelected,
    ShowAll,
    /// Looks at what is selected, or at everything.
    Focus,
    Look(View),
    /// Lets the viewport look through a camera, or no longer.
    Pilot(Option<usize>),
    /// Pilots the selected camera, or stops.
    TogglePilot,
    /// Shape the selected terrain with the mouse, or stop that.
    Sculpt,
    /// Shows exactly the picture of the piloted camera, or everything around it, too.
    ExactView,
    Thirds,
    /// Moves the view to the main selected object, looking the same way.
    CameraToObject,
    /// Moves the main selected object to where the view is from.
    ObjectToCamera,
    /// Replaces a generator with the objects that it places, which can then be changed one by one.
    TurnIntoObjects(usize),
    /// Shows what a selected camera sees in the corner of the viewport, or no longer.
    PreviewCameras,
    /// Keeps showing what a camera sees, or no longer.
    Pin(usize),
    /// Saves a picture of the viewport, this many times as large.
    Screenshot(u32),
    ShowScreenshot,
    /// Opens the render queue with all cameras, or with only one of them ticked.
    ShowQueue(Option<usize>),
    /// Saves a picture from each of these cameras, as the render queue is set up.
    Render(Vec<usize>),
    StopRendering,
    Play,
    PlayFullWindow,
    /// Plays the whole game: from the first scene, whichever is open.
    PlayFromFirst,
    /// Asks how the project becomes a game of its own.
    ExportGame,
    /// What was saved while playing in the editor.
    DeleteSavedGames,
    Pause,
    Step,
    Stop,
    ShowSettings(Page),
    ToggleFullscreen,
    /// Closes the window, puts the new version in place and starts it.
    InstallUpdate,
    /// The same with the version before this one.
    GoBack,
    /// Opens the window that finds objects, commands and techniques, or closes it.
    Find,
    /// Folds the panel at the bottom up to its tabs, or opens it.
    FoldBelow,
    /// Opens the panel where AI agents run, or closes it.
    ShowAgents,
    /// Something for the mesh of the selected object.
    Mesh(MeshCommand),
    Animate(Action),
    Material(Act),
    Folder(FolderAct),
    /// Something for the code files, or for the scripts of objects.
    Code(CodeAct),
    /// Something for the screens of the assets.
    Screen(ScreenAct),
    /// Something for the sounds and attenuations of the assets.
    Sound(SoundAct),
    Mixer(MixerAct),
    /// Something with reusable objects.
    Reuse(ReuseAct),
    /// Puts the selected nodes into the clipboard.
    CopyNodes,
}

/// What only the window can do.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Request {
    Quit,
    ToggleFullscreen,
    /// Puts text into the clipboard.
    Copy(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Move,
    Rotate,
    Scale,
    /// How far points are from each other: see measure.rs.
    Measure,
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
    Mixer,
}

/// The pages of the settings window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Render,
    PathTracing,
    Controls,
    AiTools,
    Updates,
}

/// How the scene is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// With the techniques, as fast as possible.
    Realtime,
    /// By following light, also while the scene moves.
    PathTraced,
    /// Like `Realtime`, but nothing is drawn again until something changes.
    Static,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Realtime, Self::PathTraced, Self::Static];

    pub fn name(self) -> &'static str {
        match self {
            Self::Realtime => "Realtime",
            Self::PathTraced => "Path Traced",
            Self::Static => "Static",
        }
    }

    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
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

impl Level {
    fn for_log(self) -> log::Level {
        match self {
            Self::Info => log::Level::Info,
            Self::Warning => log::Level::Warn,
            Self::Error => log::Level::Error,
        }
    }
}

/// A line in the console.
pub struct Message {
    pub level: Level,
    pub text: String,
    /// In seconds since Maximus was started.
    pub time: u64,
}

/// The part of the handles that the mouse holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handle {
    Axis(usize),
    /// The middle: moves in any direction, or scales all sides alike.
    Middle,
}

/// Objects that follow the mouse until its button is let go.
pub struct Drag {
    pub handle: Handle,
    tool: Tool,
    /// Each with its place in the document, as it was seen.
    before: Vec<(usize, Object)>,
    /// The same objects as they were in the document.
    originals: Vec<Object>,
    /// What they turn around and grow from.
    center: Vec3,
    start: Pos2,
    /// How far the mouse moves in the window for each radian around the axis.
    along_ring: Vec2,
    /// The points that move instead of the object.
    pub held: Option<Held>,
}

/// How often the scene is drawn each second, worked out twice a second so that it can be read. While it
/// rests, that is about once.
#[derive(Default)]
pub struct FrameRate {
    frames: u32,
    /// Those of them that were not made up.
    drawn: u32,
    seconds: f32,
    /// How long a frame took, in seconds. 0 until it is known.
    each: f32,
    /// How many of the frames were shown for each one that was drawn. The others are made up.
    shown: f32,
    /// How long the scene has not been drawn, in seconds.
    rested: f32,
    /// How long the graphics card worked on some of these frames, in seconds, and how many.
    timed: (f32, u32),
    /// How long it worked on a frame. 0 if it isn't known.
    work: f32,
    /// How long the processor worked for the main thread in these frames, in seconds.
    computed: f32,
    /// How long it worked on a frame, if that is known.
    processor: Option<f32>,
}

impl FrameRate {
    /// The scene stayed as it was, because nothing changed. What only the interface does, such as
    /// lighting up under the mouse, is no frame.
    pub fn rest(&mut self, seconds: f32) {
        self.rested += seconds;
        if self.rested >= 0.95 {
            *self = Self {
                each: if self.rested > 2.0 { 0.0 } else { self.rested },
                ..Self::default()
            };
        }
    }

    /// Counts a frame that came `seconds` after the one before, or as many as were shown for it. The
    /// main thread worked for `processor` seconds of them, and waited for the rest.
    pub fn count(&mut self, seconds: f32, processor: Option<f32>, shown: u32) {
        // The window was minimized or the computer asleep.
        if seconds > 2.0 {
            *self = Self::default();
            return;
        }
        self.rested = 0.0;
        self.frames += shown;
        self.drawn += 1;
        self.seconds += seconds;
        self.computed += processor.unwrap_or(0.0);
        if self.seconds >= 0.5 {
            self.each = self.seconds / self.frames as f32;
            let computed = std::mem::take(&mut self.computed);
            self.processor = processor.map(|_| computed / self.drawn as f32);
            let (seconds, frames) = std::mem::take(&mut self.timed);
            // A slow frame can take longer than this until its time is known.
            if frames > 0 {
                self.work = seconds / frames as f32;
            }
            self.shown = self.frames as f32 / self.drawn as f32;
            (self.frames, self.drawn, self.seconds) = (0, 0, 0.0);
        }
    }

    /// The graphics card worked this long on one of the frames.
    pub fn worked(&mut self, seconds: f32) {
        self.timed.0 += seconds;
        self.timed.1 += 1;
    }

    /// Nothing times the frames any more.
    pub fn forget_work(&mut self) {
        (self.timed, self.work) = ((0.0, 0), 0.0);
    }

    /// How long a frame took, and how long the processor and the graphics card worked on it, in
    /// seconds.
    pub fn times(&self) -> [Option<f32>; 3] {
        let known = |time: f32| (time > 0.0).then_some(time);
        [known(self.each), self.processor, known(self.work)]
    }

    /// How many frames were drawn in a second, if others are made up.
    pub fn drawn_of_them(&self) -> Option<f32> {
        (self.shown > 1.0 && self.each > 0.0).then_some(1.0 / (self.each * self.shown))
    }

    /// The frame rate alone says little about a setting: it stops at what the screen can show. The
    /// longer of the two times mostly tells what slows the scene down.
    pub fn text(&self) -> Option<String> {
        let mut text = (self.each > 0.0).then(|| format!("{:.0} fps", 1.0 / self.each))?;
        if let Some(drawn) = self.drawn_of_them() {
            text += &format!("  {drawn:.0} drawn");
        }
        if let Some(processor) = self.processor {
            text += &format!("  CPU {:.1} ms", processor * 1000.0);
        }
        if self.work > 0.0 {
            text += &format!("  GPU {:.1} ms", self.work * 1000.0);
        }
        Some(text)
    }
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
        let depth = |point: Vec3| (point - self.camera.position).dot(self.camera.film());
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
    pub fn ray(&self, point: Pos2) -> Vec3 {
        let place = (point - self.rect.center()) / (self.rect.size() / 2.0);
        self.camera
            .ray(glam::vec2(place.x, -place.y), self.aspect())
    }

    /// How large one point of the window is, at the depth of `place`.
    pub fn point_size(&self, place: Vec3) -> f32 {
        let depth = (place - self.camera.position).dot(self.camera.film());
        2.0 * self.camera.slopes(1.0).y * depth.max(NEAR) / self.rect.height()
    }
}

/// How close the view comes to the point that it turns around before that point moves along, for small
/// and for large things, in meters.
const NEAREST: [f32; 2] = [0.2, 1.0];

pub struct Editor {
    pub document: Document,
    /// The document as it is in its file.
    pub saved: Document,
    path: Option<PathBuf>,
    /// The name of an example. These are written in code, so only a copy can be edited.
    pub example: Option<&'static str>,
    /// The document at the last step that can be undone.
    last: Document,
    /// The document that the last scene was made from.
    sent: Document,
    sent_moves: Moves,
    /// How many objects are one building with the selected one: for which object, and after how many steps.
    building: Option<(usize, [usize; 3], Object, usize)>,
    /// How many changes were made. `undo` forgets the oldest.
    steps_made: usize,
    pub undo: Vec<Document>,
    pub redo: Vec<Document>,
    /// The last one is the main one, which the inspector shows.
    pub selected: Vec<usize>,
    pub library: Library,
    pub settings: Settings,
    /// Follows light through the scene instead of using the techniques. Slow, but exact.
    pub path_tracing: bool,
    /// One moment, only drawn again when something changes.
    pub still: bool,
    pub path_settings: PathSettings,
    pub can_path_trace: bool,
    /// What it can do that with.
    pub devices: Devices,
    pub can_bounce_light: bool,
    /// Whether DLSS can do the upscaling.
    pub can_dlss: bool,
    /// The mode of DLSS that fits the viewport, as its place in `dlss::MODES`.
    pub automatic_dlss: usize,
    /// How many pictures DLSS can show for each that is drawn.
    pub most_frames: u32,
    /// How many pictures the screen shows in a second, if that is known.
    pub refresh_rate: Option<u32>,
    /// Whether this computer can draw virtual shadow maps.
    pub can_page_shadows: bool,
    /// The techniques that do nothing in this scene, and why.
    pub idle: Vec<Idle>,
    /// How long techniques take on this computer.
    pub costs: Costs,
    /// Measures what each technique adds, while it goes on.
    pub measuring: Option<Measuring>,
    /// What was seen when that started.
    pub measured_from: Option<(Seen, Camera)>,
    /// What that found, and for which scene and picture.
    pub gains: Option<(Gains, Seen)>,
    /// The samples in the path-traced picture, and how many it will get.
    pub path_samples: Option<(u32, u32)>,
    /// The path-traced picture has all of its samples, but is still being denoised.
    pub is_cleaning: bool,
    pub camera: Camera,
    pub view: View,
    /// From the camera to the point it turns around.
    pub distance: f32,
    /// Coming closer moves the point to turn around along once it is this close.
    nearest: f32,
    /// How the view moves with the keys and the mouse wheel.
    pub walk: Walk,
    pub pilot: Pilot,
    pub preview_cameras: bool,
    /// The cameras whose pictures stay in the corner of the viewport.
    pub pinned: Vec<usize>,
    /// Where the pictures of cameras are in the window now.
    pub previews: Vec<(usize, Rect)>,
    /// The screenshots and the render queue.
    pub pictures: Pictures,
    pub viewport: Viewport,
    pub tool: Tool,
    /// What `Tool::Measure` shows.
    pub measured: Option<Measured>,
    /// The brush for terrain.
    pub sculpting: Sculpting,
    pub snapping: bool,
    pub tab: Tab,
    pub drag: Option<Drag>,
    /// The mesh of the selected object, while it is modelled.
    pub editing: Option<MeshEdit>,
    /// Where a box to select with was started.
    pub select_box: Option<Pos2>,
    pub play: Play,
    /// What falls and collides while the scene plays.
    pub physics: Option<Physics>,
    /// The scripts, while a scene that has some plays.
    pub game: Option<Game>,
    /// The mouse belongs to the game: it is hidden, and Esc gives it back.
    pub grabbed: bool,
    /// The scene plays as soon as its code is compiled. True for the full window.
    pub waits_to_play: Option<bool>,
    /// The scene where Play was pressed, while the game is in another one. Stop goes back there.
    pub played_from: Option<usize>,
    /// Flying through the scene with the mouse and W A S D.
    pub flying: bool,
    /// The speeds of the camera are open below their button. The view still moves then.
    pub shows_speeds: bool,
    /// If the view moved since then. Without that, it was only a click.
    pub flew: bool,
    /// Playing without the editor around it.
    pub full_window: bool,
    camera_before_play: Option<(Camera, View)>,
    pub time: f32,
    /// Where everything was that characters hold.
    held_places: attached::Known,
    /// How long characters have been moving in the viewport, if they do while nothing plays.
    pub character_time: Option<f32>,
    pub show_grid: bool,
    pub show_frame_rate: bool,
    /// Every frame waits for the screen.
    pub vsync: bool,
    /// What is pressed into soft ground since the game started.
    pub marks: Marks,
    pub trackers: Trackers,
    /// What is brighter than white is brighter on the screen, too, if `can_hdr`.
    pub hdr: bool,
    /// How many times as bright as white at most.
    pub hdr_limit: Option<f32>,
    /// If the screen can do that.
    pub can_hdr: bool,
    pub frame_rate: FrameRate,
    /// Since when an AI tool measures how fast the scene is drawn.
    pub measured_since: Option<Instant>,
    /// Only known while the frame rate is shown or an AI tool measures.
    pub memory: MemoryUse,
    /// The screen to choose a scene, instead of the editor.
    pub show_start: bool,
    pub below: Below,
    pub is_below_folded: bool,
    /// Finds anything by its name, while it is open.
    pub finder: Option<Finder>,
    /// A technique to show in the Render tab.
    pub pointed: Option<Pointed>,
    /// The preset that the settings are, or were before one of them was changed.
    pub base_preset: &'static str,
    pub timeline: Timeline,
    pub materials: MaterialTabs,
    pub codes: CodeTabs,
    pub cues: CueTabs,
    pub screens: ScreenTabs,
    /// The screens over the game that plays.
    pub overlay: Overlay,
    /// Compiles the code files.
    pub builds: Builds,
    /// What is heard while the scene plays.
    pub hearing: Hearing,
    pub sound_facts: SoundFacts,
    pub mixer: MixerView,
    /// Where the nodes of a material are in the window.
    pub graph_rect: Rect,
    pub settings_page: Option<Page>,
    pub show_about: bool,
    /// The name in the inspector should get the keyboard.
    pub rename: bool,
    /// What the hierarchy, the assets and the console are searched for.
    pub searches: [String; 3],
    /// What the inspector, the world and the techniques are searched for.
    pub side_searches: [String; 3],
    /// Which folder of the assets is open.
    pub folder: usize,
    /// The folders of the hierarchy that are shut.
    pub closed_folders: HashSet<String>,
    pub renaming: Option<Renaming>,
    /// A folder was made, and its name is to be typed.
    pub name_new_folder: Option<FolderKind>,
    /// Which levels the console shows.
    pub levels: [bool; 3],
    /// The setting that is explained in the settings window.
    pub explained: usize,
    /// What to do after asking about unsaved changes.
    pub waiting: Option<Command>,
    /// While the person names a new project.
    pub new_project: Option<NewProject>,
    /// While the person chooses how the game is exported.
    pub export_window: Option<ExportWindow>,
    /// The game that is being written.
    pub exporting: Option<Exporting>,
    /// This program is an exported game, and nobody sees the editor.
    pub player: Option<Box<Player>>,
    /// While the person chooses a file.
    pub file_window: Option<FileWindow>,
    /// The window of the editor. That one stays in front of it if the system can do that.
    pub window: Option<Arc<Window>>,
    pub alert: Option<String>,
    pub messages: Vec<Message>,
    started: Instant,
    pub commands: Vec<Command>,
    /// The scene has to be sent to the graphics card again.
    pub changed: bool,
    pub triangles: usize,
    pub preferences: Preferences,
    /// The person used a controller last, and not the keyboard or the mouse.
    pub by_controller: bool,
    /// How far the mouse went since a controller was used.
    pub mouse_went: glam::Vec2,
    pub preferences_file: Option<PathBuf>,
    /// The saved games of the project, and their folder.
    pub saves: RefCell<Option<(Option<PathBuf>, Shared)>>,
    /// Settings from the command line are only for this time.
    remember_settings: bool,
    /// Whether AI tools can connect, and how.
    pub ai_tools: AiTools,
    /// The AI agents that run in the editor.
    pub agents: Agents,
    /// New versions of Maximus.
    pub updates: Updates,
    pub demos: Demos,
    /// Copies of unsaved work.
    pub recovery: Recovery,
    /// The other scenes of the project.
    pub scenes: SceneTabs,
}

impl Editor {
    pub fn new(settings: Option<Settings>, preferences_file: Option<PathBuf>) -> Self {
        let preferences = preferences_file
            .as_deref()
            .map_or_else(Preferences::default, Preferences::open);
        let known = preferences
            .rendering
            .as_deref()
            .and_then(Settings::remembered);
        let document = Document::default();
        let library = Library::new();
        let camera = (library.scene(&document, Moves::Game).path)(0.0);
        let settings_now = settings.or(known).unwrap_or_default();
        let base = preferences
            .base_preset
            .as_deref()
            .filter(|_| settings.is_none());
        let base = PRESETS.iter().find(|(name, _)| Some(*name) == base);
        let base_preset = base.map_or(settings_now.nearest_preset(), |(name, _)| *name);
        let mut editor = Self {
            base_preset,
            saved: document.clone(),
            last: document.clone(),
            sent: document.clone(),
            sent_moves: Moves::Game,
            document,
            path: None,
            example: None,
            building: None,
            steps_made: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            selected: vec![1],
            library,
            remember_settings: settings.is_none(),
            path_tracing: preferences.path_tracing && settings.is_none(),
            still: preferences.still && settings.is_none(),
            path_settings: preferences.path_settings.checked(),
            settings: settings_now,
            can_path_trace: false,
            devices: Devices::default(),
            can_bounce_light: false,
            can_dlss: false,
            automatic_dlss: 0,
            most_frames: 1,
            refresh_rate: None,
            can_page_shadows: false,
            idle: Vec::new(),
            costs: Costs::default(),
            measuring: None,
            measured_from: None,
            gains: None,
            path_samples: None,
            is_cleaning: false,
            camera,
            view: View::Perspective,
            distance: camera.position.length(),
            nearest: NEAREST[0],
            walk: Walk::new(preferences.camera_speed, preferences.scroll_speed),
            pilot: Pilot::default(),
            preview_cameras: true,
            pinned: Vec::new(),
            previews: Vec::new(),
            pictures: Pictures::new(preferences.output.clone()),
            viewport: Viewport {
                rect: Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0)),
                camera,
            },
            tool: Tool::Move,
            measured: None,
            sculpting: Sculpting::default(),
            snapping: preferences.snapping,
            tab: Tab::Inspector,
            drag: None,
            editing: None,
            select_box: None,
            play: Play::Stopped,
            physics: None,
            game: None,
            grabbed: false,
            waits_to_play: None,
            played_from: None,
            flying: false,
            shows_speeds: false,
            flew: false,
            full_window: false,
            camera_before_play: None,
            time: 0.0,
            held_places: attached::Known::default(),
            character_time: None,
            show_grid: true,
            show_frame_rate: preferences.frame_rate,
            vsync: !preferences.no_vsync,
            marks: Marks::default(),
            trackers: Trackers::default(),
            hdr: preferences.hdr,
            hdr_limit: preferences.hdr_limit,
            can_hdr: false,
            frame_rate: FrameRate::default(),
            measured_since: None,
            memory: MemoryUse::default(),
            show_start: false,
            below: Below::Assets,
            is_below_folded: preferences.folded_below,
            finder: None,
            pointed: None,
            side_searches: Default::default(),
            timeline: Timeline::default(),
            materials: MaterialTabs::default(),
            codes: CodeTabs::default(),
            cues: CueTabs::default(),
            screens: ScreenTabs::default(),
            overlay: Overlay::default(),
            builds: Builds::default(),
            hearing: Hearing::default(),
            sound_facts: SoundFacts::default(),
            mixer: MixerView::default(),
            graph_rect: Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 500.0)),
            settings_page: None,
            show_about: false,
            rename: false,
            searches: Default::default(),
            folder: 1,
            closed_folders: HashSet::new(),
            renaming: None,
            name_new_folder: None,
            levels: [true; 3],
            explained: 1,
            waiting: None,
            new_project: None,
            export_window: None,
            exporting: None,
            player: None,
            file_window: None,
            window: None,
            alert: None,
            messages: Vec::new(),
            started: Instant::now(),
            commands: Vec::new(),
            changed: false,
            triangles: 0,
            ai_tools: AiTools::new(&preferences),
            agents: Agents::new(preferences.agents),
            updates: Updates::new(&preferences, preferences_file.as_deref()),
            demos: Demos::new(preferences_file.as_deref()),
            recovery: Recovery::new(
                preferences_file
                    .as_ref()
                    .map(|file| file.with_file_name("recovery")),
            ),
            scenes: SceneTabs::default(),
            preferences,
            by_controller: false,
            mouse_went: glam::Vec2::ZERO,
            preferences_file,
            saves: RefCell::default(),
        };
        let version = concat!("Maximus ", env!("CARGO_PKG_VERSION"));
        editor.say(Level::Info, version);
        if !editor.recovery.found.is_empty() {
            let text = "Maximus stopped before some work was saved. It is on the start screen: \
                        File > Start Screen.";
            editor.say(Level::Warning, text);
        }
        editor
    }

    /// How many pictures are shown for each drawn one. Waiting for the screen, each takes one of its
    /// turns, and with more of them too few would be left to draw.
    pub fn shown_frames(&self) -> u32 {
        /// Fewer drawn ones a second feel slow, whatever is shown in between.
        const LEAST_DRAWN: u32 = 30;
        let fitting = match self.refresh_rate {
            // Windows says 59 where it is 59.94.
            Some(rate) if self.vsync => ((rate + 1) / LEAST_DRAWN).max(1),
            _ => u32::MAX,
        };
        self.settings.frames.min(self.most_frames).min(fitting)
    }

    /// Adds a line to the console.
    pub fn say(&mut self, level: Level, text: impl Into<String>) {
        let text = text.into();
        if self.player.is_some() {
            // Nobody sees the Console there.
            log::log!(level.for_log(), "{text}");
        }
        self.messages.push(Message {
            level,
            text,
            time: self.started.elapsed().as_secs(),
        });
        if self.messages.len() > 1000 {
            self.messages.remove(0);
        }
    }

    /// Says that something did not work, also to those who don't look at the console.
    pub fn fail(&mut self, text: String) {
        self.say(Level::Error, text.clone());
        self.alert = Some(text);
    }

    /// Since Maximus was started.
    pub fn seconds(&self) -> f32 {
        self.started.elapsed().as_secs_f32()
    }

    /// True if the nodes of a material are where the viewport is.
    pub fn is_material_open(&self) -> bool {
        self.materials.shown.is_some() && !self.full_window
    }

    /// True if a material, code, a screen, a Sound Cue, a synth or music is where the viewport is.
    pub fn is_tab_open(&self) -> bool {
        let other =
            self.codes.shown.is_some() || self.cues.shown.is_some() || self.screens.shown.is_some();
        self.is_material_open() || other && !self.full_window
    }

    /// Goes back to the scene, whatever is in its place.
    pub fn show_viewport(&mut self) {
        self.materials.shown = None;
        self.codes.shown = None;
        self.cues.shown = None;
        self.screens.shown = None;
    }

    /// False if something else is in its place.
    pub fn is_scene_seen(&self) -> bool {
        !self.show_start && !self.is_tab_open()
    }

    /// Writes down what should be the same next time, if it changed.
    pub fn remember(&mut self) {
        let Some(file) = &self.preferences_file else {
            return;
        };
        let mut known = self.preferences.clone();
        known.snapping = self.snapping;
        known.frame_rate = self.show_frame_rate;
        known.no_vsync = !self.vsync;
        known.hdr = self.hdr;
        known.hdr_limit = self.hdr_limit;
        known.camera_speed = (self.walk.speed != USUAL_SPEED).then_some(self.walk.speed);
        known.scroll_speed =
            (self.walk.scrolling != USUAL_SCROLLING).then_some(self.walk.scrolling);
        known.folded_below = self.is_below_folded;
        known.agents = self.agents.open;
        known.ai_tools = self.ai_tools.on;
        known.ai_port = self.ai_tools.unusual_port();
        known.no_update_checks = !self.updates.automatic;
        known.skipped_version = self.updates.skipped.clone();
        known.last_update_check = self.updates.last_check;
        known.output.clone_from(&self.pictures.output);
        if self.remember_settings {
            known.rendering = Some(self.settings.to_string());
            known.base_preset = Some(self.base_preset.into());
            known.path_tracing = self.path_tracing;
            known.still = self.still;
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

    pub fn used(&mut self, path: &Path) {
        let Some(file) = &self.preferences_file else {
            return;
        };
        self.preferences.used(path);
        if let Err(error) = self.preferences.save(file) {
            log::warn!("could not remember the scene: {error}");
        }
    }

    /// Whether it is an example or was saved before.
    pub fn has_name(&self) -> bool {
        self.example.is_some() || self.path.is_some()
    }

    /// The name of the project: its file, without its folder and ending. Before it has one, it is
    /// called like its first scene.
    pub fn name(&self) -> String {
        match (self.example, &self.path) {
            (Some(name), _) => scenes::title(name),
            (None, Some(path)) => path
                .file_stem()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
            (None, None) => self.scene_name(0).unwrap_or_default().into(),
        }
    }

    /// Objects can only be changed in scenes from a file, and not while they play.
    pub fn can_edit(&self) -> bool {
        self.example.is_none() && self.play == Play::Stopped
    }

    pub fn title(&self) -> String {
        if let Some(player) = &self.player {
            return player.game.name.clone();
        }
        if self.show_start {
            return "Maximus".into();
        }
        let mark = if self.is_unsaved() { "*" } else { "" };
        format!("{}{mark} - Maximus", self.name())
    }

    pub fn is_unsaved(&self) -> bool {
        self.player.is_none()
            && self.example.is_none()
            && (self.document != self.saved || self.scenes.is_unsaved())
    }

    /// How many other objects are one building with this one. Looked for again once something changed.
    pub fn building_around(&mut self, index: usize) -> usize {
        let steps = [self.steps_made, self.undo.len(), self.redo.len()];
        let object = &self.document.objects[index];
        if let Some((known, then, own, count)) = &self.building
            && (*known, *then) == (index, steps)
            && own == object
        {
            return *count;
        }
        let object = object.clone();
        let count = crate::destruction::building(&self.document, &self.library, index);
        self.building = Some((index, steps, object, count));
        count
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The main one of the selected objects.
    pub fn selected_object(&self) -> Option<&Object> {
        self.document.objects.get(*self.selected.last()?)
    }

    pub fn selected_objects(&self) -> impl Iterator<Item = &Object> {
        let objects = self.selected.iter();
        objects.filter_map(|&index| self.document.objects.get(index))
    }

    /// Keeps compressed textures from one start to the next.
    pub fn set_cache(&mut self, cache: Option<TextureCache>) {
        self.library.cache = cache;
    }

    /// Tells how much detail models can have.
    pub fn set_largest_buffer(&mut self, bytes: u64) {
        self.library.largest_buffer = bytes;
    }

    pub fn scene(&self) -> Scene {
        self.example.and_then(scenes::by_name).unwrap_or_else(|| {
            let physics = self.physics.as_ref();
            let document = self.game.as_ref().map_or(&self.document, Game::document);
            let characters = self.game.as_ref().map(Game::characters);
            (self.library).scene_in_play(document, self.moves(), physics, characters)
        })
    }

    /// The scene, if it is not the one that was asked for last.
    pub fn take_changed_scene(&mut self) -> Option<Scene> {
        if self.changed {
            self.load_used_models();
        }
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
        self.check_editing();
        self.follow_pilot();
        self.document
            .follow_bones(&self.library, &self.last, &mut self.held_places);
        self.changed |= self.library.displaced.hurry(busy);
        let busy = busy || self.is_steering() || self.flying && self.piloted().is_some();
        let is_new = self.document != self.last;
        if is_new {
            self.document.follow_renamed_surfaces(&self.last);
        }
        self.changed |= !self.document.looks_like(&self.sent) || self.moves() != self.sent_moves;
        if !is_new {
            return;
        }
        let is_held = self.drag.is_some()
            || self.is_following()
            || self.is_sculpting()
            || self.timeline.is_dragging();
        if !busy && !is_held {
            self.keep_step();
            if !self.changed {
                // It looks the same, which is only quick to find out while it is the same.
                self.sent = self.document.clone();
            }
        }
    }

    /// Makes what changed since the last step a new one.
    pub fn keep_step(&mut self) {
        if self.document != self.last {
            let before = std::mem::replace(&mut self.last, self.document.clone());
            self.steps_made += 1;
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
                || self.undo.len() > 10
                    && self
                        .undo
                        .windows(2)
                        .map(|steps| steps[0].points_changed_in(&steps[1]))
                        .sum::<usize>()
                        > MOST_POINTS
            {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
    }

    /// Does everything that was asked for, and returns what the window has to do.
    pub fn run_commands(&mut self) -> Vec<Request> {
        let commands = std::mem::take(&mut self.commands);
        let (mut requests, mut errors) = (Vec::new(), Vec::new());
        for command in commands {
            // Several files can be dropped on the window at once.
            let imports = matches!(
                command,
                Command::ImportFile(_)
                    | Command::Material(Act::ImportFile(_))
                    | Command::Code(CodeAct::ImportFile(_))
                    | Command::Sound(SoundAct::ImportFile(..))
            );
            requests.extend(self.run(command));
            if imports {
                errors.extend(self.alert.take());
            }
        }
        self.show_errors(errors);
        requests
    }

    fn run(&mut self, command: Command) -> Option<Request> {
        if self.file_window.is_some() {
            return None;
        }
        let leaves_document = matches!(
            command,
            Command::New
                | Command::CreateProject(..)
                | Command::Open
                | Command::OpenFile(_)
                | Command::OpenExample(_)
                | Command::OpenDemo
                | Command::Recover(_)
                | Command::ShowStart
                | Command::Quit
                | Command::InstallUpdate
                | Command::GoBack
        );
        let works_anywhere = matches!(
            command,
            Command::ShowSettings(_)
                | Command::NewProject
                | Command::ToggleFullscreen
                | Command::StopDemo
                | Command::DropRecovered(_)
        );
        let imports = matches!(
            command,
            Command::ImportFile(_)
                | Command::Material(Act::ImportFile(_))
                | Command::Code(CodeAct::ImportFile(_))
        );
        if self.show_start && imports {
            self.run_now(Command::New);
        }
        if self.show_start && !leaves_document && !works_anywhere {
            return None;
        }
        // The first time, it only starts the download.
        let leaves_document =
            leaves_document && (command != Command::OpenDemo || self.demos.scene().is_some());
        let ends = matches!(
            command,
            Command::Quit | Command::InstallUpdate | Command::GoBack
        );
        if ends && !std::mem::take(&mut self.agents.may_end) && self.agents.are_busy() {
            self.agents.leaving = Some(command);
            return None;
        }
        if leaves_document && self.is_unsaved() {
            self.waiting = Some(command);
            return None;
        }
        let request = self.run_now(command);
        if !self.selected.is_empty() {
            // The inspector shows the object instead.
            self.materials.asset = None;
        }
        request
    }

    /// Does something for an AI tool, without asking the person about unsaved changes. The tool
    /// has to look out for those itself.
    pub fn run_for_tool(&mut self, command: Command) {
        let is_for_objects = matches!(
            command,
            Command::Delete | Command::Focus | Command::Select(_) | Command::SelectAll
        );
        if !is_for_objects {
            self.run_now(command);
            return;
        }
        // Else it would be for the nodes or the asset that the person looks at.
        let selects = matches!(command, Command::Select(_) | Command::SelectAll);
        let shown = self.materials.shown.take();
        let code = self.codes.shown.take();
        let cue = self.cues.shown.take();
        let screen = self.screens.shown.take();
        let asset = self.materials.asset.take();
        self.run_now(command);
        self.materials.shown = shown;
        self.codes.shown = code;
        self.cues.shown = cue;
        self.screens.shown = screen;
        self.materials.asset = asset.filter(|_| !selects);
    }

    /// Goes on with what was waiting for an answer about unsaved changes.
    pub fn answer(&mut self, save: bool) -> Option<Request> {
        let command = self.waiting.take()?;
        if save && self.path.is_none() {
            self.ask_for_file(Purpose::Save(Some(Box::new(command))));
            return None;
        }
        if save && !self.save(false) {
            return None;
        }
        self.run_now(command)
    }

    pub fn run_now(&mut self, command: Command) -> Option<Request> {
        let request = self.keeping_folder(|editor| editor.run_checked(command));
        self.check_editing();
        request
    }

    fn run_checked(&mut self, command: Command) -> Option<Request> {
        // The view can be somewhere else then, or be put back.
        self.walk.halt();
        if self.is_following() && !matches!(command, Command::Look(_) | Command::Focus) {
            // Undo takes back what is still going on. Everything else comes after it.
            let undo = command == Command::Undo;
            self.end_step(!undo);
            if undo {
                return None;
            }
        }
        match command {
            Command::New => self.show_new(None),
            Command::NewProject => self.ask_for_new_project(),
            Command::CreateProject(file, template) => self.create_project(file, template),
            Command::Scene(act) => self.scene_act(act),
            Command::Open => {
                self.ask_for_file(Purpose::Open);
            }
            Command::OpenFile(path) => self.open(&path),
            Command::Recover(scene) => match self.recover(&scene) {
                Ok(missing) if missing.is_empty() => {}
                Ok(missing) => self.fail(missing.join("\n")),
                Err(error) => self.fail(error),
            },
            Command::DropRecovered(scene) => self.recovery.remove(&scene),
            Command::OpenExample(name) => {
                self.recovery.forget();
                self.stop();
                self.materials = MaterialTabs::default();
                self.codes = CodeTabs::default();
                self.cues = CueTabs::default();
                self.screens = ScreenTabs::default();
                self.scenes = SceneTabs::default();
                self.leave_cameras();
                self.example = Some(name);
                self.selected.clear();
                self.show_start = false;
                self.reset_view();
                self.say(Level::Info, format!("Opened the example {}", self.name()));
            }
            Command::OpenDemo => self.open_demo(),
            Command::StopDemo => self.demos.cancel(),
            Command::EditCopy => self.edit_copy(),
            Command::Find => {
                self.finder = match self.finder {
                    Some(_) => None,
                    None => Some(Finder::default()),
                };
            }
            Command::ShowAgents => {
                self.agents.open = !self.agents.open;
                self.agents.wants_focus = self.agents.open;
            }
            Command::FoldBelow => self.is_below_folded = !self.is_below_folded,
            Command::ShowStart => {
                self.show_document(Document::default(), None);
                self.show_start = true;
            }
            Command::Save => {
                self.apply_before_saving();
                self.save(false);
            }
            Command::SaveAs => {
                self.apply_before_saving();
                self.save(true);
            }
            Command::Quit => {
                self.recovery.close();
                return Some(Request::Quit);
            }
            Command::InstallUpdate => {
                self.recovery.close();
                self.updates.prepare(Plan::Restart, self.arguments());
                return Some(Request::Quit);
            }
            Command::GoBack => {
                self.recovery.close();
                self.updates.prepare(Plan::GoBack, self.arguments());
                return Some(Request::Quit);
            }
            Command::ToggleFullscreen => return Some(Request::ToggleFullscreen),
            Command::ShowSettings(page) => self.settings_page = Some(page),
            Command::Focus if self.materials.shown.is_some() => self.fit_graph(),
            Command::Focus if self.cues.shown.is_some() => self.fit_cue(),
            Command::Focus if self.screens.shown.is_some() => self.screens.view = None,
            // What they are for can't be seen behind code.
            Command::Focus | Command::Select(None) if self.codes.shown.is_some() => {}
            Command::Focus => self.focus(),
            Command::Look(View::Perspective) if self.piloted().is_some() => self.stop_piloting(),
            Command::Look(view) => {
                self.stop_piloting();
                let center = self.camera.position + self.camera.forward() * self.distance;
                let side = view.side().normalize();
                self.camera = Camera::new(center + side * self.distance, center);
                self.view = view;
            }
            Command::Play => self.start(false),
            Command::PlayFullWindow => self.start(true),
            Command::PlayFromFirst => self.play_from_first(),
            Command::ExportGame => self.ask_for_export(),
            Command::DeleteSavedGames => {
                let deleted = self.saves().get().delete_all();
                match deleted {
                    Ok(1) => self.say(Level::Info, "Deleted 1 saved game"),
                    Ok(count) => self.say(Level::Info, format!("Deleted {count} saved games")),
                    Err(error) => self.fail(error),
                }
            }
            Command::Pause => {
                self.play = match self.play {
                    Play::Stopped => Play::Stopped,
                    Play::Playing => Play::Paused,
                    Play::Paused => {
                        self.still = false;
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
            Command::Select(None) if self.materials.shown.is_some() => {
                self.materials.nodes.clear();
            }
            Command::Select(None) if self.cues.shown.is_some() => self.cues.nodes.clear(),
            Command::Select(None) if self.screens.shown.is_some() => self.screens.leave_part(),
            Command::Pilot(None) => self.stop_piloting(),
            Command::ExactView => self.pilot.is_wide = !self.pilot.is_wide,
            Command::Thirds => self.pilot.thirds = !self.pilot.thirds,
            Command::PreviewCameras => self.preview_cameras = !self.preview_cameras,
            Command::Screenshot(times) => self.take_screenshot(times),
            Command::ShowScreenshot => self.pictures.asks_size = !self.pictures.asks_size,
            Command::StopRendering => self.stop_rendering(),
            Command::Select(index) => {
                self.selected = index.into_iter().collect();
                self.materials.asset = None;
                self.timeline.select_nothing();
                self.tab = Tab::Inspector;
            }
            Command::ToggleSelected(index) => {
                let count = self.selected.len();
                self.selected.retain(|&known| known != index);
                if self.selected.len() == count {
                    self.selected.push(index);
                }
                self.tab = Tab::Inspector;
            }
            Command::AddSelected(indices) => {
                let new: HashSet<_> = indices.iter().copied().collect();
                self.selected.retain(|index| !new.contains(index));
                self.selected.extend(indices);
            }
            _ if self.example.is_some() => {
                let text = "Examples can't be edited. Use File > Edit a Copy to change a copy of \
                            this one.";
                self.say(Level::Warning, text);
            }
            // A mix is made while the scene plays.
            Command::Mixer(act) => self.run_mixer_act(act),
            Command::Delete | Command::Rename if self.group_in_play().is_some() => {
                let id = self.group_in_play().expect("it was found");
                match command {
                    Command::Delete => self.run_mixer_act(MixerAct::Delete(id)),
                    _ => (self.rename, self.tab) = (true, Tab::Inspector),
                }
            }
            _ if self.play != Play::Stopped => {
                self.say(Level::Warning, "Stop playing to edit the scene.");
            }
            Command::Mesh(command) => self.run_mesh_command(command),
            Command::Delete if self.deletes_from_mesh() => {
                self.run_mesh_command(MeshCommand::Delete);
            }
            Command::Pilot(Some(index)) => {
                self.start_piloting(index);
                if self.piloted() == Some(index) {
                    self.selected = vec![index];
                    self.tab = Tab::Inspector;
                }
            }
            Command::TogglePilot => {
                let selected = self.selected_camera();
                match selected.filter(|index| self.piloted() != Some(*index)) {
                    Some(index) => self.start_piloting(index),
                    None if self.piloted().is_some() => self.stop_piloting(),
                    None => self.say(Level::Info, "Select a camera first, then pilot it."),
                }
            }
            Command::CameraToObject => {
                if let Some(object) = self.selected_object().map(|object| self.shown(object)) {
                    self.stop_piloting();
                    self.camera = Camera::turned(object.position, object.turn()).upright();
                    self.view = View::Perspective;
                }
            }
            Command::ObjectToCamera => self.object_to_camera(),
            Command::Pin(index) => {
                let count = self.pinned.len();
                self.pinned.retain(|&known| known != index);
                if self.pinned.len() == count && self.camera_at(index).is_some() {
                    self.pinned.push(index);
                }
            }
            Command::ShowQueue(only) => self.show_queue(only),
            Command::Render(cameras) => self.render(&cameras),
            Command::Undo => {
                self.keep_steering();
                if let Some(document) = self.undo.pop() {
                    self.redo.push(self.document.clone());
                    self.go_to(document);
                }
            }
            Command::Redo => {
                self.keep_steering();
                if let Some(document) = self.redo.pop() {
                    self.undo.push(self.document.clone());
                    self.go_to(document);
                }
            }
            Command::ImportFile(path) => self.import(&path),
            Command::File(act) => self.file_act(act),
            Command::ChooseAnimations => self.ask_for_file(Purpose::Animations),
            Command::AddAnimations(path) => self.add_animation_file(&path),
            Command::PreviewCharacters => {
                self.preview_characters(!self.is_previewing_characters());
            }
            Command::ChooseHdri => self.choose_hdri(),
            Command::SetHdri(path) => self.set_hdri(&path),
            Command::MatchSun => self.match_sun(),
            Command::Add(shape, _) if shape.is_far() => self.add_far(shape),
            Command::Add(Shape::Camera, point) => self.add_camera(point),
            Command::Add(shape, point) => {
                let mut object = Object::new(shape);
                if shape == Shape::Decal
                    && let Some(normal) = point.and_then(|point| self.surface_at(point))
                {
                    object.lie_on(normal);
                }
                object.position = self.free_place(&object, point);
                if shape == Shape::Terrain {
                    object.material = Some(self.landscape_material());
                }
                self.add(vec![object]);
            }
            Command::AddLamp(kind) => {
                let mut object = Object::new(Shape::Lamp);
                object.set_light_type(kind);
                object.name = kind.lamp_name().into();
                object.position = self.free_place(&object, None);
                self.add(vec![object]);
            }
            Command::TurnIntoObjects(index) => {
                if let Err(error) = self.turn_into_objects(index) {
                    self.fail(error);
                }
            }
            Command::Animate(action) => self.animate(action),
            Command::Duplicate if self.timeline.has_selected_keys() => {
                self.animate(Action::DuplicateKeys);
            }
            Command::Delete if self.timeline.has_selected_keys() => {
                self.animate(Action::DeleteKeys);
            }
            Command::Material(act) => self.run_act(act),
            Command::Sound(act) => self.run_sound_act(act),
            Command::Screen(act) => self.run_screen_act(act),
            Command::Folder(act) => {
                // A shut folder stays shut under its new name.
                let shut = match &act {
                    FolderAct::Rename(FolderKind::Objects, old, _) => {
                        self.closed_folders.remove(old)
                    }
                    _ => false,
                };
                match self.document.change_folders(&act) {
                    Ok(Some(name)) if shut => {
                        self.closed_folders.insert(name);
                    }
                    Ok(_) => {}
                    Err(error) => self.fail(error),
                }
            }
            Command::Code(act) => self.run_code_act(act),
            Command::Reuse(act) => self.run_reuse_act(act),
            Command::Duplicate | Command::Delete | Command::SelectAll
                if self.codes.shown.is_some() => {}
            Command::CopyNodes if self.screens.shown.is_some() => {
                return self.copy_part().map(Request::Copy);
            }
            Command::CopyNodes if self.cues.shown.is_some() => {
                return self.copy_cue_nodes().map(Request::Copy);
            }
            Command::Duplicate if self.screens.shown.is_some() => self.duplicate_part(),
            Command::Delete if self.screens.shown.is_some() => self.delete_part(),
            Command::Rename if self.screens.shown.is_some() => self.screens.rename = true,
            Command::SelectAll if self.screens.shown.is_some() => {}
            Command::Duplicate if self.cues.shown.is_some() => self.duplicate_cue_nodes(),
            Command::Delete if self.cues.shown.is_some() => self.remove_cue_nodes(),
            Command::Rename if self.cues.shown.is_some() => self.cues.rename = true,
            Command::SelectAll if self.cues.shown.is_some() => self.select_all_cue_nodes(),
            Command::CopyNodes => return self.copy_nodes().map(Request::Copy),
            Command::Duplicate if self.materials.shown.is_some() => self.duplicate_nodes(),
            Command::Delete if self.materials.shown.is_some() => self.remove_nodes(),
            Command::Rename if self.materials.shown.is_some() => self.materials.rename = true,
            Command::SelectAll if self.materials.shown.is_some() => self.select_all_nodes(),
            Command::Duplicate if self.materials.asset.is_some() => match self.materials.asset {
                Some(Asset::Material(id)) => self.run_act(Act::Duplicate(id)),
                Some(Asset::Code(id)) => self.run_code_act(CodeAct::Duplicate(id)),
                Some(Asset::Sound(id)) => self.run_sound_act(SoundAct::Duplicate(id)),
                Some(Asset::Screen(id)) => self.run_screen_act(ScreenAct::Duplicate(id)),
                Some(Asset::Attenuation(id)) => {
                    self.run_sound_act(SoundAct::DuplicateAttenuation(id));
                }
                Some(Asset::Reusable(id)) => self.run_reuse_act(ReuseAct::Duplicate(id)),
                _ => {}
            },
            Command::Delete if self.materials.asset.is_some() => match self.materials.asset {
                Some(Asset::Material(id)) => self.run_act(Act::Delete(id)),
                Some(Asset::Image(id)) => self.run_act(Act::DeleteImage(id)),
                Some(Asset::File(id)) => self.file_act(FileAct::Delete(id)),
                Some(Asset::Code(id)) => self.run_code_act(CodeAct::Delete(id)),
                Some(Asset::Sound(id)) => self.run_sound_act(SoundAct::Delete(id)),
                Some(Asset::Screen(id)) => self.run_screen_act(ScreenAct::Delete(id)),
                Some(Asset::Attenuation(id)) => {
                    self.run_sound_act(SoundAct::DeleteAttenuation(id));
                }
                Some(Asset::Reusable(id)) => self.run_reuse_act(ReuseAct::Delete(id)),
                Some(Asset::Group(id)) => self.run_mixer_act(MixerAct::Delete(id)),
                _ => {}
            },
            Command::Duplicate => {
                let copies = self.selected_objects();
                // There is only one sun and one sky.
                let copies = copies.filter(|object| !object.shape.is_far());
                let copies = copies.map(|object| Self::moved_aside(object, Vec3::X));
                let copies = copies.collect();
                self.add(copies);
            }
            Command::SelectAll if self.editing.is_some() => {
                self.run_mesh_command(MeshCommand::SelectAll);
            }
            Command::SelectAll => {
                self.selected = (0..self.document.objects.len()).collect();
            }
            Command::Rename => {
                self.rename = !self.selected.is_empty() || self.materials.asset.is_some();
                self.tab = Tab::Inspector;
            }
            Command::ToggleHidden(index) => {
                if let Some(object) = self.document.objects.get_mut(index) {
                    object.hidden = !object.hidden;
                }
            }
            Command::HideSelected => {
                let hide = self.selected_objects().any(|object| !object.hidden);
                for &index in &self.selected {
                    if let Some(object) = self.document.objects.get_mut(index) {
                        object.hidden = hide;
                    }
                }
            }
            Command::Sculpt => self.sculpting.is_on = !self.sculpts() && self.can_sculpt(),
            Command::ShowAll => {
                for object in &mut self.document.objects {
                    object.hidden = false;
                }
            }
            Command::Delete => {
                // They may still be held.
                self.drag = None;
                self.timeline.select_nothing();
                let gone: HashSet<_> = self.selected.drain(..).collect();
                let mut index = 0;
                self.document.objects.retain(|_| {
                    index += 1;
                    !gone.contains(&(index - 1))
                });
                self.follow_cameras(|index| {
                    let before = gone.iter().filter(|&&other| other < index).count();
                    (!gone.contains(&index)).then(|| index - before)
                });
            }
        }
        None
    }

    /// Looks at what is selected. If that is nothing, at all objects.
    fn focus(&mut self) {
        if self.focus_on_selection() {
            return;
        }
        // The view can't look at itself.
        if self.piloted().is_some_and(|index| self.selected == [index]) {
            return;
        }
        if self.selected.is_empty() && self.example.is_some() {
            return self.reset_view();
        }
        // Without cameras, and the ground, which is usually much larger than what stands on it.
        let all = || {
            let objects = self.document.objects.iter().enumerate();
            objects.filter(|(_, object)| {
                !matches!(
                    object.shape,
                    Shape::Plane
                        | Shape::Water
                        | Shape::Camera
                        | Shape::Terrain
                        | Shape::Volume
                        | Shape::Sound
                ) && !object.shape.is_far()
            })
        };
        let indices: Vec<usize> = match self.selected.is_empty() {
            true => all().map(|(index, _)| index).collect(),
            false => self.selected.clone(),
        };
        let objects = indices.iter().filter_map(|&index| {
            let object = self.shown(self.document.objects.get(index)?);
            // It may have fallen since the scene started to play.
            let physics = self.physics.as_ref();
            let fallen = physics.and_then(|physics| physics.position_at(index, self.time));
            Some((fallen.unwrap_or(object.position), self.size_of(&object)))
        });
        let objects: Vec<_> = objects.collect();
        let count = objects.len().max(1) as f32;
        let center = objects.iter().map(|(place, _)| place).sum::<Vec3>() / count;
        let reach = |(place, size): &(Vec3, f32)| place.distance(center) + size;
        let size = objects.iter().map(reach).fold(0.0, f32::max);
        // One object is seen closely, and an empty scene from some distance.
        let least = if self.selected.is_empty() { 1.0 } else { 0.1 };
        self.look_at(center, size.max(least));
    }

    pub fn start(&mut self, full_window: bool) {
        self.start_with(full_window, Memories::new());
    }

    /// Plays the scene that is open. Scripts remember this from the scenes before it.
    pub fn start_with(&mut self, full_window: bool, memories: Memories) {
        let is_new = self.play == Play::Stopped;
        if self.play == Play::Stopped {
            let game = match self.prepare_game(full_window, memories) {
                Ok(game) => game,
                // The code is still being compiled, or something is wrong with it.
                Err(()) => {
                    if self.waits_to_play.is_none() {
                        // All scenes have the same code, so what is wrong in it stays in sight.
                        let (shown, line) = (self.codes.shown, self.codes.line);
                        self.go_back_to_first();
                        (self.codes.shown, self.codes.line) = (shown, line);
                        let open = &mut self.codes.open;
                        open.extend(shown.filter(|shown| !open.contains(shown)));
                    }
                    return;
                }
            };
            self.end_drag(false);
            self.end_key_drag(false);
            self.stop_piloting();
            self.timeline.playing = false;
            self.timeline.recording = false;
            self.timeline.select_nothing();
            self.show_viewport();
            self.camera_before_play = Some((self.camera, self.view));
            self.hearing.clear();
            self.hearing.preview(None);
            self.time = 0.0;
            if self.example.is_none() {
                // With scripts, there are also the objects that those can bring in.
                let played = game.as_ref().map_or(&self.document, Game::document);
                self.physics = Physics::new(played, &self.library);
                self.changed |= self.physics.is_some() || game.is_some();
                self.game = game;
                if let Some(game) = &mut self.game {
                    game.input.by_controller = self.by_controller;
                }
            }
        }
        self.select_box = None;
        self.character_time = None;
        self.still = false;
        self.play = Play::Playing;
        self.full_window = full_window;
        // With scripts, the keys and the mouse are for the game.
        self.flying = full_window && self.game.is_none();
        self.grabbed = full_window && self.game.is_some();
        if is_new {
            self.begin_screens();
        }
    }

    /// How the scene is drawn now.
    pub fn mode(&self) -> Mode {
        match self.path_tracing && self.can_path_trace {
            _ if self.still => Mode::Static,
            true => Mode::PathTraced,
            false => Mode::Realtime,
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if mode == Mode::PathTraced && !self.can_path_trace {
            self.alert = Some(NEEDED.into());
            return;
        }
        self.still = mode == Mode::Static;
        match mode {
            Mode::Static => {
                if self.play == Play::Playing {
                    self.play = Play::Paused;
                }
                // The preview of an animation too.
                self.pause();
                self.character_time = None;
            }
            _ => self.path_tracing = mode == Mode::PathTraced,
        }
    }

    /// The next mode that this computer can do.
    pub fn mode_after(&self) -> Mode {
        match self.mode().next() {
            Mode::PathTraced if !self.can_path_trace => Mode::PathTraced.next(),
            next => next,
        }
    }

    /// Changes to the mode after this one, in the full window. There is no other way to go on
    /// playing there.
    pub fn next_mode(&mut self) {
        self.set_mode(self.mode_after());
        if !self.still {
            self.play = Play::Playing;
        }
    }

    /// Where the scene was seen from before it started to play.
    pub fn camera_before_play(&self) -> Camera {
        (self.camera_before_play).map_or(self.camera, |(camera, _)| camera)
    }

    /// Ends playing, and puts everything but the mix back as it was, also which scene is open.
    pub fn stop(&mut self) {
        self.end_play();
        self.go_back_to_first();
    }

    /// Opens the scene where Play was pressed, if the game went on to another one.
    pub fn go_back_to_first(&mut self) {
        if let Some(first) = self.played_from.take() {
            self.open_scene(first);
        }
    }

    /// Writes down what scripts kept, when the game or the program ends.
    pub fn write_kept(&mut self) {
        let written = (self.game.as_ref()).map(|game| game.stage().saves.get().write_values(true));
        if let Some(Err(error)) = written {
            self.say(Level::Error, error);
        }
    }

    /// Ends playing, in the scene that is open now.
    pub fn end_play(&mut self) {
        self.write_kept();
        self.walk.halt();
        self.flying = false;
        self.full_window = false;
        self.play = Play::Stopped;
        self.changed |= self.physics.take().is_some() || self.game.is_some();
        self.game = None;
        self.end_screens();
        self.hearing.clear();
        self.forget_tracks();
        self.grabbed = false;
        self.waits_to_play = None;
        self.time = 0.0;
        if let Some((camera, view)) = self.camera_before_play.take() {
            (self.camera, self.view) = (camera, view);
        }
    }

    /// Ends flying with the mouse. Without the editor around it, that also ends playing.
    pub fn stop_flying(&mut self) {
        if self.full_window && self.open_pause_screen() {
            return;
        }
        self.flying = false;
        if self.full_window {
            self.stop();
        }
    }

    /// Turns the camera while flying.
    pub fn look(&mut self, dx: f32, dy: f32) {
        self.camera.look(dx, dy);
        self.flew = true;
        self.view = View::Perspective;
    }

    /// Where a new object goes: standing on what is at a point in the window, or on the floor in
    /// the middle of the view, next to what is there.
    pub fn free_place(&self, object: &Object, point: Option<Pos2>) -> Vec3 {
        let shape = object.shape;
        let [low, _] = self.library.corners(object);
        // Lamps hang above.
        let above = match shape {
            Shape::Lamp => 2.0,
            // Around the head of someone who stands there.
            Shape::Sound => 1.5,
            // Around the floor, which can go up and down.
            Shape::Generator | Shape::Terrain => 0.0,
            // Its middle is on the surface.
            Shape::Decal => 0.0,
            // The floor would hide it.
            Shape::Water => 0.3,
            _ => (-low.y * object.scale.y).max(0.0),
        };
        if let Some(point) = point {
            let from = self.camera.position;
            let along = self.viewport.ray(point);
            let floor = Some(-from.y / along.y).filter(|&far| far > 0.0 && far < 200.0);
            let hit = self.hit_along(along, is_solid);
            let hit = hit.map(|(_, far)| far);
            let far = hit.into_iter().chain(floor).fold(f32::INFINITY, f32::min);
            let far = if far.is_finite() { far } else { self.distance };
            let mut place = from + along * far;
            // A step could take a decal off its surface.
            if self.snapping && shape != Shape::Decal {
                place = snapped(place, STEPS[0]);
            }
            return place + Vec3::Y * above;
        }
        let center = self.camera.position + self.camera.forward() * self.distance;
        let mut place = Vec3::new(center.x.round(), above, center.z.round());
        // Where the others are seen now, which their keys can change.
        let others = self.document.objects.iter();
        let others: Vec<_> = others
            .filter_map(|other| {
                let room = match other.shape {
                    Shape::Plane
                    | Shape::Water
                    | Shape::Camera
                    | Shape::Sun
                    | Shape::Sky
                    | Shape::Generator
                    | Shape::Terrain
                    | Shape::Volume
                    | Shape::Sound => {
                        return None;
                    }
                    // Things can stand in grass, which can be everywhere, and on decals.
                    Shape::Grass | Shape::Decal | Shape::Dust | Shape::Rain | Shape::Snow => 0.1,
                    _ => 0.9,
                };
                let place = self.shown(other).transform_at(self.time).w_axis.truncate();
                Some((place, room))
            })
            .collect();
        let taken = |place: Vec3| {
            let mut others = others.iter();
            others.any(|(other, room)| (other - place).with_y(0.0).length() < *room)
        };
        while !matches!(shape, Shape::Plane | Shape::Water) && taken(place) {
            place.x += 1.5;
        }
        place
    }

    /// The pieces of a model in the assets, as far from each other as in the file, and what the file has
    /// that is not shown. The first goes to `place`, or all stand at a point of the window, or next to
    /// what is in the middle of the view.
    pub fn placed_model(
        &mut self,
        file: &Path,
        place: Option<Vec3>,
        point: Option<Pos2>,
    ) -> Result<(Vec<Object>, Vec<&'static str>), String> {
        let (mut objects, notes) = self.library.import(file)?;
        let first = objects.first().ok_or("There is nothing in this file.")?;
        let moved = match place {
            Some(place) => place - first.position,
            None => {
                let low = |object: &Object| self.library.corners(object)[0].y;
                let free = self.free_place(first, point);
                // What the model stands on, instead of its first piece.
                let floor = match point {
                    Some(_) => free.y - (-low(first) * first.scale.y).max(0.0),
                    None => 0.0,
                };
                let lowest = objects.iter().map(|object| object.position.y + low(object));
                let lowest = lowest.fold(f32::INFINITY, f32::min);
                // Nothing starts below the floor.
                (free - first.position).with_y(floor + (-lowest).max(0.0))
            }
        };
        for object in &mut objects {
            object.position += moved;
        }
        Ok((objects, notes))
    }

    /// The material that a new terrain has. The scene keeps it, for others to come.
    pub fn landscape_material(&mut self) -> u32 {
        const NAME: &str = "Landscape";
        let mut known = self.document.materials.iter();
        if let Some(known) = known.find(|material| material.name == NAME) {
            return known.id;
        }
        let source = Source::Nodes {
            graph: Terrain::material(),
            draft: None,
        };
        self.document.add_material(NAME, source)
    }

    /// Adds objects to the scene and selects them.
    pub fn add(&mut self, objects: Vec<Object>) {
        if objects.is_empty() {
            return;
        }
        let first = self.document.objects.len();
        self.document.add(objects);
        self.selected = (first..self.document.objects.len()).collect();
        self.timeline.select_nothing();
        self.tab = Tab::Inspector;
    }

    fn go_to(&mut self, document: Document) {
        self.remember_selection();
        // Another object can come to this place in the list. Then it isn't the one being modelled.
        let name = |document: &Document| {
            let object = document.objects.get(*self.selected.last()?)?;
            Some(object.name.clone())
        };
        let (old, new) = (&self.document, &document);
        if old.objects.len() != new.objects.len() && name(old) != name(new) {
            self.editing = None;
        }
        let before = std::mem::replace(&mut self.document, document);
        self.follow_cameras_from(&before);
        self.last = self.document.clone();
        self.drag = None;
        let count = self.document.objects.len();
        self.selected.retain(|index| *index < count);
        self.recall_selection();
        self.check_selected_keys();
        self.materials.held = None;
        self.cues.held = None;
        self.materials.check(&self.document);
        self.codes.check(&self.document);
        self.cues.check(&self.document);
        self.screens.check(&self.document);
        self.changed = true;
    }

    /// Shows another project, with the scenes that its file has. Returns which models could not be
    /// read.
    fn show_document(&mut self, mut document: Document, path: Option<PathBuf>) -> Vec<String> {
        let others = std::mem::take(&mut document.others);
        self.scenes = SceneTabs::new(others, std::mem::take(&mut document.place));
        self.recovery.forget();
        self.new_project = None;
        // What was played in an unsaved project belongs to that one.
        *self.saves.get_mut() = None;
        self.path = path;
        let errors = self.show_scene(document, Vec::new(), Vec::new());
        self.library.forget_others();
        errors
    }

    /// Shows a project with only the scene that every new one has.
    pub fn show_new(&mut self, path: Option<PathBuf>) {
        self.show_document(Document::default(), path);
        self.selected = vec![1];
    }

    /// Shows a scene, with its steps to undo and redo. Returns which models could not be read.
    pub fn show_scene(
        &mut self,
        document: Document,
        undo: Vec<Document>,
        redo: Vec<Document>,
    ) -> Vec<String> {
        self.editing = None;
        self.measured = None;
        (self.measuring, self.gains) = (None, None);
        self.closed_folders.clear();
        self.renaming = None;
        self.name_new_folder = None;
        if self.seen_asset_folder().is_some() {
            self.folder = 0;
        }
        let steps: Vec<_> = undo.iter().chain(&redo).collect();
        let errors = self.library.load_with_steps(&document, &steps);
        self.end_play();
        self.played_from = None;
        self.show_start = false;
        self.example = None;
        self.saved = document.clone();
        self.undo = undo;
        self.redo = redo;
        self.timeline = Timeline::default();
        self.materials = MaterialTabs::default();
        self.codes = CodeTabs::default();
        self.screens = ScreenTabs::default();
        self.cues = CueTabs::default();
        self.hearing.forget_preview();
        self.leave_cameras();
        self.go_to(document);
        self.selected.clear();
        self.reset_view();
        errors
    }

    /// Lets go of the cameras of a scene that is not shown any more.
    fn leave_cameras(&mut self) {
        self.stop_piloting();
        self.pinned.clear();
        self.pictures.forget_scene();
    }

    /// Shows a copy of the example as a new project, seen from the same place.
    fn edit_copy(&mut self) {
        let Some((name, scene)) = self
            .example
            .and_then(|name| Some((name, scenes::by_name(name)?)))
        else {
            return;
        };
        self.stop();
        let view = (self.camera, self.distance, self.view);
        let mut document = Document::from_example(&scene, scenes::shapes(name));
        document.name = scenes::title(name);
        self.show_document(document, None);
        (self.camera, self.distance, self.view) = view;
        // It is in no file yet, so closing it has to ask.
        self.saved.name.clear();
        self.scenes.was_never_saved();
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

    /// Shows the demo as a new project, so that saving it can't change the download.
    fn open_demo(&mut self) {
        let Some(path) = self.demos.scene() else {
            if !self.demos.is_busy()
                && let Err(error) = self.demos.load()
            {
                self.fail(error.into());
            }
            return;
        };
        match self.show_file(&path, None, &scenes::title(demos::V8.id)) {
            Ok(missing) if missing.is_empty() => {
                let name = scenes::title(demos::V8.id);
                self.say(Level::Info, format!("Opened the demo {name}"));
            }
            Ok(missing) => self.fail(missing.join("\n")),
            Err(error) => self.fail(error),
        }
    }

    /// Call once for each frame.
    pub fn demo_goes_on(&mut self) {
        match self.demos.go_on() {
            // Somebody who went on to another scene is not taken away from it.
            Some(Ok(())) if self.show_start => self.commands.push(Command::OpenDemo),
            Some(Ok(())) => {
                let text = "The demo V8 is downloaded. It is in Assets, under Examples.";
                self.say(Level::Info, text);
            }
            Some(Err(error)) => self.fail(error),
            None => {}
        }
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
        match self.open_file(path) {
            Ok(missing) if missing.is_empty() => {}
            Ok(missing) => self.fail(missing.join("\n")),
            Err(error) if error.ends_with(document::NEWER) => {
                self.say(Level::Error, error);
                let name = path.file_stem().unwrap_or_default().to_string_lossy();
                self.updates.window = Some(UpdateWindow::NewerScene(name.into()));
            }
            Err(error) => self.fail(error),
        }
    }

    /// Opens what is open now, on the command line.
    fn arguments(&self) -> Vec<OsString> {
        match (self.example, &self.path) {
            _ if self.show_start => Vec::new(),
            (Some(name), _) => vec!["--scene".into(), name.into()],
            (None, Some(path)) => vec!["--open".into(), path.into()],
            (None, None) => Vec::new(),
        }
    }

    /// Returns which of its models could not be read.
    pub fn open_file(&mut self, path: &Path) -> Result<Vec<String>, String> {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let missing = self.show_file(path, Some(path.into()), &name)?;
        self.used(path);
        self.say(Level::Info, format!("Opened {}", path.display()));
        Ok(missing)
    }

    /// `saved_in` is where saving puts it. `name` is for a scene from before they had names.
    pub fn show_file(
        &mut self,
        path: &Path,
        saved_in: Option<PathBuf>,
        name: &str,
    ) -> Result<Vec<String>, String> {
        let mut document = Document::open(path)?;
        let view = document.view.take();
        if document.name.is_empty() {
            document.name = name.into();
        }
        let missing = self.show_document(document, saved_in);
        if let Some(view) = view {
            self.camera = view.camera();
            self.distance = view.from.distance(view.to);
        }
        Ok(missing)
    }

    /// The file that the project is saved in, if it has one.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Returns false if nothing was saved yet.
    fn save(&mut self, elsewhere: bool) -> bool {
        if self.example.is_some() {
            return false;
        }
        match &self.path {
            Some(path) if !elsewhere => self.save_or_say(path.clone()),
            _ => {
                self.ask_for_file(Purpose::Save(None));
                false
            }
        }
    }

    /// Returns false if it can't be saved.
    pub fn save_or_say(&mut self, path: PathBuf) -> bool {
        self.save_file(path)
            .map(|_| ())
            .inspect_err(|error| self.fail(error.clone()))
            .is_ok()
    }

    /// The project as it is saved, which also says from where its scenes are seen.
    pub fn with_view(&self) -> Document {
        let mut file = self.document.clone();
        file.view = Some(document::View {
            from: self.camera.position,
            to: self.looks_at(),
        });
        self.scenes.write(&mut file);
        file
    }

    /// Writes a copy of unsaved work from time to time. Call it often.
    pub fn keep_unsaved(&mut self) {
        if self.recovery.is_due() {
            self.keep_copy();
        }
    }

    fn keep_copy(&mut self) {
        if self.is_unsaved() {
            let scene = self.with_view();
            if let Err(error) = self.recovery.write(scene, self.path.as_deref()) {
                let text = format!("Unsaved work can't be kept for after a crash: {error}");
                self.say(Level::Warning, text);
            }
        } else if self.recovery.has_copy() {
            self.recovery.forget();
        }
    }

    /// When the system ends Maximus, nobody was asked about unsaved changes.
    pub fn keep_before_exit(&mut self) {
        if !self.recovery.is_over() {
            self.keep_copy();
            if let Err(error) = self.recovery.finish() {
                log::warn!("could not keep unsaved work: {error}");
            }
        }
        if let Some(exporting) = &self.exporting {
            exporting.cancel_and_wait();
        }
    }

    /// Goes on with work from before Maximus stopped. It still has to be saved. Returns which of
    /// its models could not be read.
    pub fn recover(&mut self, scene: &Path) -> Result<Vec<String>, String> {
        let Some(found) = self.recovery.leftover(scene) else {
            return Err("This work is not there any more.".into());
        };
        let (name, home) = (found.name(), found.home());
        let is_elsewhere = found.path.is_some() && home.is_none();
        let missing = self.show_file(scene, home, &name)?;
        self.saved.name.clear();
        self.scenes.was_never_saved();
        self.say(
            Level::Info,
            format!("Recovered {name}. Save it to keep it."),
        );
        if is_elsewhere {
            let text = format!(
                "The file of {name} is gone or was saved again since, so this is a new project. \
                 Saving it asks for a name."
            );
            self.say(Level::Warning, text);
        }
        // The old copy only goes once there is a new one.
        self.keep_copy();
        if self.recovery.finish().is_ok() && self.recovery.has_copy() {
            self.recovery.remove(scene);
        }
        Ok(missing)
    }

    pub fn save_file(&mut self, path: PathBuf) -> Result<Option<PathBuf>, String> {
        let kept = self.with_view().save(&path)?;
        self.saved = self.document.clone();
        self.scenes.was_saved(&self.document);
        self.recovery.forget();
        self.used(&path);
        self.say(Level::Info, format!("Saved {}", path.display()));
        if let Some(copy) = kept.clone() {
            let text = format!("Kept the file from before as {}", copy.display());
            self.say(Level::Info, text);
            let scene = path.file_stem().unwrap_or_default().to_string_lossy();
            let scene = scene.into();
            self.updates.message = Some(UpdateMessage::Kept { scene, copy });
        }
        self.path = Some(path);
        Ok(kept)
    }

    /// The radius of a ball around an object.
    fn size_of(&self, object: &Object) -> f32 {
        let corners = self.library.corners(object);
        corners
            .map(|corner| (corner * object.scale).length())
            .into_iter()
            .fold(0.1, f32::max)
    }

    pub fn look_at(&mut self, center: Vec3, size: f32) {
        self.distance = size * 2.6;
        self.camera.position = center - self.camera.forward() * self.distance;
    }

    /// Looks from one place at another.
    pub fn look_from(&mut self, position: Vec3, target: Vec3) {
        self.walk.halt();
        self.camera = Camera::new(position, target);
        self.distance = position.distance(target).max(0.2);
        self.view = View::Perspective;
    }

    /// The point that the camera turns around.
    pub fn looks_at(&self) -> Vec3 {
        self.camera.position + self.camera.forward() * self.distance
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
        let [right, up] = self.camera.film_sides();
        self.camera.position += (up * moved.y - right * moved.x) * size;
    }

    /// Goes closer, or further away for factors below 1. Close to the point that the view turns
    /// around, that point moves along, so that there is always a way forward.
    pub fn zoom(&mut self, factor: f32) {
        let nearest = self.nearest.min(self.distance).max(NEAREST[0]);
        let wanted = (self.distance / factor).min(200_000.0);
        self.camera.position += self.camera.forward() * (self.distance - wanted);
        self.distance = wanted.max(nearest);
    }

    /// Goes closer or further away over the next frames, by the logarithm of the factor, and by how
    /// fast scrolling is.
    pub fn zoom_softly(&mut self, amount: f32) {
        let amount = amount * self.walk.scrolling;
        if amount > 0.0 && !self.walk.is_zooming() {
            self.find_way();
        }
        self.walk.zoom(amount);
    }

    /// Before the view comes closer: looks for what is in the middle of it, so that the steps are
    /// large far away from that and small close to it.
    fn find_way(&mut self) {
        let [near, far] = NEAREST;
        self.nearest = (self.distance * 0.1).clamp(near, far);
        let center = self.looks_at();
        let mut selected =
            (self.selected.iter()).filter_map(|&index| self.document.objects.get(index));
        // What was focused on can have a hole in the middle.
        let is_focused = selected.any(|object| {
            let middle = self.shown_transform(object).w_axis.truncate();
            let size = self.size_of(object);
            // The view is inside of what is larger, such as a wood.
            size < self.distance * 2.0 && middle.distance(center) < size
        });
        if is_focused || self.example.is_some() {
            return;
        }
        // Going through all plants of a large wood would take too long.
        let hit = self.hit_along(self.camera.forward(), |object| {
            is_solid(object) && object.shape != Shape::Generator
        });
        match hit.filter(|(_, far)| far.is_finite()) {
            // Something a bit further away can be the back of what was looked at.
            Some((_, far)) if !(self.distance..self.distance * 1.5).contains(&far) => {
                // Plants that are closer were left out, so not all of the way at once.
                let most = (self.distance * 10.0).max(self.walk.speed);
                self.distance = far.min(most).clamp(near, 200_000.0);
                self.nearest = (self.distance * 0.1).clamp(near, NEAREST[1]);
            }
            Some(_) => {}
            None => {
                // Towards the sky, it goes on at least as fast as with the keys.
                self.distance = self.distance.max(self.walk.speed);
                self.nearest = (self.distance * 0.1).max(self.walk.speed);
            }
        }
    }

    /// The object at a point in the window that is closest to the camera.
    pub fn pick(&self, point: Pos2) -> Option<usize> {
        // The icons of the sun and of sounds are drawn over everything.
        if let Some(sun) = self.sun_at(point) {
            return Some(sun);
        }
        if let Some(sound) = self.sound_at(point) {
            return Some(sound);
        }
        self.hit(point).map(|(index, _)| index)
    }

    /// Also how far away it is, in lengths of the viewport's ray.
    fn hit(&self, point: Pos2) -> Option<(usize, f32)> {
        let along = self.viewport.ray(point);
        // What fills its box can have everything else in it.
        let fills = |object: &Object| object.shape.particles().is_some_and(|kind| kind.fills());
        self.hit_along(along, |object| !fills(object))
            .or_else(|| self.hit_along(along, |_| true))
    }

    /// Which way what is seen at a point in the window faces, without decals.
    pub fn surface_at(&self, point: Pos2) -> Option<Vec3> {
        let place = |x: f32, y: f32| {
            let along = self.viewport.ray(point + egui::vec2(x, y));
            let (index, far) = self.hit_along(along, is_solid)?;
            Some((index, self.camera.position + along * far))
        };
        let (index, middle) = place(0.0, 0.0)?;
        // On either side, because it can be next to an edge.
        for side in [1.0, -1.0] {
            if let (Some((a, right)), Some((b, down))) = (place(side, 0.0), place(0.0, side))
                && (a, b) == (index, index)
            {
                let normal = (down - middle).cross(right - middle).normalize_or_zero();
                return (normal != Vec3::ZERO).then_some(normal);
            }
        }
        None
    }

    /// The first object from the camera along a line, and how many times its length away.
    pub fn hit_along(
        &self,
        direction: Vec3,
        counts: impl Fn(&Object) -> bool,
    ) -> Option<(usize, f32)> {
        self.hit_from(self.camera.position, direction, |_, object| counts(object))
    }

    /// The same from any point. `counts` also gets the place of each object in the list.
    pub fn hit_from(
        &self,
        start: Vec3,
        direction: Vec3,
        counts: impl Fn(usize, &Object) -> bool,
    ) -> Option<(usize, f32)> {
        if self.example.is_some() {
            return None;
        }
        let objects = self.document.objects.iter().enumerate();
        let hits =
            objects.filter(|(index, object)| self.is_shown(*index) && counts(*index, object));
        let hits = hits.filter_map(|(index, object)| {
            if object.shape == Shape::Generator {
                // Trees can reach out of its box.
                return Some((index, self.hit_made(object, start, direction)?));
            }
            let inverse = self.shown_transform(object).inverse();
            let from = inverse.transform_point3(start);
            let along = inverse.transform_vector3(direction);
            if let Some(bent) = self.library.bent(object, self.shown_time()) {
                return Some((index, bent.hit(from, along)?));
            }
            hit_box(from, along, self.library.corners(object))?;
            Some((index, self.library.hit(object, from, along)?))
        });
        hits.min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// How far away the first thing is that a generator placed, in lengths of `direction`.
    fn hit_made(&self, generator: &Object, start: Vec3, direction: Vec3) -> Option<f32> {
        let made = self.library.made_by(&self.document, generator);
        let hits = made.objects.iter().filter_map(|object| {
            let inverse = object.transform_at(self.time).inverse();
            let from = inverse.transform_point3(start);
            let along = inverse.transform_vector3(direction);
            hit_box(from, along, self.library.corners(object))?;
            self.library.hit(object, from, along)
        });
        hits.min_by(f32::total_cmp)
    }

    /// The objects whose middle is seen inside a part of the window.
    pub fn objects_in(&self, rect: Rect) -> Vec<usize> {
        let objects = self.document.objects.iter().enumerate();
        let inside = objects.filter(|(index, object)| {
            let [low, high] = self.library.corners(object);
            let middle = self.shown_transform(object);
            let place = (self.viewport).project(middle.transform_point3((low + high) / 2.0));
            self.is_shown(*index) && place.is_some_and(|place| rect.contains(place))
        });
        inside.map(|(index, _)| index).collect()
    }

    /// The line around an object, as seen in the window. `None` if a part of it is behind the
    /// camera.
    pub fn outline(&self, object: &Object) -> Option<Vec<Pos2>> {
        let transform = self.shown_transform(object);
        let seen = |point| self.viewport.project(transform.transform_point3(point));
        let points: Option<Vec<_>> = match self.library.bent(object, self.shown_time()) {
            Some(bent) => bent.points().map(seen).collect(),
            None => {
                let points = self.library.outer_points(object).iter();
                points.copied().map(seen).collect()
            }
        };
        Some(around(points?))
    }

    /// The corners of the box around an object, each with the index of its corner.
    pub fn box_around(&self, object: &Object) -> [Vec3; 8] {
        let corners = self.library.corners(object);
        let transform = self.shown_transform(object);
        std::array::from_fn(|index| {
            let side = |axis: usize| corners[index >> axis & 1][axis];
            transform.transform_point3(Vec3::new(side(0), side(1), side(2)))
        })
    }

    /// The directions that the handles point in. The size of one object changes along its own
    /// sides, and that of several along the world's.
    fn handle_axes(&self) -> [Vec3; 3] {
        let mut objects = self.handled();
        match (self.tool, objects.next(), objects.next()) {
            (Tool::Scale, Some(object), None) => Vec3::AXES.map(|axis| object.turn() * axis),
            _ => Vec3::AXES,
        }
    }

    /// The selected objects as they are seen, if the tool has handles for them. While one is
    /// modelled, something that stands in for the selected points.
    fn handled(&self) -> impl Iterator<Item = Object> {
        let on = !matches!(self.tool, Tool::Select | Tool::Measure) && self.can_edit();
        let is_mesh = self.editing.is_some();
        let points = self.stand_in().filter(|_| on);
        let held = self
            .selected
            .iter()
            .filter(|&&index| self.has_handles(index));
        held.filter(move |_| on && !is_mesh)
            .map(|&index| self.shown(&self.document.objects[index]))
            .chain(points)
    }

    /// The point in the middle of what has handles. Asked for several times a frame, so it doesn't
    /// copy the objects, of which thousands can be selected.
    fn handled_middle(&self) -> Option<Vec3> {
        if self.tool == Tool::Select || !self.can_edit() {
            return None;
        }
        if self.editing.is_some() {
            return self.stand_in().map(|points| points.position);
        }
        let (mut sum, mut count) = (Vec3::ZERO, 0);
        for &index in self
            .selected
            .iter()
            .filter(|&&index| self.has_handles(index))
        {
            let object = &self.document.objects[index];
            sum += match object.tracks.is_empty() {
                true => object.position,
                false => self.shown(object).position,
            };
            count += 1;
        }
        (count > 0).then(|| sum / count as f32)
    }

    /// A camera has no size, and what is piloted moves with the view.
    fn has_handles(&self, index: usize) -> bool {
        self.document.objects.get(index).is_some_and(|object| {
            !object.hidden
                && self.piloted() != Some(index)
                && object.shape != Shape::Sky
                && (self.tool != Tool::Scale || !matches!(object.shape, Shape::Camera | Shape::Sun))
        })
    }

    /// The middle and the end of each arrow of what is selected, always as long in the window.
    pub fn arrows(&self) -> Option<(Vec3, [Vec3; 3])> {
        let center = self
            .handled_middle()
            .filter(|_| self.tool != Tool::Rotate)?;
        let length = ARROW * self.viewport.point_size(center);
        let ends = self.handle_axes().map(|axis| center + axis * length);
        Some((center, ends))
    }

    /// The ring around an axis of what is selected, if the tool turns it. Going along it turns the
    /// objects in the same direction.
    pub fn ring(&self, axis: usize) -> Option<Vec<Pos2>> {
        let center = self
            .handled_middle()
            .filter(|_| self.tool == Tool::Rotate)?;
        let radius = RING * self.viewport.point_size(center);
        let [first, second] = [1, 2].map(|next| Vec3::AXES[(axis + next) % 3] * radius);
        (0..RING_POINTS)
            .map(|step| {
                let (sin, cos) = (step as f32 / RING_POINTS as f32 * TAU).sin_cos();
                self.viewport.project(center + first * cos + second * sin)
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

    /// With `extrude`, selected faces stay where they are and new ones follow the mouse.
    pub fn start_drag(&mut self, handle: Handle, start: Pos2, extrude: bool) {
        self.pause();
        let Some(center) = self.handled_middle() else {
            return;
        };
        let objects = &self.document.objects;
        let held = self
            .selected
            .iter()
            .filter(|&&index| self.has_handles(index));
        let held: Vec<usize> = held.copied().collect();
        let originals = held.iter().map(|&index| objects[index].clone()).collect();
        // Of a mesh, its selected points are moved instead.
        let points = self.stand_in();
        let before = held.iter().map(|&index| {
            let shown = || self.shown(&objects[index]);
            (index, points.clone().unwrap_or_else(shown))
        });
        let before = before.collect();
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
        let held = self.hold_points(extrude);
        self.drag = Some(Drag {
            handle,
            tool: self.tool,
            before,
            originals,
            center,
            start,
            along_ring,
            held,
        });
    }

    /// Lets the held objects follow the mouse.
    pub fn drag_to(&mut self, pointer: Pos2, snap: bool) {
        let Some(drag) = self.drag.take() else { return };
        let moved = drag.apply(&self.viewport, pointer - drag.start, snap);
        if let (Some(held), [(_, before)], [(_, after)]) =
            (&drag.held, &drag.before[..], &moved[..])
        {
            self.move_points(held, before, after);
        } else {
            let turns = drag.tool == Tool::Rotate && self.previewed_clip().is_some();
            for (index, mut object) in moved {
                let known = &self.document.objects[index];
                if turns {
                    object.rotation = nearest_angles(object.rotation, self.shown(known).rotation);
                }
                object.tracks.clone_from(&known.tracks);
                self.change(index, object);
            }
        }
        self.drag = Some(drag);
    }

    /// Lets go of the held objects, or puts them back.
    pub fn end_drag(&mut self, keep: bool) {
        self.end_stroke(keep);
        let Some(drag) = self.drag.take() else { return };
        if let Some(held) = drag.held {
            self.let_go_of_points(held, keep);
        } else if !keep {
            for ((index, _), original) in drag.before.into_iter().zip(drag.originals) {
                self.document.objects[index] = original;
            }
        }
    }

    /// The keys that work whenever nobody is typing.
    pub fn shortcuts(&mut self, input: &egui::InputState) {
        for event in &input.events {
            let in_graph = self.is_in_graph();
            let in_cue = self.is_in_cue();
            if in_graph && self.graph_shortcut(event) || in_cue && self.cue_shortcut(event) {
                continue;
            }
            if self.is_in_screen() && self.screen_shortcut(event) {
                continue;
            }
            let egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                physical_key,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            if self.sculpt_key(*key) {
                continue;
            }
            if self.mesh_key(*key, *modifiers, input.pointer.latest_pos()) {
                continue;
            }
            if *key == Key::Escape {
                if self.drag.is_some() {
                    self.end_drag(false);
                } else if self.measures() && self.measured.take().is_some() {
                    // The next click starts again.
                } else if self.select_box.take().is_some() {
                    // The box is gone, and everything is still selected.
                } else if self.timeline.is_dragging() {
                    self.end_key_drag(false);
                } else if self.timeline.has_selected_keys() {
                    self.timeline.select_nothing();
                } else if self.esc_closes_screen() && self.leave_screen() {
                    // Only what is over the game is gone.
                } else if self.open_pause_screen() {
                    // The next one stops.
                } else if self.play != Play::Stopped {
                    self.commands.push(Command::Stop);
                } else if self.pictures.is_drawing() {
                    self.commands.push(Command::StopRendering);
                } else if self.piloted().is_some() {
                    self.commands.push(Command::Pilot(None));
                } else {
                    self.commands.push(Command::Select(None));
                }
            } else if let Some(command) = shortcut(*key, *modifiers) {
                self.commands.push(command);
            } else if modifiers.is_none()
                && self.can_edit()
                && self.drag.is_none()
                && !in_graph
                && !in_cue
                && !self.is_in_screen()
            {
                match key {
                    Key::Q => self.tool = Tool::Select,
                    // Otherwise, `walk_keys` sees if it is held to move the view.
                    Key::W
                        if self.editing.is_some()
                            || physical_key.is_some_and(|at| at != Key::W) =>
                    {
                        self.tool = Tool::Move;
                    }
                    Key::E => self.tool = Tool::Rotate,
                    Key::R => self.tool = Tool::Scale,
                    Key::T if self.editing.is_none() => self.tool = Tool::Measure,
                    Key::H => self.commands.push(Command::HideSelected),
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

/// What a key does. The menus show these too.
fn shortcut(key: Key, modifiers: Modifiers) -> Option<Command> {
    let command = modifiers.command || modifiers.ctrl;
    if modifiers.alt {
        return None;
    }
    Some(match (command, modifiers.shift, key) {
        (true, false, Key::N) => Command::NewProject,
        (true, true, Key::N) => Command::Scene(SceneAct::Add),
        (true, false, Key::O) => Command::Open,
        (true, false, Key::S) => Command::Save,
        (true, true, Key::S) => Command::SaveAs,
        (true, false, Key::Comma) => Command::ShowSettings(Page::Render),
        (true, false, Key::Q) => Command::Quit,
        (true, false, Key::Z) => Command::Undo,
        (true, true, Key::Z) => Command::Redo,
        (true, false, Key::D) => Command::Duplicate,
        (true, false, Key::K) => Command::Find,
        (true, false, Key::B) => Command::FoldBelow,
        (true, true, Key::B) => Command::ShowAgents,
        (true, false, Key::A) => Command::SelectAll,
        (true, true, Key::I) => Command::Material(Act::Import(None)),
        (_, false, Key::Delete | Key::Backspace) => Command::Delete,
        (true, true, Key::P) => Command::TogglePilot,
        (false, false, Key::F9) => Command::Screenshot(1),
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

/// False for what other things aren't put on.
fn is_solid(object: &Object) -> bool {
    object.shape != Shape::Decal && !object.shape.is_particles()
}

impl Drag {
    fn apply(&self, viewport: &Viewport, moved: Vec2, snap: bool) -> Vec<(usize, Object)> {
        let mut objects = self.before.clone();
        // One object snaps to the grid itself. Several keep their places to each other.
        let alone = match &self.before[..] {
            [(_, object)] => Some(object),
            _ => None,
        };
        let center = self.center;
        let axis = match self.handle {
            Handle::Axis(index) => Some(index),
            Handle::Middle => None,
        };
        // How far the mouse went along an axis, in lengths of its arrow.
        let part = |axis: Vec3| {
            let length = ARROW * viewport.point_size(center);
            let ends = [Vec3::ZERO, axis * length].map(|end| viewport.project(center + end));
            let along = match ends {
                [Some(from), Some(to)] => to - from,
                _ => Vec2::ZERO,
            };
            // An axis towards the camera is too short to follow.
            (moved.dot(along) / along.length_sq().max(200.0), length)
        };
        match self.tool {
            Tool::Select | Tool::Measure => {}
            Tool::Move => {
                let mut offset = match axis {
                    Some(index) => {
                        let (part, length) = part(Vec3::AXES[index]);
                        Vec3::AXES[index] * part * length
                    }
                    None => {
                        let [right, up] = viewport.camera.film_sides();
                        (right * moved.x - up * moved.y) * viewport.point_size(center)
                    }
                };
                if snap && alone.is_none() {
                    let on_grid = snapped(offset, STEPS[0]);
                    match axis {
                        Some(index) => offset[index] = on_grid[index],
                        None => offset = on_grid,
                    }
                }
                for (_, object) in &mut objects {
                    object.position += offset;
                    // Exactly on the grid, without what adding rounds away.
                    if snap && alone.is_some() {
                        let on_grid = snapped(object.position, STEPS[0]);
                        match axis {
                            Some(index) => object.position[index] = on_grid[index],
                            None => object.position = on_grid,
                        }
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
                let turn = Quat::from_axis_angle(axis, angle);
                for (_, object) in &mut objects {
                    object.set_turn(turn * object.turn());
                    if alone.is_none() {
                        object.position = center + turn * (object.position - center);
                    }
                }
            }
            Tool::Scale => {
                let step = STEPS[2];
                let mut factor = match axis {
                    Some(index) => {
                        let turn = alone.map_or(Quat::IDENTITY, Object::turn);
                        1.0 + part(turn * Vec3::AXES[index]).0
                    }
                    None => 1.0 + (moved.x - moved.y) / 100.0,
                };
                if snap && alone.is_none() {
                    factor = ((factor / step).round() * step).max(step);
                }
                // Nothing can be turned inside out.
                if alone.is_none() {
                    factor = factor.max(0.001);
                }
                for (_, object) in &mut objects {
                    match axis {
                        Some(index) if alone.is_some() => object.scale[index] *= factor,
                        Some(index) => {
                            // A turned object grows along the side that is closest to the axis.
                            let along = (object.turn().inverse() * Vec3::AXES[index]).abs();
                            object.scale[along.max_position()] *= factor;
                            object.position[index] =
                                center[index] + (object.position[index] - center[index]) * factor;
                        }
                        None => {
                            object.scale *= factor;
                            object.position = center + (object.position - center) * factor;
                        }
                    }
                    if snap && alone.is_some() {
                        let on_grid = snapped(object.scale, step).max(Vec3::splat(step));
                        match axis {
                            Some(index) => object.scale[index] = on_grid[index],
                            None => object.scale = on_grid,
                        }
                    }
                    object.scale = object.scale.clamp(Vec3::splat(0.001), Vec3::splat(1e4));
                }
            }
        }
        objects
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
    use crate::document::Body;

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
    fn made_up_pictures_leave_the_screen_enough_drawn_ones() {
        let mut editor = editor();
        (editor.settings.frames, editor.most_frames) = (4, 6);
        let mut shown = |rate, vsync| {
            (editor.refresh_rate, editor.vsync) = (rate, vsync);
            editor.shown_frames()
        };
        assert_eq!(shown(Some(60), true), 2);
        assert_eq!(shown(Some(59), true), 2);
        assert_eq!(shown(Some(24), true), 1);
        assert_eq!(shown(Some(144), true), 4);
        assert_eq!(shown(Some(60), false), 4);
        assert_eq!(shown(None, true), 4);
        editor.most_frames = 1;
        assert_eq!(editor.shown_frames(), 1);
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
    fn nothing_moves_in_a_static_picture() {
        let mut editor = editor();
        editor.set_mode(Mode::PathTraced);
        assert_eq!(editor.mode(), Mode::Realtime, "it can't trace rays");
        assert_eq!(editor.mode_after(), Mode::Static);
        editor.set_mode(Mode::Static);
        assert!(editor.mode() == Mode::Static && !editor.is_path_tracing());
        assert_eq!(editor.mode_after(), Mode::Realtime);
        editor.can_path_trace = true;
        editor.set_mode(Mode::PathTraced);
        run(&mut editor, Command::Play);
        editor.set_mode(Mode::Static);
        assert_eq!((editor.play, editor.mode()), (Play::Paused, Mode::Static));
        run(&mut editor, Command::Step);
        assert_eq!((editor.play, editor.mode()), (Play::Paused, Mode::Static));
        // Playing goes on as before.
        for command in [Command::Pause, Command::Play] {
            editor.set_mode(Mode::Static);
            run(&mut editor, command);
            let now = (editor.play, editor.mode());
            assert_eq!(now, (Play::Playing, Mode::PathTraced));
        }
        run(&mut editor, Command::PlayFullWindow);
        let modes = [(); 3].map(|()| {
            editor.next_mode();
            (editor.mode(), editor.play)
        });
        let expected = [
            (Mode::Static, Play::Paused),
            (Mode::Realtime, Play::Playing),
            (Mode::PathTraced, Play::Playing),
        ];
        assert_eq!(modes, expected);
    }

    #[test]
    fn an_object_can_be_deleted_while_it_is_held() {
        let mut editor = editor();
        editor.selected = vec![editor.document.objects.len() - 1];
        editor.start_drag(Handle::Middle, Pos2::ZERO, false);
        run(&mut editor, Command::Delete);
        let left = editor.document.clone();
        editor.drag_to(pos2(50.0, 0.0), false);
        editor.end_drag(false);
        assert_eq!(editor.document, left);
    }

    #[test]
    fn what_looks_the_same_is_remembered_as_sent() {
        let mut editor = editor();
        editor.take_changed_scene();
        editor.document.objects[1].folder = Some("Walls".into());
        editor.finish_frame(false);
        assert!(editor.take_changed_scene().is_none() && editor.sent == editor.document);
        // Something that is seen waits until the scene is made again.
        editor.document.objects[1].glow = 1.0;
        editor.finish_frame(false);
        assert!(editor.sent != editor.document);
        assert!(editor.take_changed_scene().is_some() && editor.sent == editor.document);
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
        editor.selected = vec![1];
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
        editor.start_drag(handle, from, false);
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
    fn what_fell_is_back_after_stopping() {
        let mut editor = editor();
        editor.document.objects[1].body = Body::Moving;
        editor.document.objects[1].position.y = 5.0;
        editor.finish_frame(false);
        editor.take_changed_scene();
        let height = |scene: Scene| {
            let mut cubes = scene.objects.iter().filter(|object| object.mesh == 1);
            cubes.next().unwrap().transform_at(1.0).w_axis.y
        };
        run(&mut editor, Command::Play);
        let mut scene = editor.take_changed_scene().unwrap();
        let physics = editor.physics.as_mut().unwrap();
        physics.advance(1.0);
        physics.place(&mut scene, 1.0);
        assert!(height(scene) < 1.0);
        run(&mut editor, Command::Stop);
        assert!(editor.physics.is_none());
        assert_eq!(height(editor.take_changed_scene().unwrap()), 5.0);
    }

    #[test]
    fn a_decal_lies_where_it_was_dropped() {
        let mut editor = editor();
        // On the front of the cube, or on the floor.
        editor.document.objects[1].rotation = Vec3::ZERO;
        editor.document.objects[1].turning = 0.0;
        let cube = editor.document.objects[1].position;
        for (place, normal) in [
            (cube + Vec3::new(0.1, 0.1, 0.5), Vec3::Z),
            (Vec3::new(-2.0, 0.0, 1.0), Vec3::Y),
        ] {
            let point = editor.viewport.project(place).unwrap();
            for _ in 0..2 {
                run(&mut editor, Command::Add(Shape::Decal, Some(point)));
                let decal = editor.document.objects.last().unwrap();
                assert!(decal.position.distance(place) < 1e-3);
                assert!((decal.turn() * Vec3::Y).distance(normal) < 1e-2);
            }
            // It can be chosen with a click.
            assert_eq!(editor.pick(point), Some(editor.document.objects.len() - 2));
        }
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
        let model = editor.document.files[0].id;
        run(&mut editor, Command::File(FileAct::Place(model, None)));
        assert_eq!(editor.document.objects.len(), before + 1);
        let object = editor.selected_object().unwrap();
        let low = editor.library.corners(object)[0].y;
        assert!(object.position.y + low >= 0.0);
        run(&mut editor, Command::Undo);
        assert_eq!(editor.document.objects.len(), before);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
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
        assert!(editor.camera == camera && editor.name() == "Demo");
        let copy = editor.document.clone();
        editor.selected = vec![0];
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
    fn several_objects_change_together_and_undo_together() {
        let mut editor = editor();
        let start = editor.document.clone();
        run(&mut editor, Command::Select(Some(1)));
        run(&mut editor, Command::ToggleSelected(2));
        run(&mut editor, Command::ToggleSelected(0));
        run(&mut editor, Command::ToggleSelected(0));
        assert_eq!(editor.selected, [1, 2]);
        let places = |editor: &Editor| [1, 2].map(|i| editor.document.objects[i].position);
        let middle = |[a, b]: [Vec3; 2]| (a + b) / 2.0;
        let before = places(&editor);
        for tool in [Tool::Move, Tool::Rotate, Tool::Scale] {
            editor.tool = tool;
            let from = match editor.arrows() {
                Some((_, ends)) => editor.viewport.project(ends[0]).unwrap(),
                None => editor.ring(1).unwrap()[3],
            };
            let handle = editor.handle_at(from).unwrap();
            editor.start_drag(handle, from, false);
            editor.drag_to(from + egui::vec2(70.0, 20.0), true);
            editor.end_drag(true);
            editor.finish_frame(false);
            let after = places(&editor);
            let (was, is) = (before[1] - before[0], after[1] - after[0]);
            match tool {
                Tool::Move => assert!(is.abs_diff_eq(was, 1e-4) && after != before),
                Tool::Rotate => assert!((is.length() - was.length()).abs() < 1e-4 && is != was),
                _ => assert!(is.x.abs() > was.x.abs() && is.y == was.y),
            }
            if tool != Tool::Move {
                assert!(middle(after).abs_diff_eq(middle(before), 1e-4));
            }
            run(&mut editor, Command::Undo);
            assert!(editor.document == start && !editor.can_undo());
        }
        run(&mut editor, Command::Duplicate);
        assert_eq!(editor.selected, [5, 6]);
        assert_eq!(editor.document.objects[6].name, "Lamp.001");
        run(&mut editor, Command::Delete);
        assert!(editor.document == start && editor.selected.is_empty());
        run(&mut editor, Command::SelectAll);
        run(&mut editor, Command::HideSelected);
        assert!(editor.document.objects.iter().all(|object| object.hidden));
        run(&mut editor, Command::Delete);
        assert!(editor.document.objects.is_empty());
    }

    #[test]
    fn a_box_selects_the_objects_whose_middle_is_in_it() {
        let editor = editor();
        let place = |index: usize| {
            let place = editor.document.objects[index].position;
            editor.viewport.project(place).unwrap()
        };
        let around = |point| Rect::from_center_size(point, Vec2::splat(20.0));
        assert_eq!(editor.objects_in(around(place(1))), [1]);
        let both = Rect::from_two_pos(place(1), place(2)).expand(2.0);
        let found = editor.objects_in(both);
        assert!(found.contains(&1) && found.contains(&2));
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
