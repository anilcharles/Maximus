//! Saving pictures of the scene: screenshots of the viewport, and the render queue.
//!
//! The editor decides what to draw. window_target.rs draws it, a little in every frame.

use std::{
    collections::VecDeque,
    path::{MAIN_SEPARATOR, Path, PathBuf},
    time::Instant,
};

use egui::ColorImage;
use glam::UVec2;
use serde::{Deserialize, Serialize};

use crate::{
    camera::Camera,
    document::Object,
    editor::{Editor, Level},
    editor_ui::grouped,
    path_settings::{Method, PathSettings},
    renderer::Frame,
};

/// How pictures are made and where they go, which is the same for all of them.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Output {
    /// As it was typed, so it can start with ~.
    pub folder: String,
    /// The name of a file, with {scene}, {camera}, {width} and {height} in it.
    pub format: String,
    /// In pixels. The height follows from the filmback of each camera.
    pub width: u32,
    pub path_traced: bool,
    /// The paths of light for each pixel.
    pub samples: u32,
    /// How many times as large as the viewport a screenshot is.
    pub times: u32,
    /// Puts the date and time in the names of screenshots.
    pub dated: bool,
}

impl Default for Output {
    fn default() -> Self {
        Self {
            folder: format!("~{MAIN_SEPARATOR}Pictures{MAIN_SEPARATOR}Maximus"),
            format: "{scene}_{camera}".into(),
            width: 1920,
            path_traced: true,
            samples: 1024,
            times: 4,
            dated: true,
        }
    }
}

/// The widths that a picture can have.
pub const WIDTHS: std::ops::RangeInclusive<u32> = 16..=8192;
/// The most times that a screenshot can be larger than the viewport.
pub const MOST_TIMES: u32 = 8;

impl Output {
    pub fn folder(&self) -> PathBuf {
        full_path(&self.folder)
    }

    /// The name of the file for a camera's picture, without its ending.
    pub fn name_for(&self, scene: &str, camera: &Object) -> String {
        let name = (self.format)
            .replace("{width}", &self.width.to_string())
            .replace("{height}", &camera.picture_height(self.width).to_string());
        // The names come last, because they could have such words in them, too.
        let parts = name.split("{scene}");
        let parts: Vec<_> = parts
            .map(|part| part.replace("{camera}", &camera.name))
            .collect();
        clean(&parts.join(scene))
    }
}

pub fn home() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = std::env::var_os(name).filter(|home| !home.is_empty());
    home.map(PathBuf::from)
}

/// A path as it is typed. It can start with ~ for the home folder.
pub fn full_path(typed: &str) -> PathBuf {
    let typed = Path::new(typed.trim());
    match (typed.strip_prefix("~"), home()) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => typed.into(),
    }
}

/// A name that a file can have on every system.
pub fn clean(name: &str) -> String {
    let allowed = |letter: char| !letter.is_control() && !"/\\:*?\"<>|".contains(letter);
    let name: String = name
        .chars()
        .map(|letter| if allowed(letter) { letter } else { '-' })
        .collect();
    let mut name = name.trim().trim_end_matches('.');
    // Systems allow 255 bytes, and there is a number and an ending to come.
    while name.len() > 200 {
        let (last, _) = name.char_indices().next_back().unwrap_or_default();
        name = name[..last].trim_end();
    }
    if name.is_empty() { "Picture" } else { name }.into()
}

/// The first of "name.png", "name (2).png" and so on that `is_free` accepts.
pub fn free_file<T>(
    folder: &Path,
    name: &str,
    is_free: impl Fn(&Path) -> Option<T>,
) -> (PathBuf, T) {
    let mut number = 1;
    loop {
        let path = folder.join(match number {
            1 => format!("{name}.png"),
            _ => format!("{name} ({number}).png"),
        });
        if let Some(found) = is_free(&path) {
            return (path, found);
        }
        number += 1;
    }
}

