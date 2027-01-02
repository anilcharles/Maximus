//! Playing an exported game: see export.rs. This is Maximus too, but it never shows the editor.
//!
//! The game plays as in the full window of the editor. What is different is here: loading it at the start,
//! the menu that Esc opens, and what players choose there, which is remembered for each game.

use std::{
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use egui::{
    Align, Align2, CentralPanel, Color32, CornerRadius, Id, Key, Rect, Sense, Stroke, Ui, Vec2,
    pos2, vec2,
};
use serde::{Deserialize, Serialize};

use crate::{
    camera_ui::{HDR_LIMITS, hdr_limit_text},
    editor::{Command, Editor, Play},
    editor_ui::label_at,
    export::{CODE, FILES, FORMAT, GAME, Game, ICON, PACK, PROJECT},
    game::Memories,
    packed,
    pictures::clean,
    scripts::Built,
    settings::{PRESETS, Settings},
    widgets::{ACCENT, BRIGHT, SOFT, WHOLE, bold, font, name_font, text_in},
    window_target::VIEWPORT,
};

/// So many frames are shown before the game is read, because nothing is drawn while that goes on. The
/// first ones can still be empty.
const FRAMES_BEFORE: u8 = 3;
/// The volume of the whole game goes down to this, in decibels, before it is silent.
const QUIETEST: f32 = -40.0;
const SILENT: f32 = -80.0;
/// In the folder of the player.
const LOG: &str = "log.txt";
const LONGEST_LOG: usize = 4 << 20;
/// One press of a key changes the volume by this much, in percent.
const VOLUME_STEP: u32 = 5;

/// The same for the speed of the mouse, and its limits.
const MOUSE_STEP: u32 = 10;
const MOUSE: [i32; 2] = [10, 400];

const MENU_WIDTH: f32 = 420.0;
const ROW: f32 = 46.0;
const GAP: f32 = 6.0;

/// What a player chose in one game.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    /// A preset. Nothing for what the game comes with.
    pub quality: Option<String>,
    pub windowed: Option<bool>,
    /// In percent.
    pub volume: u32,
    /// How far the camera turns with the mouse, in percent.
    pub mouse_speed: u32,
    /// Moving the mouse up looks down.
    pub mouse_inverted: bool,
    /// The same for the right stick of a controller.
    pub stick_speed: u32,
    pub stick_inverted: bool,
    pub no_vsync: bool,
    /// On screens that can do it.
    pub hdr: bool,
    /// Of `HDR_LIMITS`.
    pub hdr_limit: Option<f32>,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            quality: None,
            windowed: None,
            volume: 100,
            mouse_speed: 100,
            mouse_inverted: false,
            stick_speed: 100,
            stick_inverted: false,
            no_vsync: false,
            hdr: false,
            hdr_limit: None,
        }
    }
}

impl Choices {
    /// What the game gets when the mouse was moved this far.
    pub fn mouse_way(&self, way: [f32; 2]) -> [f32; 2] {
        changed_way(way, self.mouse_speed, self.mouse_inverted)
    }

    /// What the camera gets when the right stick is there.
    pub fn stick_way(&self, way: [f32; 2]) -> [f32; 2] {
        changed_way(way, self.stick_speed, self.stick_inverted)
    }
}

fn changed_way([x, y]: [f32; 2], percent: u32, inverted: bool) -> [f32; 2] {
    let speed = percent as f32 / 100.0;
    let up = if inverted { -speed } else { speed };
    [x * speed, y * up]
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    /// With the frames that were shown since the window opened.
    Loading(u8),
    /// The same on the way to another scene. The one before stays in sight.
    Between(u8),
    Ready,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Pause,
    Settings,
}

/// What a row of the menu does.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Row {
    Continue,
    Settings,
    Quit,
    Quality,
    Volume,
    MouseSpeed,
    Invert,
    StickSpeed,
    InvertStick,
    FullScreen,
    Vsync,
    Hdr,
    HdrLimit,
    Back,
    Again,
}

