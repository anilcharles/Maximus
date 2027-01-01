//! What can be done with code files, and how the editor plays a scene that has some.
//!
//! code_ui.rs draws all this, scripts.rs compiles the files and game.rs runs them.

use std::path::{Path, PathBuf};

use glam::{Quat, Vec3, vec3};

use crate::{
    document::{Body, Document, Object, Shape},
    editor::{Below, Command, Editor, Level, Play, View},
    file_window::Purpose,
    game::Game,
    material_editor::Asset,
    physics::{self, Physics},
    scripts::{AttachedScript, Outcome, PLAYER, Problem, Start},
    solid::{SMOOTH, SharedSolid, Solid},
};

pub const CODE_FILES: (&str, &[&str]) = ("Rust code", &["rs"]);
/// Nobody writes this much. It is a wrong file.
const LARGEST_FILE: u64 = 1 << 20;

/// Everything that can be done with code. Files are named by their id, and objects by their place in
/// the list.
#[derive(Clone, PartialEq, Debug)]
pub enum CodeAct {
    /// Makes a file, without opening it. Objects can get its script at once.
    New(Vec<usize>, Start),
    /// Asks for a file.
    Import,
    ImportFile(PathBuf),
    Rename(u32, String),
    Duplicate(u32),
    /// Also takes its script from all objects.
    Delete(u32),
    /// Shows a file in a tab.
    Open(u32),
    Close(u32),
    /// Shows a problem in the code.
    GoTo(u32, usize),
    Attach(Vec<usize>, u32),
    /// Adds a figure that walks, with a camera that follows.
    AddPlayer,
    /// Adds a figure that hunts the player.
    AddEnemy,
    /// Makes this object what the keys move, with the same code.
    MakePlayer(usize),
    /// Downloads what Rust needs for code files.
    SetUp,
    /// Compiles again, after something outside of Maximus changed.
    TryAgain,
}

/// The open code files.
#[derive(Default)]
pub struct CodeTabs {
    pub open: Vec<u32>,
    /// The one that is seen instead of the scene.
    pub shown: Option<u32>,
    /// The line that should be seen next, from 1 on.
    pub line: Option<usize>,
    /// Text for the place where the cursor is.
    pub insert: Option<&'static str>,
}

impl CodeTabs {
    /// Forgets what is no longer there.
    pub fn check(&mut self, document: &Document) {
        let has = |id: &u32| document.script(*id).is_some();
        self.open.retain(has);
        self.shown = self.shown.filter(has);
    }
}

impl Document {
    /// Gives objects a script, with everything as the code says. Those that have it keep theirs.
    pub fn attach(&mut self, objects: &[usize], script: u32) -> Result<(), String> {
        let file = self.script(script);
        let file = file.ok_or_else(|| format!("There is no code file {script}."))?;
        if file.is_game() {
            return Err(format!(
                "{} has the rules of the game. They run by themselves and go on no object.",
                file.file()
            ));
        }
        for &index in objects {
            let object = self.objects.get_mut(index).ok_or("No such object.")?;
            if !object.scripts.iter().any(|given| given.script == script) {
                object.scripts.push(AttachedScript {
                    script,
                    values: Default::default(),
                });
            }
        }
        Ok(())
    }

    /// Deletes a code file, and takes its script from all objects.
    pub fn delete_script(&mut self, id: u32) {
        self.scripts.retain(|script| script.id != id);
        for object in &mut self.objects {
            object.scripts.retain(|given| given.script != id);
        }
    }

    /// The ready-made player and its code, which is added only once. Its feet are at `floor`.
    /// Returns its place in the list.
    pub fn add_player(&mut self, floor: Vec3) -> Result<usize, String> {
        let index = self.add_figure("Player", [0.12, 0.3, 0.52], floor);
        self.make_player(index)?;
        Ok(index)
    }