/// Where the light in a picture comes from.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Source {
    Realtime,
    PathTraced(PathSettings),
    /// What the viewport shows, from this pixel on.
    Viewport(UVec2),
}

impl Source {
    /// For a picture of everything around. Other methods look for what they know of a place in the
    /// picture before, where a usual camera would show it.
    fn around(self) -> Self {
        match self {
            Self::PathTraced(paths) => Self::PathTraced(PathSettings {
                method: Method::BruteForce,
                ..paths
            }),
            other => other,
        }
    }
}

/// A picture to draw and save.
#[derive(Clone)]
pub struct Still {
    pub frame: Frame,
    pub size: UVec2,
    pub source: Source,
    pub folder: PathBuf,
    /// Without its ending. A file that is already there is kept, so it can get a number.
    pub name: String,
}

/// A picture that was saved.
pub struct Saved {
    pub path: PathBuf,
    pub size: UVec2,
    /// A small copy, for the editor to show.
    pub small: ColorImage,
}

/// The same in the editor.
pub struct Shot {
    pub path: PathBuf,
    pub size: UVec2,
    /// The camera's name, and how it was drawn.
    pub camera: String,
    pub about: String,
    pub small: ColorImage,
    pub texture: Option<egui::TextureHandle>,
}

/// A camera in the render queue, by its place in the document.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Job {
    pub camera: usize,
    pub ticked: bool,
}

/// What the render queue shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Queue,
    Rendering,
    Finished,
}

#[derive(Default)]
pub struct Pictures {
    pub output: Output,
    pub screen: Option<Screen>,
    pub jobs: Vec<Job>,
    /// The camera in the queue that is shown.
    pub chosen: Option<usize>,
    /// The window that asks how large a screenshot should be.
    pub asks_size: bool,
    /// The pictures that are still to be drawn, with the names of their cameras.
    waiting: VecDeque<(String, Still)>,
    /// What is being drawn now.
    current: Option<(String, Still)>,
    /// How far the current one is: samples so far, and all.
    pub progress: (u32, u32),
    /// The cameras that are rendered.
    pub names: Vec<String>,
    /// The pictures of them so far, and which one is shown at the end.
    pub shots: Vec<Shot>,
    pub shown: usize,
    failed: bool,
    /// The last screenshot, and since when it is shown.
    pub screenshot: Option<(Shot, Instant)>,
    /// How wide and high a picture can be on this graphics card.
    pub largest: u32,
    /// The window's pixels for each point.
    pub scale: f32,
}

impl Pictures {
    pub fn new(output: Output) -> Self {
        Self {
            output,
            ..Self::default()
        }
    }

    pub fn is_drawing(&self) -> bool {
        self.current.is_some() || !self.waiting.is_empty()
    }

    /// What to draw next, if nothing is being drawn.
    pub fn next(&mut self) -> Option<Still> {
        if self.current.is_some() {
            return None;
        }
        self.progress = (0, 0);
        self.current = self.waiting.pop_front();
        self.current.as_ref().map(|(_, still)| still.clone())
    }

    /// What is being drawn, unless it was called off.
    pub fn current(&self) -> Option<&Still> {
        self.current.as_ref().map(|(_, still)| still)
    }

    /// Call when another scene is opened: its cameras have nothing to do with these.
    pub fn forget_scene(&mut self) {
        self.jobs.clear();
        self.chosen = None;
        self.shots.clear();
        self.screen = None;
        self.asks_size = false;
        self.waiting.clear();
        self.current = None;
    }

    /// See `Editor::follow_cameras`.
    pub fn follow_cameras(&mut self, place: &impl Fn(usize) -> Option<usize>) {
        self.jobs
            .retain_mut(|job| place(job.camera).inspect(|now| job.camera = *now).is_some());
        self.chosen = self.chosen.and_then(place);
    }
}