/// The game that this program plays.
pub struct Player {
    pub game: Game,
    /// Where its files are.
    files: PathBuf,
    /// Where it keeps what belongs to the player.
    folder: Option<PathBuf>,
    pub choices: Choices,
    state: State,
    /// The page of the menu that is open.
    menu: Option<Page>,
    /// If the screen can show what is brighter than white.
    can_hdr: bool,
    /// The row that the keys are at.
    row: usize,
    /// A key has just opened the menu, and must not choose something in it too.
    is_new: bool,
    /// How loud the whole game is without what the player chose, in decibels.
    loudness: Option<f32>,
    /// The scene that comes next, and what is remembered there.
    next: Option<(usize, Memories)>,
}

/// The folder with a game that belongs to this program, if there is one.
pub fn files() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?.canonicalize().ok()?;
    let folder = match cfg!(target_os = "macos") {
        true => program.parent()?.parent()?.join("Resources"),
        false => program.parent()?.into(),
    };
    let files = folder.join(FILES);
    files.join(GAME).is_file().then_some(files)
}

/// Where a game keeps what belongs to the player.
pub fn own_folder(game: &Game) -> Option<PathBuf> {
    let folder = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let home = || folder("HOME").map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        home()?.join("Library/Application Support")
    } else if cfg!(windows) {
        folder("APPDATA")?.into()
    } else {
        let data = folder("XDG_DATA_HOME").map(PathBuf::from);
        data.or_else(|| Some(home()?.join(".local/share")))?
    };
    Some(base.join(place_of(game)))
}

/// What the folders of a game are called, so that two with the same name don't get in each other's way.
pub fn place_of(game: &Game) -> PathBuf {
    // `clean` gives a name to what has none.
    match game.developer.trim().trim_matches('.').is_empty() {
        true => clean(&game.name).into(),
        false => Path::new(&clean(&game.developer)).join(clean(&game.name)),
    }
}

/// Stays below some megabytes, because a script can write something in every step. How the game started
/// and what happened last is kept.
struct ShortLog {
    file: std::fs::File,
    length: usize,
    most: usize,
}

impl Write for ShortLog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.length + bytes.len() > self.most {
            let start = self.length.min(self.most / 16);
            self.file.set_len(start as u64)?;
            self.file.seek(SeekFrom::Start(start as u64))?;
            self.file
                .write_all(b"\n... The log was too long. What was here is gone.\n")?;
            self.length = start;
        }
        self.length += bytes.len();
        self.file.write_all(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// Writes down what happens, because nobody sees it otherwise. The file from the time before stays.
pub fn start_log(folder: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let path = folder.join(LOG);
    let _ = std::fs::rename(&path, folder.join("log-before.txt"));
    let file = ShortLog {
        file: std::fs::File::create(&path)?,
        length: 0,
        most: LONGEST_LOG,
    };
    let mut log = env_logger::Builder::new();
    log.filter_level(log::LevelFilter::Warn)
        .filter_module("maximus", log::LevelFilter::Info)
        .parse_default_env()
        .target(env_logger::Target::Pipe(Box::new(file)));
    if log.try_init().is_err() {
        return Ok(());
    }
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |why| {
        log::error!("{why}");
        usual(why);
    }));
    Ok(())
}