    /// An enemy that hunts the player. It gets the first code file with an enemy, or a new one.
    pub fn add_enemy(&mut self, floor: Vec3) -> Result<usize, String> {
        self.renew_player();
        let known = self.scripts.iter().find(|script| script.is_enemy());
        let known = known.map(|script| script.id);
        let start = Start::Enemy;
        let script = known.unwrap_or_else(|| self.add_script_from(start.name(), Err(start)));
        let index = self.add_figure("Enemy", [0.5, 0.1, 0.07], floor);
        self.attach(&[index], script)?;
        Ok(index)
    }

    /// The ready-made player of older scenes can't be hurt. If nobody changed it, it gets today's
    /// code.
    fn renew_player(&mut self) {
        for script in &mut self.scripts {
            if script.code == OLD_PLAYER {
                std::sync::Arc::make_mut(script).code = PLAYER.into();
            }
        }
    }

    fn add_figure(&mut self, name: &str, color: [f32; 3], floor: Vec3) -> usize {
        let mut figure = Object::new(Shape::Cube);
        figure.name = name.into();
        figure.mesh = Some(SharedSolid::new(walker()));
        figure.body = Body::Moving;
        figure.mass = 70.0;
        figure.color = color;
        figure.roughness = 0.5;
        figure.position = floor + Vec3::Y * HALF_FIGURE;
        self.add(vec![figure]);
        self.objects.len() - 1
    }

    /// Lets the keys move an object, such as a character from a file.
    pub fn make_player(&mut self, index: usize) -> Result<(), String> {
        self.renew_player();
        let object = self.objects.get(index).ok_or("No such object.")?;
        let is_player = self.is_player(object);
        let object = &mut self.objects[index];
        object.body = Body::Moving;
        object.mass = 70.0;
        if is_player {
            return Ok(());
        }
        let known = self.scripts.iter().find(|script| script.code == PLAYER);
        let known = known.map(|script| script.id);
        let script = known.unwrap_or_else(|| self.add_script("player", Some(PLAYER)));
        self.attach(&[index], script)
    }

    /// Whether an object has the code that lets the keys move it.
    pub fn is_player(&self, object: &Object) -> bool {
        let mut scripts = object.scripts.iter();
        scripts.any(|own| {
            let script = self.script(own.script);
            // Somebody may have changed it.
            script.is_some_and(|script| script.code.contains("impl Script for Player "))
        })
    }
}

/// The ready-made player before it had health.
const OLD_PLAYER: &str = include_str!("player_script_old.rs");

const HALF_FIGURE: f32 = 0.9;