impl Editor {
    /// The size of a screenshot in pixels, and the camera that sees it.
    pub fn screenshot_frame(&self, times: u32) -> (UVec2, Camera) {
        let size = |rect: egui::Rect| {
            let size = rect.size() * self.pictures.scale.max(0.1);
            let size = UVec2::new(size.x.round() as u32, size.y.round() as u32);
            size.max(UVec2::ONE) * times
        };
        let piloted = self.piloted().and_then(|index| self.camera_at(index));
        match (self.picture_frame(), piloted) {
            (Some(frame), Some(camera)) => (size(frame), camera.as_camera()),
            _ => (size(self.viewport.rect), self.camera),
        }
    }

    /// Saves what the viewport shows, without the grid and the handles.
    pub fn take_screenshot(&mut self, times: u32) {
        if self.pictures.is_drawing() {
            return;
        }
        let times = times.clamp(1, MOST_TIMES);
        let (size, camera) = self.screenshot_frame(times);
        let source = match self.path_samples.filter(|_| self.is_path_tracing()) {
            None => Source::Realtime,
            // It is there already, with all the samples so far. Behind a material or code, it is not
            // drawn, and may show what was applied since.
            Some((1.., _)) if times == 1 && !self.is_tab_open() => {
                let frame = self.picture_frame().unwrap_or(self.viewport.rect);
                let corner = (frame.min - self.viewport.rect.min) * self.pictures.scale;
                Source::Viewport(UVec2::new(corner.x.round() as u32, corner.y.round() as u32))
            }
            Some((samples, _)) => self.still_paths(samples.clamp(64, 1024)),
        };
        let output = &self.pictures.output;
        let name = if output.dated {
            let now = jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H.%M.%S");
            format!("{} {now}", self.shown_scene())
        } else {
            format!("{} Screenshot", self.shown_scene())
        };
        let still = Still {
            frame: self.still_frame(camera),
            size,
            source,
            folder: output.folder(),
            name: clean(&name),
        };
        self.pictures.waiting.push_back((String::new(), still));
    }

    /// Light is followed as in the viewport. Only the denoiser for pictures that stand still is used.
    fn still_paths(&self, samples: u32) -> Source {
        Source::PathTraced(
            PathSettings {
                samples,
                denoise: false,
                ..self.path_settings
            }
            .checked(),
        )
    }

    fn still_frame(&self, camera: Camera) -> Frame {
        Frame {
            camera,
            time: self.shown_time(),
            settings: self.settings,
            grid: false,
        }
    }

    /// What the cameras see that are shown in the window now, and how many pixels each gets.
    pub fn preview_frames(&self, pixels_per_point: f32) -> Vec<(Frame, UVec2)> {
        // The nodes of a material can be in their place.
        if !self.is_scene_seen() {
            return Vec::new();
        }
        let shown = self.previews.iter().filter_map(|&(index, place)| {
            let camera = self.camera_at(index)?;
            let size = place.size() * pixels_per_point;
            let size = UVec2::new(size.x.round() as u32, size.y.round() as u32);
            Some((self.still_frame(camera.as_camera()), size))
        });
        shown.collect()
    }

    /// Opens the render queue with all cameras, or with only one of them ticked.
    pub fn show_queue(&mut self, only: Option<usize>) {
        if self.pictures.is_drawing() {
            return;
        }
        let known = std::mem::take(&mut self.pictures.jobs);
        let ticked = |camera| {
            let before = known.iter().find(|job| job.camera == camera);
            only.map_or(before.is_none_or(|job| job.ticked), |only| only == camera)
        };
        let jobs = self.cameras().map(|(camera, _)| Job {
            camera,
            ticked: ticked(camera),
        });
        self.pictures.jobs = jobs.collect();
        self.pictures.chosen =
            only.or(self.selected_camera())
                .or(self.pictures.jobs.first().map(|job| job.camera));
        self.pictures.asks_size = false;
        self.pictures.screenshot = None;
        self.pictures.screen = Some(Screen::Queue);
    }

    /// If pictures from cameras are path traced.
    pub fn renders_path_traced(&self) -> bool {
        self.pictures.output.path_traced && self.can_path_trace
    }