impl Player {
    pub fn open(files: &Path) -> Result<Self, String> {
        let failed = |error: &dyn std::fmt::Display| {
            format!("The game can't start, because its files can't be read: {error}")
        };
        let text = std::fs::read_to_string(files.join(GAME)).map_err(|error| failed(&error))?;
        let game: Game = serde_json::from_str(&text).map_err(|error| failed(&error))?;
        if game.format != FORMAT {
            return Err(failed(&"they belong to another version of the game"));
        }
        Ok(Self {
            game,
            files: files.into(),
            folder: None,
            choices: Choices::default(),
            state: State::Loading(0),
            menu: None,
            row: 0,
            can_hdr: false,
            is_new: false,
            loudness: None,
            next: None,
        })
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// Remembers what the player chooses in this folder, and takes what was chosen before.
    pub fn keep_in(&mut self, folder: Option<PathBuf>) {
        let read = |folder: &PathBuf| std::fs::read_to_string(folder.join("settings.json")).ok();
        let text = folder.as_ref().and_then(read);
        let known = text.and_then(|text| serde_json::from_str(&text).ok());
        self.choices = known.unwrap_or_default();
        self.folder = folder;
    }

    pub fn is_loading(&self) -> bool {
        self.state != State::Ready
    }

    /// Another scene comes next, once it was said that it is being loaded.
    pub fn go_to(&mut self, place: usize, memories: Memories) {
        self.next = Some((place, memories));
        self.state = State::Between(0);
    }

    pub fn is_windowed(&self) -> bool {
        self.choices.windowed.unwrap_or(self.game.windowed)
    }

    /// The picture for the window.
    pub fn icon(&self) -> Option<image::RgbaImage> {
        let icon = image::open(self.files.join(ICON)).ok()?;
        Some(icon.into_rgba8())
    }

    /// How it is drawn.
    fn settings(&self) -> Settings {
        let chosen = self.choices.quality.as_deref();
        let chosen = chosen.and_then(|name| Settings::parse(name).ok());
        chosen
            .or_else(|| Settings::remembered(&self.game.quality))
            .unwrap_or_default()
    }

    /// Writes down what the player chose. Without it, everything still works.
    fn remember(&self) {
        let Some(folder) = &self.folder else { return };
        let write = || {
            std::fs::create_dir_all(folder)?;
            let part = folder.join("settings.json.part");
            std::fs::write(&part, serde_json::to_string_pretty(&self.choices)?)?;
            std::fs::rename(&part, folder.join("settings.json"))
        };
        if let Err(error) = write() {
            log::warn!("could not remember the settings: {error}");
        }
    }

    fn rows(&self) -> &'static [Row] {
        match self.menu {
            Some(Page::Settings) => &[
                Row::Quality,
                Row::Volume,
                Row::MouseSpeed,
                Row::Invert,
                Row::StickSpeed,
                Row::InvertStick,
                Row::FullScreen,
                Row::Vsync,
                Row::Hdr,
                Row::HdrLimit,
                Row::Back,
            ],
            _ => &[Row::Continue, Row::Settings, Row::Quit],
        }
    }

    /// What a row says at its right end.
    fn value(&self, row: Row) -> Option<String> {
        let on = |on: bool| Some(if on { "On" } else { "Off" }.to_string());
        match row {
            Row::Quality => Some(match &self.choices.quality {
                Some(name) => crate::editor_ui::capitalized(name),
                None => "Recommended".into(),
            }),
            Row::Volume => Some(format!("{}%", self.choices.volume)),
            Row::MouseSpeed => Some(format!("{}%", self.choices.mouse_speed)),
            Row::Invert => on(self.choices.mouse_inverted),
            Row::StickSpeed => Some(format!("{}%", self.choices.stick_speed)),
            Row::InvertStick => on(self.choices.stick_inverted),
            Row::FullScreen => on(!self.is_windowed()),
            Row::Vsync => on(!self.choices.no_vsync),
            Row::Hdr | Row::HdrLimit if !self.can_hdr => Some("Not on this screen".into()),
            Row::Hdr => on(self.choices.hdr),
            Row::HdrLimit => Some(hdr_limit_text(self.choices.hdr_limit)),
            _ => None,
        }
    }
}

impl Row {
    fn name(self) -> &'static str {
        match self {
            Self::Continue => "Continue",
            Self::Settings => "Settings",
            Self::Quit => "Quit Game",
            Self::Quality => "Quality",
            Self::Volume => "Volume",
            Self::MouseSpeed => "Mouse Speed",
            Self::Invert => "Invert Mouse",
            Self::StickSpeed => "Controller Speed",
            Self::InvertStick => "Invert Controller",
            Self::FullScreen => "Full Screen",
            Self::Vsync => "VSync",
            Self::Hdr => "HDR",
            Self::HdrLimit => "HDR Highlights",
            Self::Back => "Back",
            Self::Again => "Start Again",
        }
    }
}