/// A simple figure, as high as a person. Its visor shows which way it looks.
fn walker() -> Solid {
    const SIDES: u32 = 24;
    const RINGS: u32 = 6;
    const RADIUS: f32 = 0.32;
    let mut points = Vec::new();
    let mut faces = Vec::new();
    // From the bottom to the top, both ends as half a ball.
    for ring in 0..=2 * RINGS + 1 {
        let is_top = ring > RINGS;
        let step = if is_top { ring - 1 } else { ring };
        let up = (step as f32 / RINGS as f32 - 1.0) * std::f32::consts::FRAC_PI_2;
        let middle = (HALF_FIGURE - RADIUS) * if is_top { 1.0 } else { -1.0 };
        for side in 0..SIDES {
            let around = side as f32 / SIDES as f32 * std::f32::consts::TAU;
            let out = Quat::from_rotation_y(around) * Vec3::Z * up.cos().max(0.02);
            points.push((out + Vec3::Y * up.sin()) * RADIUS + Vec3::Y * middle);
        }
    }
    let rings = 2 * RINGS + 2;
    for ring in 0..rings - 1 {
        for side in 0..SIDES {
            let next = (side + 1) % SIDES;
            let [a, b] = [side, next].map(|side| ring * SIDES + side);
            faces.push(vec![a, b, b + SIDES, a + SIDES]);
        }
    }
    faces.push((0..SIDES).rev().collect());
    faces.push((0..SIDES).map(|side| (rings - 1) * SIDES + side).collect());
    // The visor, which reaches a little into the head.
    let first = points.len() as u32;
    for z in [-0.4, -0.15] {
        for (x, y) in [(-0.2, 0.5), (0.2, 0.5), (0.2, 0.68), (-0.2, 0.68)] {
            points.push(vec3(x, y, z));
        }
    }
    let sides = [
        [3, 2, 1, 0],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    faces.extend(sides.map(|side| side.map(|point| first + point).to_vec()));
    Solid {
        points,
        faces,
        smooth: SMOOTH,
    }
}

impl Editor {
    pub fn code_act(&mut self, act: CodeAct) {
        self.commands.push(Command::Code(act));
    }

    /// Does something for the person, and shows them if it went wrong.
    pub fn run_code_act(&mut self, act: CodeAct) {
        if let Err(error) = self.code_act_now(act) {
            self.fail(error);
        }
    }

    fn code_act_now(&mut self, act: CodeAct) -> Result<(), String> {
        match act {
            CodeAct::New(objects, start) => {
                let folder = self.seen_asset_folder();
                let id = (self.document).add_script_from(start.name(), Err(start));
                self.document.script_mut(id)?.folder = folder;
                // The rules of the game are on no object.
                if !objects.is_empty() {
                    self.document.attach(&objects, id)?;
                }
                // Its tab opens when it is double clicked, as with any file.
                if objects.is_empty() {
                    self.show_code_file(id);
                }
            }
            CodeAct::Import => self.ask_for_file(Purpose::Code),
            CodeAct::ImportFile(path) => {
                let (name, code) = read_code(&path)?;
                let id = self.document.add_script(&name, Some(&code));
                self.document.script_mut(id)?.folder = self.seen_asset_folder();
                self.say(Level::Info, format!("Imported {}", path.display()));
                self.show_code_file(id);
            }
            CodeAct::Rename(id, name) => {
                let name = self.document.free_script_name(&name, Some(id));
                self.document.script_mut(id)?.name = name;
            }
            CodeAct::Duplicate(id) => {
                let known = self.document.script_mut(id)?.clone();
                let copy = self.document.add_script(&known.name, Some(&known.code));
                self.document.script_mut(copy)?.folder = known.folder;
                self.show_code_file(copy);
            }
            CodeAct::Delete(id) => {
                self.document.delete_script(id);
                self.codes.check(&self.document);
                self.materials.check(&self.document);
            }
            CodeAct::Open(id) => self.open_code(id)?,
            CodeAct::GoTo(id, line) => {
                self.open_code(id)?;
                self.codes.line = Some(line);
            }
            CodeAct::Close(id) => {
                let place = self.codes.open.iter().position(|open| *open == id);
                self.codes.open.retain(|open| *open != id);
                if self.codes.shown == Some(id) {
                    self.codes.shown = None;
                    let last = self.codes.open.len().saturating_sub(1);
                    let next = place.and_then(|place| self.codes.open.get(place.min(last)));
                    if let Some(&next) = next {
                        self.open_code(next)?;
                    }
                }
            }
            CodeAct::Attach(objects, id) => self.document.attach(&objects, id)?,
            CodeAct::AddPlayer | CodeAct::AddEnemy => {
                let mut player = Object::new(Shape::Cube);
                player.scale = vec3(0.7, 2.0 * HALF_FIGURE, 0.7);
                let place = self.free_place(&player, None);
                let floor = place - Vec3::Y * HALF_FIGURE;
                let index = match act {
                    CodeAct::AddPlayer => self.document.add_player(floor)?,
                    _ => self.document.add_enemy(floor)?,
                };
                self.show_viewport();
                self.run_now(Command::Select(Some(index)));
            }
            CodeAct::MakePlayer(index) => {
                let object = self.document.objects.get_mut(index);
                let object = object.ok_or("No such object.")?;
                if object.animator.is_none() {
                    // A scene from before there were animations.
                    object.animator = self.library.usual_animator(object);
                }
                self.document.make_player(index)?;
            }
            CodeAct::SetUp => {
                self.say(Level::Info, "Downloading what Rust needs for code files");
                self.builds.set_up();
            }
            CodeAct::TryAgain => self.builds.forget(),
        }
        Ok(())
    }

    /// Shows a new file in the assets.
    fn show_code_file(&mut self, id: u32) {
        self.choose(Asset::Code(id));
        self.open_below(Below::Assets);
        self.searches[1].clear();
    }

    fn open_code(&mut self, id: u32) -> Result<(), String> {
        if self.document.script(id).is_none() {
            return Err("There is no such code file.".into());
        }
        if !self.codes.open.contains(&id) {
            self.codes.open.push(id);
        }
        self.editing = None;
        self.materials.shown = None;
        self.codes.shown = Some(id);
        self.end_drag(false);
        self.timeline.select_nothing();
        Ok(())
    }

    /// What is wrong with the code as it is now.
    pub fn problems(&self) -> &[Problem] {
        match self.builds.outcome(&self.document.scripts) {
            Some(Outcome::Broken(problems)) => problems,
            _ => &[],
        }
    }

    /// Gives the scripts that the scene needs to play, if it has any. An error means that it can't
    /// play now: it waits for the compiler, or the person was told what is wrong.
    pub fn prepare_game(&mut self, full_window: bool) -> Result<Option<Game>, ()> {
        let has_waited = self.waits_to_play.take().is_some();
        if self.example.is_some() {
            return Ok(None);
        }
        if !self.document.has_running_scripts() {
            let shown = self.codes.shown.and_then(|id| self.document.script(id));
            // What moves or is heard without code can still be played.
            let moves = |object: &Object| {
                !object.tracks.is_empty()
                    || object.motion().is_some()
                    || object.sound.as_ref().is_some_and(|own| own.sound.is_some())
                    || !object.hidden
                        && (object.body == Body::Moving
                            || object.sway > 0.0
                            || (object.animator.as_ref()).is_some_and(|own| !own.clip.is_empty())
                            || matches!(
                                object.shape,
                                Shape::Smoke | Shape::Dust | Shape::Sparks | Shape::Water
                            ))
            };
            let shown = shown.filter(|_| !self.document.objects.iter().any(moves));
            if let Some(file) = shown.map(|script| script.file()) {
                self.fail(format!(
                    "{file} is on no object yet, so it would do nothing.\nPress Choose Object above \
                     the code, and then Play."
                ));
                return Err(());
            }
            if !self.document.scripts.is_empty() {
                let text = "No object has a script, so no code runs. Select an object and choose \
                            Add Script in the Inspector.";
                self.say(Level::Warning, text);
            }
            return Ok(None);
        }
        let last = self.builds.outcome(&self.document.scripts);
        if !has_waited && last.is_some_and(Outcome::may_be_over) {
            // Rust may have been installed since.
            self.builds.forget();
        }
        let scripts = &self.document.scripts;
        let game = match self.builds.outcome(scripts) {
            None => {
                self.waits_to_play = Some(full_window);
                return Err(());
            }
            Some(Outcome::Ready(built)) => {
                Game::new(&self.document, &self.library, built, self.camera)
            }
            Some(outcome) => Err(outcome.error(scripts).unwrap_or_default()),
        };
        game.map(Some).map_err(|error| {
            self.fail(format!("The game can't start.\n{error}"));
            let first = self.problems().first();
            let place = first.and_then(|problem| Some((problem.script?, problem.line)));
            if let Some((script, line)) = place {
                self.run_code_act(CodeAct::GoTo(script, line));
            }
        })
    }

    /// Everything that goes on by itself while there is code: compiling it, and the game. Call for
    /// every frame.
    pub fn go_on_playing(&mut self) {
        if self.example.is_none() && !self.show_start {
            let waits = self.waits_to_play.is_some();
            self.builds.go_on(&self.document.scripts, waits);
        }
        match self.builds.take_setup() {
            Some(Ok(())) => self.say(Level::Info, "Rust is ready for code files"),
            Some(Err(error)) => self.fail(format!("Rust could not be set up: {error}")),
            None => {}
        }
        if let Some(full_window) = self.waits_to_play
            && (self.builds.outcome(&self.document.scripts).is_some()
                || !self.document.has_running_scripts())
        {
            self.start(full_window);
        }
        if self.play != Play::Stopped {
            self.step_game();
        }
    }

    /// Lets physics and the scripts go on until the time that is shown.
    fn step_game(&mut self) {
        let before = self.game.as_ref().map(Game::time);
        if let Some(game) = &mut self.game {
            game.see(self.camera);
        }
        physics::advance(&mut self.physics, &mut self.game, self.time);
        let Some(game) = &mut self.game else { return };
        self.changed |= game.take_changed();
        let has_moved = before != Some(game.time()) || self.play == Play::Playing;
        if let Some(physics) = &self.physics
            && has_moved
            && game.moves_camera()
        {
            self.camera = game.camera(physics, self.time);
            self.view = View::Perspective;
        }
        let (restarts, error) = (game.restarts(), game.take_error());
        for (level, text) in game.take_said() {
            self.say(level, text);
        }
        if let Some(error) = error {
            self.play = Play::Paused;
            self.let_go_of_mouse();
            self.full_window = false;
            self.fail(format!("The game stopped.\n{error}"));
        } else if restarts {
            self.restart_game();
        }
    }

    fn restart_game(&mut self) {
        let camera = self.camera_before_play();
        let Some(Outcome::Ready(built)) = self.builds.outcome(&self.document.scripts) else {
            return;
        };
        match Game::new(&self.document, &self.library, built, camera) {
            Ok(mut game) => {
                if let Some(old) = &mut self.game {
                    // What is held stays held.
                    game.input.held = std::mem::take(&mut old.input.held);
                }
                self.physics = Physics::new(&self.document, &self.library);
                self.hearing.clear();
                self.game = Some(game);
                self.time = 0.0;
                self.changed = true;
            }
            Err(error) => self.fail(error),
        }
    }

    /// If the keys are for the scripts. Those that the editor needs all the same are kept from them.
    pub fn gives_keys_to_game(&self) -> bool {
        self.game.is_some() && self.play == Play::Playing && !self.flying && !self.is_asking()
    }

    /// Esc in the game. In the full window, there is nothing else to do with the mouse.
    pub fn let_go_of_mouse(&mut self) {
        if std::mem::take(&mut self.grabbed) {
            if let Some(game) = &mut self.game {
                game.input.held.clear();
            }
            if self.full_window {
                self.stop();
            }
        }
    }

    /// The hidden mouse was moved, which turns the camera.
    pub fn move_mouse(&mut self, x: f32, y: f32) {
        if let Some(game) = self.game.as_mut().filter(|_| self.grabbed) {
            if self.play == Play::Playing {
                game.input.mouse[0] += x;
                game.input.mouse[1] += y;
                self.camera.look(x, y);
            }
        } else {
            self.look(x, y);
        }
    }
}

/// The name and the text of a code file.
pub fn read_code(path: &Path) -> Result<(String, String), String> {
    let failed = |error: String| format!("Could not import {}: {error}", path.display());
    let size = std::fs::metadata(path).map_err(|error| failed(error.to_string()))?;
    if size.len() > LARGEST_FILE {
        return Err(failed("it is too large for code".into()));
    }
    let code = std::fs::read_to_string(path).map_err(|error| failed(error.to_string()))?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    Ok((name.into_owned(), code.replace("\r\n", "\n")))
}