    /// Saves a picture from each of these cameras, one after the other.
    pub fn render(&mut self, cameras: &[usize]) {
        self.render_like(cameras, &self.pictures.output.clone());
    }

    /// The same, without changing the person's choices.
    pub fn render_like(&mut self, cameras: &[usize], output: &Output) {
        if self.pictures.is_drawing() {
            return;
        }
        let traced = self.still_paths(output.samples);
        let source = match output.path_traced && self.can_path_trace {
            true => traced,
            false => Source::Realtime,
        };
        let width = output.width.clamp(*WIDTHS.start(), *WIDTHS.end());
        let mut cameras: Vec<_> = (cameras.iter())
            .filter_map(|&index| self.camera_at(index))
            .collect();
        if cameras.iter().any(|camera| camera.panorama) && !self.can_path_trace {
            self.alert = Some(format!(
                "360° pictures are always path traced. {}",
                crate::path_settings::NEEDED
            ));
            cameras.retain(|camera| !camera.panorama);
            if cameras.is_empty() {
                return;
            }
        }
        let cameras = cameras.into_iter();
        let stills = cameras.map(|camera| {
            let still = Still {
                frame: self.still_frame(camera.as_picture()),
                size: UVec2::new(width, camera.picture_height(width)),
                source: match camera.panorama {
                    true => traced.around(),
                    false => source,
                },
                folder: output.folder(),
                name: output.name_for(&self.shown_scene(), &camera),
            };
            (camera.name, still)
        });
        let stills: VecDeque<_> = stills.collect();
        if stills.is_empty() {
            return self.say(Level::Warning, "There is no camera to render from.");
        }
        let pictures = &mut self.pictures;
        pictures.names = stills.iter().map(|(name, _)| name.clone()).collect();
        pictures.shots.clear();
        pictures.shown = 0;
        pictures.failed = false;
        pictures.waiting = stills;
        pictures.screen = Some(Screen::Rendering);
    }

    /// The pictures that are finished stay.
    pub fn stop_rendering(&mut self) {
        if !self.pictures.is_drawing() {
            return;
        }
        self.pictures.waiting.clear();
        let (samples, enough) = self.pictures.progress;
        if self.pictures.current.is_some() && samples >= enough {
            // It is being written to its file.
            return;
        }
        self.pictures.current = None;
        if self.pictures.screen == Some(Screen::Rendering) {
            self.pictures.screen = Some(Screen::Queue);
            let (saved, all) = (self.pictures.shots.len(), self.pictures.names.len());
            let text = match saved {
                0 => "Stopped rendering. No picture was saved.".into(),
                _ => format!("Stopped rendering. Pictures saved: {saved} of {all}."),
            };
            self.say(Level::Info, text);
        }
    }