/// How much louder or quieter a part of the full volume is, in decibels.
fn decibels(percent: u32) -> f32 {
    match percent {
        0 => SILENT,
        // Even steps sound even this way.
        percent => QUIETEST * (1.0 - percent.min(100) as f32 / 100.0),
    }
}

impl Editor {
    /// Lets this program be a game.
    pub fn become_player(&mut self, player: Player) {
        self.settings = player.settings();
        self.vsync = !player.choices.no_vsync;
        self.hdr = player.choices.hdr;
        self.hdr_limit = player.choices.hdr_limit;
        self.full_window = true;
        self.show_frame_rate = false;
        self.show_grid = false;
        self.show_start = false;
        self.player = Some(Box::new(player));
    }

    /// If the menu of the exported game has the keys and the controller.
    pub fn is_player_menu_open(&self) -> bool {
        let player = self.player.as_ref();
        player.is_some_and(|player| player.menu.is_some() || self.alert.is_some())
    }

    /// If a game plays that isn't in the editor, and nothing is in front of it.
    pub fn is_player_busy(&self) -> bool {
        let is_open = (self.player.as_ref()).is_some_and(|player| player.menu.is_none());
        is_open && self.alert.is_none() && self.play == Play::Playing
    }

    /// Reads the game, and starts with its first scene.
    fn load_player(&mut self) -> Result<(), String> {
        let Some(player) = &self.player else {
            return Ok(());
        };
        let (files, name) = (player.files.clone(), player.game.name.clone());
        let broken = |error: &dyn std::fmt::Display| {
            format!(
                "The files of the game can't be read, so it has to be downloaded or copied again.\n{error}"
            )
        };
        let pack = files.join(PACK);
        packed::mount(&pack).map_err(|error| broken(&format!("{}: {error}", pack.display())))?;
        let missing = self.show_file(&files.join(PROJECT), None, &name);
        let missing = missing.map_err(|error| broken(&error))?;
        if !missing.is_empty() {
            return Err(broken(&missing.join("\n")));
        }
        let code = files.join(CODE);
        if packed::is_file(&code) {
            let code = packed::read(&code).map_err(|error| broken(&error))?;
            let built = Built::read(&self.document.scripts, &code)?;
            self.builds.take(built);
        }
        self.set_player_volume();
        self.start(true);
        self.pause_behind_others();
        Ok(())
    }

    /// It doesn't take the mouse from another program that is in front by now.
    fn pause_behind_others(&mut self) {
        if (self.window.as_ref()).is_some_and(|window| !window.has_focus()) {
            self.open_player_menu();
        }
    }

    /// Goes on in the next scene, once the person knows that it is being loaded.
    fn load_next_scene(&mut self) {
        let Some(player) = &mut self.player else {
            return;
        };
        player.state = State::Ready;
        if let Some((place, memories)) = player.next.take() {
            self.play = Play::Playing;
            self.play_on(place, memories);
            self.pause_behind_others();
        }
    }

    /// The group of the Mixer that has all others in it gets louder or quieter.
    fn set_player_volume(&mut self) {
        let Some(player) = &mut self.player else {
            return;
        };
        let mixer = std::sync::Arc::make_mut(&mut self.document.mixer);
        if let Some(all) = mixer.groups.first_mut() {
            let own = *player.loudness.get_or_insert(all.volume);
            all.volume = own + decibels(player.choices.volume);
        }
    }

    /// Esc, or the window isn't in front any more.
    pub fn open_player_menu(&mut self) {
        let can = self.is_player_busy();
        // A game can have a menu of its own.
        if can && (self.overlay.takes_input() || self.open_pause_screen()) {
            return;
        }
        if let Some(player) = self.player.as_mut().filter(|_| can) {
            (player.menu, player.row) = (Some(Page::Pause), 0);
            self.play = Play::Paused;
            self.walk.halt();
            self.flying = false;
            self.grabbed = false;
            if let Some(game) = &mut self.game {
                game.input.clear();
            }
        }
    }

    /// The settings, for a screen of the game. Only in an exported one.
    pub fn open_player_settings(&mut self) -> bool {
        let Some(player) = &mut self.player else {
            return false;
        };
        (player.menu, player.row) = (Some(Page::Settings), 0);
        player.is_new = true;
        self.play = Play::Paused;
        true
    }

