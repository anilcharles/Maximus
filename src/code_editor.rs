//! What can be done with code files, and how the editor plays a scene that has some.
//!
//! code_ui.rs draws all this, scripts.rs compiles the files and game.rs runs them.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use glam::{Vec2, Vec3, vec3};

use crate::{
    camera::SENSITIVITY,
    controllers::look_way,
    document::{Body, Document, Object, Shape},
    editor::{Below, Command, Editor, Level, Play, View},
    figures::{HALF_FIGURE, figure, person},
    file_window::Purpose,
    game::{Game, Memories, Stage, number_of_scene},
    material_editor::Asset,
    physics::{self, Physics},
    scripts::{AttachedScript, Outcome, PLAYER, Problem, Start},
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
    /// Adds an object of this kind, such as an enemy or a door.
    Add(Start),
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
    /// Gives the scene another name. Games that were saved under the old one still find it.
    pub fn rename(&mut self, name: String) {
        self.number = Some(self.lasting_number());
        self.name = name;
    }

    /// What saved games know the scene by.
    pub fn lasting_number(&self) -> u64 {
        self.number.unwrap_or_else(|| number_of_scene(&self.name))
    }

    /// A number that no other scene has, also none that had the same name once.
    pub fn take_new_number(&mut self) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_nanos());
        self.number = Some(number_of_scene(&format!("{} {now}", self.name)));
    }

    /// Gives objects a script, with everything as the code says. Those that have it keep theirs.
    pub fn attach(&mut self, objects: &[usize], script: u32) -> Result<(), String> {
        let file = self.script(script);
        let file = file.ok_or_else(|| format!("There is no script {script}."))?;
        if file.is_game() {
            return Err(format!(
                "{} has the rules of the game. They run by themselves and go on no object.",
                file.file()
            ));
        }
        for &index in objects {
            let object = self.objects.get_mut(index).ok_or("No such object.")?;
            if !object.has_script(script) {
                object.scripts.push(AttachedScript::new(script));
            }
        }
        Ok(())
    }

    /// Deletes a code file, and takes its script from all objects, also from the reusable ones.
    pub fn delete_script(&mut self, id: u32) {
        self.scripts.retain(|script| script.id != id);
        self.rules_off.retain(|known| *known != id);
        for object in &mut self.objects {
            object.scripts.retain(|given| given.script != id);
        }
        for known in &mut self.reusables {
            if known.object.has_script(id) {
                let object = &mut Arc::make_mut(known).object;
                object.scripts.retain(|given| given.script != id);
            }
        }
    }

    /// Lets rules of the game run in this scene, or not.
    pub fn set_rules(&mut self, id: u32, run: bool) {
        self.rules_off.retain(|known| *known != id);
        if !run {
            self.rules_off.push(id);
            self.rules_off.sort_unstable();
        }
    }

    /// The ready-made player and its code, which is added only once. Its feet are at `floor`.
    /// Returns its place in the list.
    pub fn add_player(&mut self, floor: Vec3) -> Result<usize, String> {
        self.add(vec![person("Player", [0.12, 0.3, 0.52], floor)]);
        let index = self.objects.len() - 1;
        self.make_player(index)?;
        Ok(index)
    }

    /// An object of a kind, which is ready to play. It gets the first code file with that kind, or a new
    /// one. Returns its place in the list, or nothing for what is no object of the scene: something to
    /// shoot is only brought in by scripts, so it becomes a reusable object.
    pub fn add_kind(&mut self, kind: Start, floor: Vec3) -> Result<Option<usize>, String> {
        self.renew_player();
        let known = self.scripts.iter().find(|script| script.is_kind(kind));
        let known = known.map(|script| script.id);
        let script = known.unwrap_or_else(|| self.add_script_from(kind.name(), Err(kind)));
        let mut object = figure(kind, floor);
        object.scripts.push(AttachedScript::new(script));
        if kind == Start::Projectile {
            self.add_reusable(&object.name.clone(), &object, None);
            return Ok(None);
        }
        // It would bring nothing.
        let brings = figure(Start::Enemy, Vec3::ZERO).name;
        if kind == Start::Spawner
            && self.reusable_called(&brings).is_none()
            && !self.objects.iter().any(|object| object.name == brings)
        {
            let enemy = self.add_kind(Start::Enemy, Vec3::ZERO)?;
            self.save_reusable(enemy.expect("an enemy is an object"))?;
            self.objects.pop();
        }
        self.add(vec![object]);
        Ok(Some(self.objects.len() - 1))
    }

    /// The ready-made player of older scenes can't be hurt or doesn't collapse. If nobody changed it, it
    /// gets today's code.
    fn renew_player(&mut self) {
        for script in &mut self.scripts {
            if OLD_PLAYERS.contains(&script.code.as_str()) {
                Arc::make_mut(script).code = PLAYER.into();
            }
        }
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

/// The ready-made player before it had health, before it collapsed, before it knew controllers, before
/// health bars could show its health, and before it swam.
const OLD_PLAYERS: [&str; 5] = [
    include_str!("player_script_old.rs"),
    include_str!("player_script_health.rs"),
    include_str!("player_script_keys.rs"),
    include_str!("player_script_controllers.rs"),
    include_str!("player_script_water.rs"),
];

/// How far the stick turns the camera in one second, to the side and up, in radians.
const STICK_TURNS: Vec2 = Vec2::new(3.2, 2.0);

/// How far a mouse would have to move to turn the camera like the stick does in this time.
pub fn stick_turn(stick: [f32; 2], dt: f32) -> [f32; 2] {
    let [x, y] = look_way(stick);
    (Vec2::new(x, -y) * STICK_TURNS * dt / SENSITIVITY).to_array()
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

    /// Deletes a code file, and closes its tab.
    pub fn delete_code(&mut self, id: u32) {
        self.document.delete_script(id);
        self.codes.check(&self.document);
        self.materials.check(&self.document);
    }

    fn code_act_now(&mut self, act: CodeAct) -> Result<(), String> {
        match act {
            CodeAct::New(objects, start) => {
                let folder = self.seen_asset_folder();
                let id = (self.document).add_script_from(start.name(), Err(start));
                self.document.script_mut(id)?.folder = folder;
                // The rules of the game are on no object.
                if objects.is_empty() {
                    // Its tab opens when it is double clicked, as with any file.
                    self.show_code_file(id);
                } else {
                    self.document.attach(&objects, id)?;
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
            CodeAct::Delete(id) => self.delete_code(id),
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
            CodeAct::AddPlayer | CodeAct::Add(_) => {
                let usual = match act {
                    CodeAct::Add(kind) => figure(kind, Vec3::ZERO),
                    _ => person("", [0.0; 3], Vec3::ZERO),
                };
                // Some are above the floor.
                let mut around = usual.clone();
                around.mesh = None;
                around.shape = Shape::Cube;
                around.scale = match usual.mesh.is_some() && usual.body == Body::Moving {
                    true => vec3(0.7, 2.0 * HALF_FIGURE, 0.7),
                    false => {
                        usual.scale
                            * if usual.shape == Shape::Torus {
                                2.5
                            } else {
                                1.0
                            }
                    }
                };
                let place = self.free_place(&around, None);
                let floor = place.with_y(place.y - around.scale.y * 0.5);
                let index = match act {
                    CodeAct::Add(kind) => self.document.add_kind(kind, floor)?,
                    _ => Some(self.document.add_player(floor)?),
                };
                match (index, self.document.reusables.last()) {
                    (Some(index), _) => {
                        self.show_viewport();
                        self.run_now(Command::Select(Some(index)));
                    }
                    (None, Some(new)) => self.show_reusable(new.id),
                    (None, None) => {}
                }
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
                self.say(Level::Info, "Downloading what Rust needs for scripts");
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
            return Err("There is no such script.".into());
        }
        if !self.codes.open.contains(&id) {
            self.codes.open.push(id);
        }
        self.editing = None;
        self.materials.shown = None;
        self.cues.shown = None;
        self.screens.shown = None;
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
    pub fn prepare_game(
        &mut self,
        full_window: bool,
        memories: Memories,
    ) -> Result<Option<Game>, ()> {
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
                            || object.shape.is_particles()
                            || object.shape == Shape::Water)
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
            Some(Outcome::Ready(built)) => Game::new(
                &self.document,
                &self.library,
                built,
                self.camera,
                self.stage(memories),
            ),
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
        if self
            .player
            .as_ref()
            .is_some_and(|player| player.is_loading())
        {
            return;
        }
        // Players have no compiler, and nothing to compile.
        if self.player.is_none() && self.example.is_none() && !self.show_start {
            let waits = self.waits_to_play.is_some();
            self.builds.go_on(&self.document.scripts, waits);
        }
        match self.builds.take_setup() {
            Some(Ok(())) => self.say(Level::Info, "Rust is ready for scripts"),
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
        if let Some(physics) = &mut self.physics {
            physics.see(self.camera.position);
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
        let (restarts, quits, error) = (game.restarts(), game.quits(), game.take_error());
        let goes_to = game.goes_to();
        let loads = game.loads();
        let game_goes_on = !restarts && !quits && error.is_none() && goes_to.is_none();
        let written = game.stage().saves.get().write_values(false);
        for (level, text) in game.take_said() {
            self.say(level, text);
        }
        if let Err(error) = written {
            self.say(Level::Error, error);
        }
        if let Some(error) = error {
            self.play = Play::Paused;
            self.let_go_of_mouse();
            self.full_window = false;
            self.fail(format!("The game stopped.\n{error}"));
        } else if quits {
            self.game_quits();
        } else if let Some((place, memories)) = goes_to {
            self.overlay.skips_menus = loads;
            self.go_to_scene(place, memories);
        } else if restarts {
            // Nobody wants the main menu each time they die.
            self.overlay.skips_menus = true;
            self.restart_game();
        }
        if game_goes_on {
            self.follow_screen_orders();
        }
    }

    /// The game goes on in another scene. Players see that it is being loaded.
    pub fn go_to_scene(&mut self, place: usize, memories: Memories) {
        match &mut self.player {
            Some(player) => {
                player.go_to(place, memories);
                self.play = Play::Paused;
            }
            None => self.play_on(place, memories),
        }
    }

    /// A script ended the game.
    pub fn game_quits(&mut self) {
        if self.player.is_some() {
            self.play = Play::Paused;
            self.commands.push(Command::Quit);
        } else {
            self.stop();
        }
    }

    /// The scene that is open, for a game that starts with these memories.
    pub fn stage(&self, memories: Memories) -> Stage {
        let scenes = (0..self.scenes.count()).filter_map(|place| self.scene_name(place));
        Stage {
            scenes: scenes.map(String::from).collect(),
            place: self.scenes.place(),
            memories,
            numbers: (0..self.scenes.count())
                .map(|place| self.scene_number(place))
                .collect(),
            saves: self.saves(),
        }
    }

    /// The saved games of the project that is open.
    pub fn saves(&self) -> crate::saves::Shared {
        let folder =
            match &self.player {
                Some(player) => player.folder().map(|folder| folder.join("Saved Games")),
                None => (self.preferences_file.as_deref().zip(self.path())).map(
                    |(preferences, project)| crate::saves::folder_of_project(preferences, project),
                ),
            };
        let mut known = self.saves.borrow_mut();
        if !known.as_ref().is_some_and(|known| known.0 == folder) {
            let saves = crate::saves::Shared::open(folder.clone());
            // A project that is saved for the first time keeps what was saved before.
            if let Some((None, before)) = &*known
                && let Err(error) = saves.get().take_over(&before.get())
            {
                log::error!("{error}");
            }
            *known = Some((folder, saves));
        }
        known
            .as_ref()
            .map(|known| known.1.clone())
            .unwrap_or_default()
    }

    /// The game goes on in another scene, as if nothing was loaded in between. Stop goes back to the scene
    /// where it was started.
    pub fn play_on(&mut self, place: usize, memories: Memories) {
        let first = self.played_from.unwrap_or(self.scenes.place());
        let held = self.game.as_mut();
        let held = held.map(|game| std::mem::take(&mut game.input.held));
        let (full_window, grabbed) = (self.full_window, self.would_grab());
        let was_paused = self.play == Play::Paused;
        let orders = self.game.as_mut().map(Game::take_sound_orders);
        let groups = self.hearing.take_groups(orders.unwrap_or_default());
        // Without scripts, nobody else has what was set in screens.
        let values = memories.clone();
        self.end_play();
        self.open_scene(place);
        self.played_from = Some(first).filter(|first| *first != self.scenes.place());
        self.start_with(full_window, memories);
        if self.play == Play::Stopped {
            // The code stops it, which was said already.
            self.go_back_to_first();
            return;
        }
        if self.game.is_none() {
            self.overlay.values = values;
        }
        self.hearing.keep_groups(groups);
        if was_paused {
            self.play = Play::Paused;
        }
        self.grab_after_screens(grabbed);
        if let (Some(game), Some(held)) = (&mut self.game, held) {
            game.input.held = held;
        }
    }

    fn restart_game(&mut self) {
        let camera = self.camera_before_play();
        let Some(Outcome::Ready(built)) = self.builds.outcome(&self.document.scripts) else {
            return;
        };
        // What was remembered since this scene started is forgotten.
        let stage = self.game.as_ref().map(|game| game.stage().clone());
        let stage = stage.unwrap_or_default();
        match Game::new(&self.document, &self.library, built, camera, stage) {
            Ok(mut game) => {
                if let Some(old) = &mut self.game {
                    // What is held stays held.
                    game.input.held = std::mem::take(&mut old.input.held);
                    game.input.by_controller = old.input.by_controller;
                    game.input.maker = old.input.maker;
                }
                self.physics = Physics::new(game.document(), &self.library);
                self.hearing.restart();
                self.forget_tracks();
                self.game = Some(game);
                self.time = 0.0;
                self.changed = true;
                let grabbed = self.would_grab();
                self.begin_screens();
                self.grab_after_screens(grabbed);
            }
            Err(error) => self.fail(error),
        }
    }

    /// If the keys are for the scripts. Those that the editor needs all the same are kept from them.
    pub fn gives_keys_to_game(&self) -> bool {
        (self.game.is_some() || self.overlay.takes_input())
            && self.play == Play::Playing
            && !self.flying
            && !self.is_asking()
    }

    /// Esc in the game. In the full window, there is nothing else to do with the mouse.
    pub fn let_go_of_mouse(&mut self) {
        if self.player.is_none() && self.open_pause_screen() {
            return;
        }
        if self.player.is_some() {
            return self.open_player_menu();
        }
        if std::mem::take(&mut self.grabbed) {
            if let Some(game) = &mut self.game {
                game.input.clear();
            }
            if self.full_window {
                self.stop();
            }
        }
    }

    /// The right stick with the speed and the direction that the player chose.
    pub fn chosen_look(&self, stick: [f32; 2]) -> [f32; 2] {
        let player = self.player.as_ref();
        player.map_or(stick, |player| player.choices.stick_way(stick))
    }

    /// Tells the game what the person plays with.
    pub fn uses_controller(&mut self, by_controller: bool) {
        (self.by_controller, self.mouse_went) = (by_controller, Vec2::ZERO);
        if let Some(game) = &mut self.game {
            game.input.by_controller = by_controller;
        }
    }

    /// The right stick of a controller turns the camera. In a game it does so without
    /// a hidden mouse too.
    pub fn turn_by_stick(&mut self, stick: [f32; 2], dt: f32) {
        let [x, y] = stick_turn(stick, dt);
        if [x, y] == [0.0; 2] {
        } else if let Some(game) = &self.game {
            let speed = game.look_speed();
            self.camera.look(x * speed, y * speed);
        } else {
            self.look(x, y);
        }
    }

    /// The hidden mouse was moved, which turns the camera.
    pub fn move_mouse(&mut self, x: f32, y: f32) {
        let [x, y] = match &self.player {
            Some(player) => player.choices.mouse_way([x, y]),
            None => [x, y],
        };
        if let Some(game) = self.game.as_mut().filter(|_| self.grabbed) {
            if self.play == Play::Playing {
                // A table that shakes doesn't take the controller's place.
                self.mouse_went += Vec2::new(x, y);
                self.by_controller &= self.mouse_went.length() < 20.0;
                game.input.by_controller = self.by_controller;
                game.input.mouse[0] += x;
                game.input.mouse[1] += y;
                let speed = game.look_speed();
                self.camera.look(x * speed, y * speed);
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