    /// Call when the current picture was saved, or could not be.
    pub fn finish_still(&mut self, result: Result<Saved, String>) {
        let Some((camera, still)) = self.pictures.current.take() else {
            return;
        };
        match result {
            Ok(Saved { path, size, small }) => {
                self.say(Level::Info, format!("Saved {}", path.display()));
                let how = match still.source {
                    Source::Realtime => "realtime".into(),
                    Source::PathTraced(paths) => {
                        format!("path traced, {} samples", grouped(paths.samples))
                    }
                    Source::Viewport(_) => "path traced".into(),
                };
                let shot = Shot {
                    path,
                    size,
                    camera,
                    about: format!("{} x {} pixels, {how}", size.x, size.y),
                    small,
                    texture: None,
                };
                if self.pictures.screen == Some(Screen::Rendering) {
                    self.pictures.shots.push(shot);
                } else {
                    self.pictures.screenshot = Some((shot, Instant::now()));
                }
            }
            Err(error) => {
                // The others would most likely fail in the same way.
                self.pictures.waiting.clear();
                self.pictures.failed = true;
                self.fail(format!("The picture could not be saved: {error}"));
            }
        }
        let pictures = &mut self.pictures;
        if pictures.waiting.is_empty() && pictures.screen == Some(Screen::Rendering) {
            pictures.screen = Some(match pictures.failed {
                true => Screen::Queue,
                false => Screen::Finished,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cameras::Filmback,
        document::Shape,
        editor::{Command, Play},
        material_editor::Act,
    };

    fn editor() -> Editor {
        let mut editor = Editor::new(None, None);
        editor.pictures.scale = 2.0;
        editor.pictures.output.folder = "somewhere".into();
        editor.set_viewport(egui::Rect::from_min_size(
            egui::pos2(10.0, 20.0),
            egui::vec2(800.0, 600.0),
        ));
        editor
    }

    fn run(editor: &mut Editor, command: Command) {
        editor.commands.push(command);
        editor.run_commands();
        editor.finish_frame(false);
    }

    fn saved(still: &Still) -> Result<Saved, String> {
        Ok(Saved {
            path: still.folder.join(format!("{}.png", still.name)),
            size: still.size,
            small: ColorImage::default(),
        })
    }

    #[test]
    fn names_become_files_on_every_system() {
        assert_eq!(clean(" a/b: \"c\"? "), "a-b- -c--");
        assert_eq!(clean("..."), "Picture");
        assert_eq!(clean(""), "Picture");
        assert!(clean(&"ä".repeat(300)).len() <= 200);
        let mut camera = Object::new(Shape::Camera);
        camera.name = "Front {width}".into();
        camera.filmback = Filmback::Square;
        let output = Output {
            format: "{scene}_{camera}_{width}x{height}{other}".into(),
            ..Output::default()
        };
        let name = output.name_for("My {camera} scene", &camera);
        assert_eq!(name, "My {camera} scene_Front {width}_1920x1920{other}");
    }

    #[test]
    fn a_screenshot_behind_a_material_is_path_traced_anew() {
        let mut editor = editor();
        run(&mut editor, Command::New);
        editor.can_path_trace = true;
        editor.path_tracing = true;
        editor.path_samples = Some((10, 1024));
        let taken = |editor: &mut Editor| {
            editor.take_screenshot(1);
            let (_, still) = editor
                .pictures
                .waiting
                .pop_front()
                .expect("it was asked for");
            still.source
        };
        assert!(matches!(taken(&mut editor), Source::Viewport(_)));
        run(&mut editor, Command::Material(Act::New(Vec::new())));
        let id = editor.document.materials[0].id;
        run(&mut editor, Command::Material(Act::Open(id)));
        assert!(editor.is_material_open());
        assert!(matches!(taken(&mut editor), Source::PathTraced(_)));
    }

    #[test]
    fn files_that_are_there_are_kept() {
        let taken = ["a.png", "a (2).png"];
        let is_free = |path: &Path| {
            let name = path.file_name().unwrap().to_str().unwrap();
            (!taken.contains(&name)).then_some(())
        };
        let (path, ()) = free_file(Path::new("folder"), "a", is_free);
        assert_eq!(path, Path::new("folder").join("a (3).png"));
    }

    #[test]
    fn a_screenshot_is_as_large_as_the_viewport() {
        let mut editor = editor();
        run(&mut editor, Command::Screenshot(3));
        let still = editor.pictures.next().unwrap();
        assert_eq!(still.size, UVec2::new(4800, 3600));
        assert_eq!(still.source, Source::Realtime);
        assert!(!still.frame.grid);
        // Only one at a time.
        run(&mut editor, Command::Screenshot(1));
        assert!(editor.pictures.next().is_none());
        editor.finish_still(saved(&still));
        assert!(editor.pictures.screenshot.is_some());
        assert!(!editor.pictures.is_drawing());
    }

    #[test]
    fn a_screenshot_of_a_piloted_camera_is_its_picture() {
        let mut editor = editor();
        run(&mut editor, Command::Add(Shape::Camera, None));
        let index = editor.selected[0];
        run(&mut editor, Command::Pilot(Some(index)));
        run(&mut editor, Command::Screenshot(1));
        let still = editor.pictures.next().unwrap();
        let aspect = still.size.x as f32 / still.size.y as f32;
        assert!((aspect - 16.0 / 9.0).abs() < 0.01);
        assert!(still.frame.camera == editor.camera_at(index).unwrap().as_camera());
    }

    #[test]
    fn screenshots_also_work_while_playing_and_in_examples() {
        let mut editor = editor();
        run(&mut editor, Command::Play);
        assert_eq!(editor.play, Play::Playing);
        run(&mut editor, Command::Screenshot(1));
        let still = editor.pictures.next().unwrap();
        editor.finish_still(saved(&still));
        run(&mut editor, Command::OpenExample("city"));
        run(&mut editor, Command::Screenshot(1));
        assert!(editor.pictures.next().is_some());
    }

    #[test]
    fn the_queue_renders_what_is_ticked() {
        let mut editor = editor();
        for _ in 0..3 {
            run(&mut editor, Command::Add(Shape::Camera, None));
        }
        let cameras: Vec<_> = editor.cameras().map(|(index, _)| index).collect();
        run(&mut editor, Command::ShowQueue(Some(cameras[1])));
        let ticked = |editor: &Editor| {
            let jobs = editor.pictures.jobs.iter();
            jobs.filter(|job| job.ticked).count()
        };
        assert_eq!((editor.pictures.jobs.len(), ticked(&editor)), (3, 1));
        run(&mut editor, Command::Render(cameras.clone()));
        for number in 0..3 {
            assert_eq!(editor.pictures.screen, Some(Screen::Rendering));
            let still = editor.pictures.next().unwrap();
            assert_eq!(still.size, UVec2::new(1920, 1080));
            assert!(editor.pictures.next().is_none());
            editor.finish_still(saved(&still));
            assert_eq!(editor.pictures.shots.len(), number + 1);
        }
        assert_eq!(editor.pictures.screen, Some(Screen::Finished));
        // The queue still knows its cameras after one of them is gone.
        run(&mut editor, Command::Select(Some(cameras[0])));
        run(&mut editor, Command::Delete);
        assert_eq!(
            editor.pictures.jobs[0],
            Job {
                camera: cameras[0],
                ticked: true
            }
        );
        assert_eq!(editor.pictures.jobs.len(), 2);
    }

    #[test]
    fn rendering_can_be_stopped() {
        let mut editor = editor();
        run(&mut editor, Command::Add(Shape::Camera, None));
        let index = editor.selected[0];
        run(&mut editor, Command::Render(vec![index, index]));
        let still = editor.pictures.next().unwrap();
        editor.finish_still(saved(&still));
        editor.pictures.next().unwrap();
        editor.pictures.progress = (3, 64);
        run(&mut editor, Command::StopRendering);
        assert!(!editor.pictures.is_drawing() && editor.pictures.next().is_none());
        assert_eq!(editor.pictures.screen, Some(Screen::Queue));
        // What arrives too late is nobody's picture.
        editor.finish_still(Err("too late".into()));
        assert!(editor.alert.is_none());
    }

    #[test]
    fn a_picture_of_everything_around_is_path_traced() {
        let mut editor = editor();
        editor.can_path_trace = true;
        editor.pictures.output.path_traced = false;
        let index = editor.document.objects.len();
        let mut camera = Object::new(Shape::Camera);
        camera.panorama = true;
        editor.document.objects.push(camera);
        editor.render(&[index]);
        let still = editor.pictures.next().unwrap();
        assert_eq!(still.size.x, still.size.y * 2);
        assert!(still.frame.camera.is_panorama());
        assert!(matches!(still.source, Source::PathTraced(_)));
        // The viewport shows what is in front of it.
        assert!(!editor.camera_at(index).unwrap().as_camera().is_panorama());
        editor.pictures.forget_scene();
        editor.can_path_trace = false;
        editor.render(&[index]);
        assert!(!editor.pictures.is_drawing() && editor.alert.is_some());
    }
}