    fn close_player_menu(&mut self) {
        if let Some(player) = &mut self.player {
            (player.menu, player.row) = (None, 0);
        }
        self.play = Play::Playing;
        // Without scripts there is only a place to walk through. A screen of the game may still be open.
        self.grab_after_screens(true);
        self.flying = self.game.is_none() && !self.overlay.takes_input();
    }

    /// Goes back one page, or opens the menu.
    pub fn player_esc(&mut self) {
        match self.player.as_mut().and_then(|player| player.menu) {
            _ if self.alert.is_some() => {}
            None if self.overlay.takes_input() => drop(self.leave_screen()),
            None => self.open_player_menu(),
            Some(Page::Pause) => self.close_player_menu(),
            Some(Page::Settings) => self.press_player_row(Row::Back, 1),
        }
    }

    pub fn toggle_player_screen(&mut self) {
        if let Some(player) = &mut self.player {
            player.choices.windowed = Some(!player.is_windowed());
            player.remember();
            self.commands.push(Command::ToggleFullscreen);
        }
    }

    /// `by` is -1 for the value before, and 1 for the next one.
    fn press_player_row(&mut self, row: Row, by: i32) {
        let Some(player) = &mut self.player else {
            return;
        };
        match row {
            Row::Continue => self.close_player_menu(),
            Row::Settings => (player.menu, player.row) = (Some(Page::Settings), 0),
            // A screen of the game opened the settings, and is still behind them.
            Row::Back if self.overlay.takes_input() => self.close_player_menu(),
            Row::Back => (player.menu, player.row) = (Some(Page::Pause), 1),
            Row::Quit => self.commands.push(Command::Quit),
            Row::Again => {
                player.menu = None;
                player.state = State::Loading(0);
                self.alert = None;
                self.end_play();
            }
            Row::Quality => {
                // What the game comes with is the one before the first.
                let chosen = player.choices.quality.as_deref();
                let known = PRESETS.iter().position(|(name, _)| Some(*name) == chosen);
                let count = PRESETS.len() as i32 + 1;
                let next = (known.map_or(0, |known| known as i32 + 1) + by).rem_euclid(count);
                let next = (next as usize).checked_sub(1);
                player.choices.quality = next.map(|next| PRESETS[next].0.into());
                self.settings = player.settings();
                player.remember();
            }
            Row::Volume => {
                let volume = player.choices.volume as i32 + by * VOLUME_STEP as i32;
                player.choices.volume = volume.clamp(0, 100) as u32;
                player.remember();
                self.set_player_volume();
            }
            Row::MouseSpeed | Row::StickSpeed => {
                let choices = &mut player.choices;
                let speed = match row {
                    Row::MouseSpeed => &mut choices.mouse_speed,
                    _ => &mut choices.stick_speed,
                };
                let next = *speed as i32 + by * MOUSE_STEP as i32;
                *speed = next.clamp(MOUSE[0], MOUSE[1]) as u32;
                player.remember();
            }
            Row::InvertStick => {
                player.choices.stick_inverted = !player.choices.stick_inverted;
                player.remember();
            }
            Row::Invert => {
                player.choices.mouse_inverted = !player.choices.mouse_inverted;
                player.remember();
            }
            Row::FullScreen => self.toggle_player_screen(),
            Row::Vsync => {
                player.choices.no_vsync = !player.choices.no_vsync;
                self.vsync = !player.choices.no_vsync;
                player.remember();
            }
            Row::Hdr | Row::HdrLimit if !self.can_hdr => {}
            Row::HdrLimit => {
                let known = HDR_LIMITS
                    .iter()
                    .position(|one| *one == player.choices.hdr_limit);
                let next = known.unwrap_or(0) as i32 + by;
                let next = next.rem_euclid(HDR_LIMITS.len() as i32) as usize;
                player.choices.hdr_limit = HDR_LIMITS[next];
                self.hdr_limit = player.choices.hdr_limit;
                player.remember();
            }
            Row::Hdr => {
                player.choices.hdr = !player.choices.hdr;
                self.hdr = player.choices.hdr;
                player.remember();
            }
        }
    }

    /// Draws the game and what is in front of it.
    pub fn show_player(&mut self, ui: &mut Ui) {
        if let Some(player) = &mut self.player {
            player.can_hdr = self.can_hdr;
        }
        if let Some(Player {
            state: State::Loading(shown),
            ..
        }) = self.player.as_deref_mut()
        {
            *shown += 1;
            if *shown > FRAMES_BEFORE {
                if let Some(player) = &mut self.player {
                    player.state = State::Ready;
                }
                if let Err(error) = self.load_player() {
                    self.fail(error);
                }
            }
        }
        if let Some(Player {
            state: State::Between(shown),
            ..
        }) = self.player.as_deref_mut()
        {
            *shown += 1;
            if *shown > FRAMES_BEFORE {
                self.load_next_scene();
            }
        }
        // The system can change it too, such as the green button on a Mac.
        let full = self.window.as_ref().map(|window| window.fullscreen());
        if let (Some(full), Some(player)) = (full, &mut self.player)
            && player.menu.is_some()
            && full.is_some() == player.is_windowed()
        {
            player.choices.windowed = Some(full.is_none());
        }
        CentralPanel::no_frame().show(ui, |ui| {
            let rect = ui.max_rect();
            self.set_viewport(rect);
            let player = self.player.as_ref();
            if player.is_some_and(|player| matches!(player.state, State::Loading(_))) {
                self.player_loading(ui, rect);
                return;
            }
            ui.painter().image(VIEWPORT, rect, WHOLE, Color32::WHITE);
            self.paint_game_text(ui, rect);
            self.show_screens(ui, rect);
            if self
                .player
                .as_ref()
                .is_some_and(|player| player.is_loading())
            {
                let corner = rect.right_bottom() - vec2(24.0, 20.0);
                label_at(ui, corner, Align2::RIGHT_BOTTOM, "Loading…");
                ui.request_repaint();
            }
            if let Some(problem) = self.alert.clone() {
                // The game can't go on, so there is nothing to continue.
                self.grabbed = false;
                self.flying = false;
                self.player_menu(ui, rect, &[Row::Again, Row::Quit], Some(&problem));
            } else if let Some(player) = self.player.as_ref().filter(|player| player.menu.is_some())
            {
                let rows = player.rows();
                self.player_menu(ui, rect, rows, None);
            }
        });
    }

    fn player_loading(&self, ui: &Ui, rect: Rect) {
        ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
        let name = self.player.as_ref().map_or("", |player| &player.game.name);
        let middle = Rect::from_center_size(rect.center(), vec2(rect.width() - 40.0, 50.0));
        text_in(ui, middle, Align::Center, name, name_font(34.0), BRIGHT);
        let below = middle.translate(vec2(0.0, 44.0));
        text_in(ui, below, Align::Center, "Loading…", font(16.0), SOFT);
        ui.request_repaint();
    }

    /// The rows are chosen with the mouse, or with the arrow keys and Enter.
    fn player_menu(&mut self, ui: &mut Ui, rect: Rect, rows: &[Row], problem: Option<&str>) {
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_black_alpha(165));
        let Some(player) = &mut self.player else {
            return;
        };
        player.row = player.row.min(rows.len() - 1);
        // Holding it does nothing more.
        let is_enter = |event: &egui::Event| {
            matches!(
                event,
                egui::Event::Key {
                    key: Key::Enter | Key::Space,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if !modifiers.alt
            )
        };
        let (up, down, left, right, enter) = ui.input(|input| {
            let pressed = |keys: &[Key]| keys.iter().any(|key| input.key_pressed(*key));
            (
                pressed(&[Key::ArrowUp, Key::W]),
                pressed(&[Key::ArrowDown, Key::S]),
                pressed(&[Key::ArrowLeft, Key::A]),
                pressed(&[Key::ArrowRight, Key::D]),
                input.events.iter().any(is_enter),
            )
        });
        let enter = enter && !std::mem::take(&mut player.is_new);
        let count = rows.len();
        if up {
            player.row = (player.row + count - 1) % count;
        } else if down {
            player.row = (player.row + 1) % count;
        }
        let width = MENU_WIDTH.min(rect.width() - 40.0);
        let problem = problem.map(|text| {
            let mut text = format!("The game had to stop.\n{text}");
            if let Some(folder) = &player.folder {
                text += &format!("\n\nMore is in {}", folder.join(LOG).display());
            }
            ui.painter().layout(text, font(15.0), SOFT, width)
        });
        let above = problem.as_ref().map_or(0.0, |text| text.size().y + 18.0);
        let high = 64.0 + above + count as f32 * (ROW + GAP);
        let left_edge = rect.center().x - width / 2.0;
        let mut top = (rect.center().y - high / 2.0).max(rect.top() + 12.0);
        let line = Rect::from_min_size(pos2(left_edge, top), vec2(width, 48.0));
        let name = player.game.name.clone();
        text_in(ui, line, Align::Min, &name, name_font(30.0), BRIGHT);
        top += 64.0;
        if let Some(text) = problem {
            ui.painter().galley(pos2(left_edge, top), text, SOFT);
            top += above;
        }
        let moved = ui.input(|input| input.pointer.delta() != Vec2::ZERO);
        let mut press = None;
        for (index, &row) in rows.iter().enumerate() {
            let at = pos2(left_edge, top + index as f32 * (ROW + GAP));
            let place = Rect::from_min_size(at, vec2(width, ROW));
            let response = ui.interact(place, Id::unique(("player row", index)), Sense::click());
            // A mouse that lies still doesn't take the row away from the keys.
            if response.hovered() && moved {
                player.row = index;
            }
            let is_here = player.row == index;
            let fill = match is_here {
                true => ACCENT,
                false => Color32::from_black_alpha(140),
            };
            let painter = ui.painter();
            painter.rect_filled(place, CornerRadius::same(4), fill);
            let inner = place.shrink2(vec2(16.0, 0.0));
            text_in(ui, inner, Align::Min, row.name(), bold(17.0), BRIGHT);
            let value = player.value(row);
            if let Some(value) = &value {
                let color = if is_here { Color32::WHITE } else { SOFT };
                let (back, next) = (inner.with_min_x(inner.right() - 170.0), inner);
                text_in(ui, next, Align::Max, "›", bold(20.0), color);
                text_in(ui, back, Align::Min, "‹", bold(20.0), color);
                let middle = back.shrink2(vec2(18.0, 0.0));
                text_in(ui, middle, Align::Center, value, font(16.0), color);
            }
            if is_here {
                let line = Stroke::new(1.0, Color32::from_white_alpha(40));
                let inside = egui::StrokeKind::Inside;
                ui.painter()
                    .rect_stroke(place, CornerRadius::same(4), line, inside);
            }
            let has_value = value.is_some();
            if response.clicked() {
                // The left half of a value goes back.
                let point = response.interact_pointer_pos().unwrap_or(place.center());
                let goes_back = has_value && point.x < inner.right() - 85.0;
                let goes_back = goes_back && point.x > inner.right() - 185.0;
                press = Some((row, if goes_back { -1 } else { 1 }));
            } else if is_here && (enter || has_value && right) {
                press = Some((row, 1));
            } else if is_here && has_value && left {
                press = Some((row, -1));
            }
        }
        if let Some((row, by)) = press {
            self.press_player_row(row, by);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::{files_in, tests::exported};
    use egui::{Event, Modifiers, RawInput};

    fn draw(editor: &mut Editor, context: &egui::Context, events: Vec<Event>) {
        let input = RawInput {
            events,
            ..Default::default()
        };
        let mut output = context.run_ui(input, |ui| {
            editor.show(ui);
        });
        output.textures_delta.clear();
        editor.time += 1.0 / 60.0;
        editor.go_on_playing();
        editor.finish_frame(false);
    }

    fn press(editor: &mut Editor, context: &egui::Context, key: Key) {
        for pressed in [true, false] {
            let event = Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            draw(editor, context, vec![event]);
        }
    }

    fn shown(editor: &Editor) -> &str {
        editor.game.as_ref().map_or("", |game| game.shown())
    }

    #[test]
    fn an_exported_game_plays_and_never_shows_the_editor() {
        let (folder, place) = exported("played");
        let own = folder.join("player");
        let mut player = Player::open(&files_in(&place)).unwrap();
        assert_eq!(place_of(&player.game), Path::new("My- Game"));
        player.game.developer = "Studio".into();
        assert_eq!(place_of(&player.game), Path::new("Studio/My- Game"));
        player.keep_in(Some(own.clone()));
        assert!(!player.is_windowed());
        let mut editor = Editor::new(Some(Settings::default()), None);
        editor.become_player(player);
        let context = egui::Context::default();
        crate::widgets::apply_style(&context);
        for _ in 0..=FRAMES_BEFORE {
            assert_eq!(editor.play, Play::Stopped);
            draw(&mut editor, &context, Vec::new());
        }
        assert_eq!(editor.alert, None);
        assert_eq!((editor.play, editor.grabbed), (Play::Playing, true));
        assert_eq!(editor.title(), "My: Game");
        // It begins with the first scene, although the second one was open.
        assert_eq!(shown(&editor), "First 1");
        for _ in 0..16 {
            draw(&mut editor, &context, Vec::new());
        }
        assert_eq!(shown(&editor), "Second 2");

        // Esc stops nothing for good.
        editor.let_go_of_mouse();
        assert_eq!((editor.play, editor.grabbed), (Play::Paused, false));
        editor.player_esc();
        assert_eq!((editor.play, editor.grabbed), (Play::Playing, true));

        editor.open_player_menu();
        press(&mut editor, &context, Key::ArrowDown);
        press(&mut editor, &context, Key::Enter);
        press(&mut editor, &context, Key::ArrowRight);
        press(&mut editor, &context, Key::ArrowDown);
        press(&mut editor, &context, Key::ArrowLeft);
        press(&mut editor, &context, Key::ArrowDown);
        press(&mut editor, &context, Key::ArrowLeft);
        press(&mut editor, &context, Key::ArrowDown);
        press(&mut editor, &context, Key::Enter);
        assert_eq!(editor.settings.preset(), Some(PRESETS[0].0));
        assert!(editor.document.mixer.groups[0].volume < 0.0);
        let player = editor.player.as_ref().unwrap();
        assert_eq!(player.choices.mouse_way([10.0, 10.0]), [9.0, -9.0]);
        // What was chosen is there the next time.
        let mut again = Player::open(&files_in(&place)).unwrap();
        again.keep_in(Some(own));
        let expected = Choices {
            quality: Some(PRESETS[0].0.into()),
            volume: 95,
            mouse_speed: 90,
            mouse_inverted: true,
            ..Default::default()
        };
        assert_eq!(again.choices, expected);

        // Nobody is asked about unsaved changes.
        editor.commands.push(Command::Quit);
        assert_eq!(editor.run_commands(), [crate::editor::Request::Quit]);

        // What goes wrong is said in the game, which can start again.
        editor.player_esc();
        editor.player_esc();
        editor.fail("broken".into());
        press(&mut editor, &context, Key::Enter);
        for _ in 0..FRAMES_BEFORE {
            draw(&mut editor, &context, Vec::new());
        }
        assert_eq!(editor.alert, None);
        assert!(editor.is_player_busy() && !shown(&editor).is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_long_log_keeps_its_start_and_its_end() {
        let path = std::env::temp_dir().join(format!("maximus-log-{}", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        let (length, most) = (0, 1600);
        let mut log = ShortLog { file, length, most };
        for line in 0..1000 {
            log.write_all(format!("line {line}\n").as_bytes()).unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("line 0\n") && text.ends_with("line 999\n"));
        assert!(text.contains("too long") && text.len() < 1700);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_volume_ends_in_silence() {
        assert_eq!(decibels(100), 0.0);
        assert!(decibels(50) < decibels(55));
        assert_eq!(decibels(0), SILENT);
    }
}
