//! What AI tools can do with code files and the scripts of objects.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    animation::Moves,
    code_editor::{CodeAct, stick_turn},
    controllers::{PULLED, Pad},
    document::{Body, Document, Library, Object, Shape},
    editor::{Command, Editor},
    game::{Button, Game, KEYS, Memories},
    hearing::{Order, Unheard},
    material_editor::Asset,
    physics::{self, Physics, STEP},
    saves::Shared,
    scripts::{API, Outcome as Build, Start, Value as Setting, module_name},
    sound_tools::shown_orders,
    tools::{LONGEST_FALL, Outcome, find, find_all, needs_editing, shown},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetCode {
    /// The names of the files whose code is wanted, such as player.rs. Without any, there is only the
    /// list of files.
    #[serde(default)]
    files: Vec<String>,
    /// Also gives everything that scripts can use, as Rust without what is inside the functions. Read
    /// it before you write your first script.
    #[serde(default)]
    what_scripts_can_use: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeCode {
    /// The name of the file, such as door.rs. One that doesn't exist yet is made.
    file: String,
    /// All of its code. A new file without it gets an example of a script.
    code: Option<String>,
    /// What the example is, for a new file without code.
    #[serde(default)]
    start_from: Start,
    /// For rules of the game: if they run in the open scene. Every scene has all code, and rules run in
    /// all of them unless they are switched off.
    runs_in_this_scene: Option<bool>,
    /// Calls it something else, after the other changes.
    new_name: Option<String>,
    /// Deletes it, and takes its script from all objects.
    #[serde(default)]
    delete: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeScripts {
    /// The names of the objects.
    objects: Vec<String>,
    /// The name of the code file with the script, such as door.rs.
    file: String,
    /// Takes the script from the objects, instead of giving it to them.
    #[serde(default)]
    remove: bool,
    /// Values for the pub fields of the script, by their names. Null puts back what the code says.
    #[serde(default)]
    settings: BTreeMap<String, Option<Setting>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddPlayer {
    /// Where its feet are. In front of the camera if left out.
    position: Option<[f32; 3]>,
    /// What to add. The player if left out. Otherwise an object that is ready to play, such as enemy, character,
    /// pickup, projectile, door, trigger or spawner. It uses the first code file of that kind, or gets a
    /// new one. A projectile becomes a reusable object, for shoot("Projectile", ...) in scripts.
    kind: Option<Start>,
    /// The name of an object that becomes the player instead of a new figure, such as an imported
    /// character. It stays where it is, and uses its animations with idle, walk, run and jump in their
    /// names.
    object: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TryGame {
    /// How long the game goes on, up to 60.
    seconds: f32,
    /// What is pressed, and when. The scene itself stays as it is.
    #[serde(default)]
    keys: Vec<Held>,
    /// How the sticks of a game controller are held, and when.
    #[serde(default)]
    sticks: Vec<HeldStick>,
    /// Buttons of screens that are pressed, and sliders and switches that are set, and when. Scripts are told
    /// with game.pressed. What a button does by itself,
    /// such as opening another screen, doesn't happen here.
    #[serde(default)]
    presses: Vec<Press>,
    /// The names of objects whose places at the end are wanted.
    #[serde(default)]
    objects: Vec<String>,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Held {
    /// As in Key of the code, such as W, Up, Space, Shift, Digit1 or MouseLeft, or PadA and PadR2 on a controller.
    key: String,
    /// In seconds since the start of the game. 0 if left out.
    #[serde(default)]
    from: f32,
    /// To the end if left out.
    until: Option<f32>,
    /// How far PadL2 or PadR2 is pulled, from 0 to 1. All the way if left out. From about 0.4 on, it counts as pressed.
    pulled: Option<f32>,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Press {
    screen: String,
    /// The name of the part, not its text.
    button: String,
    /// What a slider or a switch is set to. A switch is 1 or 0.
    value: Option<String>,
    /// In seconds since the start of the game.
    at: f32,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HeldStick {
    /// The right one turns the camera. Otherwise it is the left one, which walks.
    #[serde(default)]
    right: bool,
    /// To the right and up, each from -1 to 1.
    at: [f32; 2],
    /// In seconds since the start of the game. 0 if left out.
    #[serde(default)]
    from: f32,
    /// To the end if left out.
    until: Option<f32>,
}

/// The game as it is after some time, without anyone seeing it.
pub struct Ahead {
    pub physics: Option<Physics>,
    pub game: Option<Game>,
    /// What scripts said about sounds in the scene where it is then, and when.
    pub sounds: Vec<(f32, Order)>,
    /// The scene where it is then, and what that needs, if it is not the open one.
    elsewhere: Option<(Document, Library)>,
    /// How long it has been in that scene.
    pub time: f32,
    /// The names of the scenes that it went on to.
    went_to: Vec<String>,
    /// The screens that scripts opened and closed, in order.
    screens: Vec<String>,
    /// What scripts saved in this time.
    saves: Shared,
    said: Vec<String>,
}

impl Ahead {
    /// The objects, which scripts may have changed.
    pub fn document<'a>(&'a self, editor: &'a Editor) -> &'a Document {
        let scene = self.elsewhere.as_ref().map(|(document, _)| document);
        let played = self.game.as_ref().map(Game::document);
        played.or(scene).unwrap_or(&editor.document)
    }

    pub fn library<'a>(&'a self, editor: &'a Editor) -> &'a Library {
        let own = self.elsewhere.as_ref().map(|(_, library)| library);
        own.unwrap_or(&editor.library)
    }
}

const TRIGGERS: [Button; 2] = [Button::Pad(Pad::L2), Button::Pad(Pad::R2)];

/// Plays the scene from its start.
pub fn play_ahead(
    editor: &mut Editor,
    time: f32,
    keys: &[Held],
    sticks: &[HeldStick],
    presses: &[Press],
) -> Result<Ahead, String> {
    let keys = keys.iter().map(|held| {
        let known = KEYS.iter().find(|(name, _)| *name == held.key);
        let (_, buttons) = known.ok_or_else(|| format!("There is no key {:?}.", held.key))?;
        let until = held.until.unwrap_or(f32::INFINITY);
        let pulled = held.pulled.unwrap_or(1.0).clamp(0.0, 1.0);
        let is_trigger = TRIGGERS.contains(&buttons[0]);
        if held.pulled.is_some() && !is_trigger {
            return Err(format!("{:?} is no trigger that can be pulled.", held.key));
        }
        Ok((buttons[0], held.from..until, pulled))
    });
    let keys: Vec<(Button, _, f32)> = keys.collect::<Result<_, _>>()?;
    for press in presses {
        let screens = editor.document.screens.iter();
        let screen = screens.clone().find(|screen| screen.name == press.screen);
        let parts = screen.map(|screen| screen.all_parts()).unwrap_or_default();
        let is_it = |part: &&crate::screens::Part| part.is_control() && part.name == press.button;
        if !parts.iter().any(is_it) {
            let Press { screen, button, .. } = press;
            return Err(format!(
                "There is no button {button:?} in a screen called {screen:?}."
            ));
        }
        let sets = parts
            .iter()
            .any(|part| is_it(part) && part.sets().is_some());
        if sets != press.value.is_some() {
            return Err(format!(
                "{:?} needs a value if it is a slider or a switch, and only then.",
                press.button
            ));
        }
    }
    let mut build = None;
    if editor.document.has_running_scripts() {
        let found = editor.builds.wait(&editor.document.scripts);
        if let Some(error) = found.error(&editor.document.scripts) {
            return Err(error);
        }
        build = Some(found);
    }
    let start = |document: &Document, library: &Library, camera, stage| {
        let game = match &build {
            Some(Build::Ready(built)) if document.has_running_scripts() => {
                Some(Game::new(document, library, built, camera, stage)?)
            }
            _ => None,
        };
        let played = game.as_ref().map_or(document, Game::document);
        let falls = |object: &Object| object.body == Body::Moving && !object.hidden;
        let physics = if game.is_some() || played.objects.iter().any(falls) {
            Physics::new(played, library)
        } else {
            // It is only there for sounds, which a picture doesn't show.
            None
        };
        Ok::<_, String>((physics, game))
    };
    // It starts as if nobody played before, and the person's own saved games stay as they are.
    let saves = Shared::default();
    let mut stage = editor.stage(Memories::new());
    stage.saves = saves.clone();
    let (physics, game) = start(&editor.document, &editor.library, editor.camera, stage)?;
    let mut ahead = Ahead {
        physics,
        game,
        sounds: Vec::new(),
        elsewhere: None,
        time,
        went_to: Vec::new(),
        screens: Vec::new(),
        saves: saves.clone(),
        said: Vec::new(),
    };
    if (ahead.physics.is_some() || ahead.game.is_some()) && time > LONGEST_FALL {
        return Err(format!(
            "With scripts or objects that fall, the time should be up to {LONGEST_FALL} seconds."
        ));
    }
    if ahead.game.is_none() {
        physics::advance(&mut ahead.physics, &mut ahead.game, time);
        return Ok(ahead);
    }
    let mut unheard = Unheard::new(ahead.document(editor));
    // Each scene has a time of its own.
    let (mut began, mut now) = (0.0, 0.0);
    while now < time {
        if let Some(game) = &mut ahead.game {
            for (button, when, pulled) in &keys {
                let is_down = when.contains(&now) && *pulled >= PULLED;
                if is_down != game.input.held.contains(button) {
                    game.input.set(*button, is_down);
                }
            }
            game.input.triggers = TRIGGERS.map(|trigger| {
                let now = (keys.iter())
                    .filter(|(button, when, _)| *button == trigger && when.contains(&now));
                now.map(|(.., pulled)| *pulled).fold(0.0, f32::max)
            });
            game.input.sticks = [false, true].map(|right| {
                let held = sticks.iter().rfind(|stick| {
                    stick.right == right
                        && (stick.from..stick.until.unwrap_or(f32::INFINITY)).contains(&now)
                });
                held.map_or([0.0; 2], |stick| stick.at.map(|part| part.clamp(-1.0, 1.0)))
            });
            game.input.look = game.input.sticks[1];
            game.input.by_controller |=
                game.input.sticks != [[0.0; 2]; 2] || game.input.triggers != [0.0; 2];
        }
        let own = now - began + STEP * 0.5;
        if let Some(game) = &mut ahead.game {
            for press in presses {
                if (now..now + STEP).contains(&press.at) {
                    let screens = editor.document.screens.iter();
                    let screen = screens.clone().find(|screen| screen.name == press.screen);
                    let parts = screen.map(|screen| screen.all_parts()).unwrap_or_default();
                    let part = parts.iter().find(|part| part.name == press.button);
                    if let Some((name, _)) = part.and_then(|part| part.sets())
                        && let Some(value) = &press.value
                    {
                        game.set_memory(name, value.clone(), false);
                    }
                    game.press(&mut ahead.physics, &press.screen, &press.button);
                }
            }
        }
        // Scripts ask where the camera is, to aim for example.
        if let (Some(game), Some(physics)) = (&mut ahead.game, &ahead.physics)
            && game.moves_camera()
        {
            let mut camera = game.camera(physics, own);
            let [x, y] = stick_turn(game.input.sticks[1], STEP);
            let speed = game.look_speed();
            camera.look(x * speed, y * speed);
            game.see(camera);
        }
        physics::advance(&mut ahead.physics, &mut ahead.game, own);
        if let Some(game) = &mut ahead.game {
            for (opens, name) in game.take_screen_orders() {
                let did = if opens { "opened" } else { "closed" };
                if ahead.screens.len() < 100 {
                    ahead.screens.push(format!("{did} {name}"));
                }
            }
            let here = now - began;
            for order in game.take_sound_orders() {
                unheard.follow(game.document(), order, here);
                ahead.sounds.push((here, order));
            }
            let over = unheard.over(here);
            let music = unheard.beats(game.document(), here);
            game.hear(&over, music);
        }
        now += STEP;
        ahead.time = time - began;
        let Some(game) = ahead.game.as_mut().filter(|game| game.has_ended()) else {
            continue;
        };
        let Some((place, memories)) = game.goes_to() else {
            break;
        };
        // What was said before would be lost.
        ahead
            .said
            .extend(game.take_said().into_iter().map(|(_, text)| text));
        let mut stage = editor.stage(memories);
        stage.place = place;
        stage.saves = saves.clone();
        ahead.went_to.extend(stage.scenes.get(place).cloned());
        let other = editor.scenes.copy(place, &editor.document);
        let (physics, game) = match other {
            Some((document, camera)) => {
                let mut library = Library::new();
                library.load_with_steps(&document, &[]);
                let camera =
                    camera.unwrap_or_else(|| (library.scene(&document, Moves::Game).path)(0.0));
                let started = start(&document, &library, camera, stage)?;
                ahead.elsewhere = Some((document, library));
                started
            }
            None => {
                ahead.elsewhere = None;
                start(&editor.document, &editor.library, editor.camera, stage)?
            }
        };
        (ahead.physics, ahead.game) = (physics, game);
        // Every sound ends with its scene.
        ahead.sounds.clear();
        unheard = Unheard::new(ahead.document(editor));
        began = now;
        ahead.time = time - began;
    }
    Ok(ahead)
}

fn find_file(editor: &Editor, name: &str) -> Result<u32, String> {
    let wanted = module_name(name);
    let mut scripts = editor.document.scripts.iter();
    let known = scripts.find(|script| script.name == wanted);
    known
        .map(|script| script.id)
        .ok_or_else(|| format!("No script is called {name:?}."))
}

/// If the code can run, and what is wrong with it otherwise.
fn state(editor: &mut Editor) -> Value {
    if editor.document.scripts.is_empty() {
        return "There is no code.".into();
    }
    let scripts = &editor.document.scripts;
    match editor.builds.wait(scripts) {
        Build::Ready(_) => "It compiles.".into(),
        Build::Broken(problems) => {
            let problems = problems.iter().map(|problem| {
                let file = scripts
                    .iter()
                    .find(|script| Some(script.id) == problem.script);
                json!({
                    "file": file.map(|script| script.file()),
                    "line": problem.line,
                    "problem": problem.text,
                })
            });
            problems.collect()
        }
        outcome => outcome.error(scripts).unwrap_or_default().into(),
    }
}

pub fn get_code(editor: &mut Editor, given: GetCode) -> Result<Outcome, String> {
    let wanted = given.files.iter().map(|name| find_file(editor, name));
    let wanted: Vec<u32> = wanted.collect::<Result<_, _>>()?;
    let state = state(editor);
    let document = &editor.document;
    let files = document.scripts.iter().map(|script| {
        let uses = |object: &&Object| object.has_script(script.id);
        let users = document.objects.iter().filter(uses);
        let users: Vec<_> = users.map(|object| &object.name).take(100).collect();
        let mut value = json!({ "file": script.file(), "on_objects": users });
        let reusables = document.reusables.iter().map(|known| &known.object);
        let reusables: Vec<_> = reusables.filter(uses).map(|object| &object.name).collect();
        if !reusables.is_empty() {
            value["on_reusable_objects"] = json!(reusables);
        }
        if let Some(about) = editor.builds.described.get(&script.id) {
            let settings = about.settings.iter().map(|setting| {
                json!({
                    "name": setting.name,
                    "about": setting.about,
                    "usual": shown(&setting.usual),
                })
            });
            value["about"] = about.about.clone().into();
            if about.is_game {
                value["runs_without_object"] = true.into();
                value["runs_in_this_scene"] = document.runs_rules(script.id).into();
            }
            value["settings"] = settings.collect();
        }
        if wanted.contains(&script.id) {
            value["code"] = script.code.clone().into();
        }
        value
    });
    let mut answer = json!({ "files": files.collect::<Vec<_>>(), "state": state });
    if given.what_scripts_can_use {
        answer["what_scripts_can_use"] = guide().into();
    }
    Ok(Outcome::Tell(answer))
}

/// What scripts can use, from script_api.rs. It leaves out how that works: what is private or hidden,
/// and the insides of functions. Traits keep them, because they show what happens if nothing is written,
/// and so does `new()`, which has the usual values.
/// The whole file is more than AI tools take in one answer.
///
/// It goes by the indentation, which rustfmt keeps the same everywhere.
fn guide() -> String {
    let mut guide = String::from(
        "// Functions are listed without what they do inside, except new(), \
         which has the usual values. The code in traits is what happens if you \
         don't write it yourself. A setting of a script is a f32, i32, bool, String or Vec3, or a \
         part such as Body. `builders!` lists what can follow new(), as in Walk::new().speed(2.0). \
         Vec3 has + - * and /.\n\n",
    );
    let (known, _) = API.split_once(ENGINE_ONLY).unwrap_or((API, ""));
    let lines: Vec<&str> = known.lines().collect();
    list_items(&lines, "", &mut guide);
    guide
}

/// The part of script_api.rs from here on is for the engine.
const ENGINE_ONLY: &str =
    "// ---------------------------------------------------------------- What the engine calls";

/// Adds the items that start with this indentation and have `pub`.
fn list_items(lines: &[&str], indent: &str, guide: &mut String) {
    let starts_here = |line: &str| {
        let rest = line.strip_prefix(indent);
        rest.is_some_and(|rest| !rest.starts_with([' ', ')', '}', ']']) && !rest.is_empty())
    };
    let add = |guide: &mut String, line: &str| {
        // These only keep the compiler quiet.
        if line.trim_start().starts_with("#[allow(") {
            return;
        }
        guide.push_str(line);
        guide.push('\n');
    };
    // The comments and attributes above an item.
    let mut above: Vec<&str> = Vec::new();
    let mut next = 0;
    while let Some(line) = lines.get(next) {
        let start = next;
        next += 1;
        let text = line.trim_start();
        if text.is_empty() {
            // Those at the top of the file, and headings.
            above.drain(..).for_each(|line| add(guide, line));
            continue;
        }
        if text.starts_with("//") || text.starts_with("#[") {
            above.push(line);
            continue;
        }
        while lines.get(next).is_some_and(|line| !starts_here(line)) {
            // An item ends at its bracket, or at the empty line after it.
            let line = lines[next];
            if line.is_empty() && lines[next - 1].starts_with(&format!("{indent}}}")) {
                break;
            }
            next += 1;
        }
        let item = &lines[start..next];
        let mut above = std::mem::take(&mut above);
        let has = |what: &str| above.iter().any(|line| line.contains(what));
        let (is_hidden, is_macro) = (has("doc(hidden)"), has("macro_export"));
        above.retain(|line| !line.contains("#[allow") && !line.contains("#[macro_export"));
        above.retain(|line| !line.contains("#[rustfmt"));
        let is_open = text.starts_with("pub ");
        let is_impl = text.starts_with("impl") && !text.contains(" for ");
        let is_list = text.starts_with("builders!");
        if is_hidden || !(is_open || is_impl || is_list || is_macro) {
            continue;
        }
        above.iter().for_each(|line| add(guide, line));
        let inner = format!("{indent}    ");
        if is_macro {
            add(guide, text.trim_end_matches(" {"));
        } else if is_impl || text.starts_with("pub mod") || text.starts_with("pub struct") {
            add(guide, line);
            let end = item.iter().rposition(|line| !line.is_empty()).unwrap_or(0);
            if end > 0 {
                list_items(&item[1..end], &inner, guide);
                add(guide, item[end]);
            }
        } else if text.contains("fn ") && !text.contains("fn new()") {
            // The head of a function can have several lines.
            for line in item {
                let head = line.strip_suffix(" {").or_else(|| {
                    let (head, _) = line.split_once(" { ")?;
                    Some(head)
                });
                match head {
                    Some("") | None => add(guide, line),
                    Some(head) => {
                        add(guide, &format!("{head};"));
                        break;
                    }
                }
                if *line == format!("{indent}{{") {
                    break;
                }
            }
        } else {
            item.iter().for_each(|line| add(guide, line));
        }
    }
}

pub fn change_code(editor: &mut Editor, given: ChangeCode) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let known = find_file(editor, &given.file).ok();
    if given.delete {
        let id = find_file(editor, &given.file)?;
        editor.delete_code(id);
        return Ok(Outcome::Done(
            format!("Deleted {}", given.file),
            Value::Null,
        ));
    }
    let name = given.file.strip_suffix(".rs").unwrap_or(&given.file);
    let id = match known {
        Some(id) => {
            if let Some(code) = given.code {
                editor.document.script_mut(id)?.code = code;
            }
            id
        }
        None => {
            let code = given.code.as_deref().ok_or(given.start_from);
            editor.document.add_script_from(name, code)
        }
    };
    if let Some(runs) = given.runs_in_this_scene {
        if !editor.document.script_mut(id)?.is_game() {
            return Err("Only rules of the game can be switched off for a scene.".into());
        }
        editor.document.set_rules(id, runs);
    }
    if let Some(name) = given.new_name {
        let name = editor.document.free_script_name(&name, Some(id));
        editor.document.script_mut(id)?.name = name;
    }
    let file = editor.document.script_mut(id)?.file();
    let state = state(editor);
    let what = match known {
        Some(_) => format!("Changed {file}"),
        None => format!("Added {file}"),
    };
    Ok(Outcome::Done(what, json!({ "file": file, "state": state })))
}

pub fn change_scripts(editor: &mut Editor, given: ChangeScripts) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let places = find_all(editor, &given.objects)?;
    let id = find_file(editor, &given.file)?;
    let named = given.objects.join(", ");
    if given.remove {
        for place in places {
            let scripts = &mut editor.document.objects[place].scripts;
            scripts.retain(|known| known.script != id);
        }
        let what = format!("Took {} from {named}", given.file);
        return Ok(Outcome::Done(what, Value::Null));
    }
    let mut document = editor.document.clone();
    document.attach(&places, id)?;
    if !given.settings.is_empty() {
        let build = editor.builds.wait(&document.scripts);
        if !matches!(build, Build::Ready(_)) {
            return Err(build.error(&document.scripts).unwrap_or_default());
        }
        let about = editor.builds.described.get(&id);
        let known = about.map_or(&[][..], |about| &about.settings);
        for (name, value) in &given.settings {
            let setting = known.iter().find(|setting| setting.name == *name);
            let setting = setting.ok_or_else(|| {
                let names: Vec<_> = known.iter().map(|known| known.name.as_str()).collect();
                format!(
                    "There is no setting {name:?}. There are: {}",
                    names.join(", ")
                )
            })?;
            let value = match value {
                Some(value) => {
                    let like = value.like(&setting.usual);
                    let usual = shown(&setting.usual);
                    Some(like.ok_or_else(|| format!("{name} should be like {usual}."))?)
                }
                None => None,
            };
            for &place in &places {
                let scripts = &mut document.objects[place].scripts;
                let script = scripts.iter_mut().find(|known| known.script == id);
                let values = &mut script.expect("it was attached above").values;
                match &value {
                    Some(value) if *value != setting.usual => {
                        values.insert(name.clone(), value.clone());
                    }
                    _ => {
                        values.remove(name);
                    }
                }
            }
        }
    }
    // Numbers that are too large would be lost in the file.
    document.check_scripts()?;
    editor.document = document;
    let what = format!("Gave {} to {named}", given.file);
    Ok(Outcome::Done(what, Value::Null))
}

pub fn add_player(editor: &mut Editor, given: AddPlayer) -> Result<Outcome, String> {
    needs_editing(editor)?;
    if let Some(name) = given.object {
        if given.position.is_some() {
            return Err("Give a position or an object, not both.".into());
        }
        if given.kind.is_some() {
            let text = "To make something else of an object, give it a file with that kind, such as \
                        enemy!, by change_scripts.";
            return Err(text.into());
        }
        let place = find(editor, &name)?;
        let shape = editor.document.objects[place].shape;
        if !matches!(shape, Shape::Model | Shape::Cube | Shape::Sphere) {
            return Err(format!("{name:?} can't walk around."));
        }
        editor.run_for_tool(Command::Code(crate::code_editor::CodeAct::MakePlayer(
            place,
        )));
        return Ok(Outcome::Done(
            format!("Made {name} the player"),
            json!({ "name": name }),
        ));
    }
    if let Some(kind) = given.kind.filter(|kind| !Start::KINDS.contains(kind)) {
        return Err(format!("{} is no kind of object.", kind.name()));
    }
    match given.position {
        Some(position) => {
            if !position.iter().all(|number| number.abs() <= 1e5) {
                return Err("The position should be from -100000 to 100000.".into());
            }
            let place = match given.kind {
                Some(kind) => editor.document.add_kind(kind, position.into())?,
                None => Some(editor.document.add_player(position.into())?),
            };
            if place.is_some() {
                editor.run_for_tool(Command::Select(place));
            }
        }
        None => {
            let act = given.kind.map_or(CodeAct::AddPlayer, CodeAct::Add);
            editor.run_for_tool(Command::Code(act));
        }
    }
    if given.kind == Some(Start::Projectile) {
        let new = editor.document.reusables.last().ok_or("It wasn't added.")?;
        let answer = json!({ "reusable_object": new.name });
        return Ok(Outcome::Done(format!("Added {}", new.name), answer));
    }
    let player = editor.document.objects.last().ok_or("It wasn't added.")?;
    let answer = json!({ "name": player.name, "position": shown(&player.position) });
    Ok(Outcome::Done(format!("Added {}", player.name), answer))
}

pub fn try_game(editor: &mut Editor, given: TryGame) -> Result<Outcome, String> {
    needs_editing(editor)?;
    if !(0.0..=LONGEST_FALL).contains(&given.seconds) {
        return Err(format!("The time should be up to {LONGEST_FALL} seconds."));
    }
    let mut ahead = play_ahead(
        editor,
        given.seconds,
        &given.keys,
        &given.sticks,
        &given.presses,
    )?;
    let mut answer = json!({});
    let mut things = Vec::new();
    for name in &given.objects {
        // The game may be in another scene by now.
        let objects = &ahead.document(editor).objects;
        let place = objects.iter().position(|object| object.name == *name);
        let place = place.ok_or_else(|| match ahead.went_to.last() {
            Some(scene) => {
                format!("No object is called {name:?} in {scene}, where the game is then.")
            }
            None => format!("No object is called {name:?}."),
        })?;
        let object = &objects[place];
        let physics = ahead.physics.as_ref();
        let now = physics.and_then(|physics| physics.place_now(place));
        let posed = ahead
            .document(editor)
            .posed(object, Moves::Game, ahead.time);
        let position = now.map_or(posed.position, |(position, _)| position);
        things.push(json!({
            "name": object.name,
            "position": shown(&position),
            "hidden": object.hidden,
        }));
    }
    answer["objects"] = things.into();
    answer["sounds"] = shown_orders(ahead.document(editor), &ahead.sounds);
    if let Some(game) = &mut ahead.game {
        answer["shown"] = game.shown().into();
        if game.restarts() {
            answer["restarted_at"] = shown(&game.time());
        }
        if game.quits() {
            answer["quit_at"] = shown(&game.time());
        }
        if let Some(error) = game.take_error() {
            answer["stopped_with"] = error.into();
        }
        let said = game.take_said().into_iter().map(|(_, text)| text);
        ahead.said.extend(said);
    }
    answer["console"] = ahead.said.iter().take(200).cloned().collect();
    let saves = ahead.saves.get();
    if !saves.is_empty() {
        let games = saves.games().into_iter().map(
            |game| json!({ "name": game.name, "scene": game.scene, "remembers": game.values }),
        );
        answer["saved_games"] = games.collect();
        answer["kept"] = json!(saves.values());
    }
    drop(saves);
    if !ahead.went_to.is_empty() {
        answer["went_on_to"] = ahead.went_to.clone().into();
    }
    if !ahead.screens.is_empty() {
        answer["screens"] = ahead.screens.clone().into();
    }
    Ok(Outcome::Tell(answer))
}

/// The scripts of an object, for get_objects.
pub fn shown_scripts(editor: &Editor, index: usize) -> Value {
    let scripts = editor.document.objects[index].scripts.iter();
    let scripts = scripts.filter_map(|given| {
        let file = editor.document.script(given.script)?.file();
        Some(json!({ "file": file, "settings": shown(&given.values) }))
    });
    scripts.collect()
}

/// A code file for change_folders.
pub fn code_asset(document: &Document, name: &str) -> Option<Asset> {
    let mut scripts = document.scripts.iter();
    let script = scripts.find(|script| script.file() == name)?;
    Some(Asset::Code(script.id))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_guide_for_scripts_is_short_enough() {
        let guide = super::guide();
        // Claude Code puts a longer answer into a file, where it is easily missed.
        assert!(guide.len() < 45_000, "{}", guide.len());
        // Every kind, what it can do, and how to start each.
        for known in [
            "pub trait Script",
            "macro_rules! enemy\n",
            "    pub health: f32,\n",
            "    pub fn walk(self, velocity: Vec3) -> bool;\n",
            "    pub fn follow(object: Object, distance: f32, height: f32);\n",
            "pub fn time() -> f32;\n",
            "            sight: 20.0,\n",
            "    MouseLeft, MouseRight, MouseMiddle,\n",
        ] {
            assert!(guide.contains(known), "{known}");
        }
        for inside in [
            "host::",
            "fn is_free",
            "__fields",
            "    found: Option<Object>",
        ] {
            assert!(!guide.contains(inside), "{inside}");
        }
    }

    use super::*;
    use crate::tools::tests::{call, editor};

    const LIFT: &str = "use maximus::*;

script! {
    /// Goes up while Space is held.
    pub struct Lift {
        /// Meters per second.
        pub speed: f32 = 1.0,
    }
}

impl Script for Lift {
    fn update(&mut self, me: Object, dt: f32) {
        if key(Key::Space) {
            me.set_position(me.position() + Vec3::Y * self.speed * dt);
            log(\"up\");
        }
    }
}
";

    #[test]
    fn code_is_written_given_and_tried() {
        let mut editor = editor();
        let add =
            json!({ "objects": [{ "shape": "cube", "name": "Lift", "position": [9, 1, 0] }] });
        call(&mut editor, "add_objects", add).unwrap();
        let wrong = json!({ "file": "lift.rs", "code": LIFT.replace("log(", "lag(") });
        let answer = call(&mut editor, "change_code", wrong).unwrap();
        assert_eq!(answer["state"][0]["line"], 15, "{answer}");
        assert_eq!(answer["state"][0]["file"], "lift.rs");
        let right = json!({ "file": "lift.rs", "code": LIFT });
        let answer = call(&mut editor, "change_code", right).unwrap();
        assert_eq!(answer["state"], "It compiles.");
        assert_eq!(editor.document.scripts.len(), 1);

        let give =
            |settings| json!({ "objects": ["Lift"], "file": "lift.rs", "settings": settings });
        assert!(call(&mut editor, "change_scripts", give(json!({ "fast": 1 }))).is_err());
        assert!(
            call(
                &mut editor,
                "change_scripts",
                give(json!({ "speed": "high" }))
            )
            .is_err()
        );
        assert!(
            call(
                &mut editor,
                "change_scripts",
                give(json!({ "speed": 1e39 }))
            )
            .is_err()
        );
        let same = json!({ "file": "Lift.rs", "code": LIFT });
        call(&mut editor, "change_code", same).unwrap();
        assert_eq!(editor.document.scripts.len(), 1);
        assert!(editor.document.objects.last().unwrap().scripts.is_empty());
        call(&mut editor, "change_scripts", give(json!({ "speed": 2 }))).unwrap();
        let object = call(&mut editor, "get_objects", json!({ "objects": ["Lift"] })).unwrap();
        let given = json!([{ "file": "lift.rs", "settings": { "speed": 2.0 } }]);
        assert_eq!(object[0]["scripts"], given, "{object}");

        let code = json!({ "files": ["lift.rs"], "what_scripts_can_use": true });
        let code = call(&mut editor, "get_code", code).unwrap();
        assert_eq!(code["files"][0]["code"], LIFT);
        assert_eq!(code["files"][0]["about"], "Goes up while Space is held.");
        let setting = json!({ "name": "speed", "about": "Meters per second.", "usual": 1.0 });
        assert_eq!(code["files"][0]["settings"], json!([setting]));
        assert_eq!(code["files"][0]["on_objects"], json!(["Lift"]));

        let keys = json!([{ "key": "Space", "from": 0.5, "until": 1.5 }]);
        let game = json!({ "seconds": 2, "keys": keys, "objects": ["Lift"] });
        let end = call(&mut editor, "try_game", game).unwrap();
        let height = end["objects"][0]["position"][1].as_f64().unwrap();
        assert!((height - 3.0).abs() < 0.1, "{end}");
        assert_eq!(end["console"][0], "up");
        let picture = json!({ "time": 1, "keys": keys });
        call(&mut editor, "take_picture", picture).unwrap();
        assert!(call(&mut editor, "take_picture", json!({ "keys": keys })).is_err());

        let sticks = json!([{ "at": [0, 1] }]);
        let picture = json!({ "time": 1, "sticks": sticks });
        call(&mut editor, "take_picture", picture).unwrap();
        assert!(call(&mut editor, "take_picture", json!({ "sticks": sticks })).is_err());

        let undo = editor.document.clone();
        call(
            &mut editor,
            "change_code",
            json!({ "file": "lift", "delete": true }),
        )
        .unwrap();
        assert!(editor.document.scripts.is_empty());
        assert!(editor.document.objects.last().unwrap().scripts.is_empty());
        call(&mut editor, "undo", json!({})).unwrap();
        assert!(editor.document == undo);
    }

    #[test]
    fn scripts_see_where_the_camera_that_follows_is() {
        let mut editor = editor();
        let code = "use maximus::*;\n\nscript! { pub struct Aim {} }\n\nimpl Script for Aim {\n    \
                    fn start(&mut self, me: Object) { camera::follow(me, 3.0, 1.0); }\n    \
                    fn update(&mut self, me: Object, dt: f32) {\n        \
                    me.set_position(me.position() + Vec3::X * 4.0 * dt);\n        \
                    log((camera::position() - me.position()).length().round());\n    }\n}\n";
        call(
            &mut editor,
            "change_code",
            json!({ "file": "aim.rs", "code": code }),
        )
        .unwrap();
        let cube =
            json!({ "objects": [{ "shape": "cube", "name": "Aim", "position": [0, 20, 0] }] });
        call(&mut editor, "add_objects", cube).unwrap();
        let give = json!({ "objects": ["Aim"], "file": "aim.rs" });
        call(&mut editor, "change_scripts", give).unwrap();
        let end = call(&mut editor, "try_game", json!({ "seconds": 5 })).unwrap();
        let said = end["console"].as_array().unwrap();
        // 3 m behind it and 1 m above, also after it moved 20 m.
        assert_eq!(said.last().unwrap(), "3", "{end}");
    }

    #[test]
    fn a_controller_walks_looks_and_jumps() {
        let mut editor = editor();
        let floor = json!({ "objects": [
            { "shape": "cube", "name": "Floor", "position": [0, -1, 0], "scale": [60, 1, 60] },
        ] });
        call(&mut editor, "add_objects", floor).unwrap();
        call(&mut editor, "add_player", json!({ "position": [0, 1, 0] })).unwrap();
        let name = editor.document.objects.last().unwrap().name.clone();
        let mut play = |keys: serde_json::Value, sticks: serde_json::Value| {
            let game = json!({ "seconds": 2, "keys": keys, "sticks": sticks, "objects": [name] });
            let end = call(&mut editor, "try_game", game).unwrap();
            let at = &end["objects"][0]["position"];
            [0, 1, 2].map(|axis| at[axis].as_f64().unwrap() as f32)
        };
        let way = |[x, _, z]: [f32; 3], [other_x, _, other_z]: [f32; 3]| {
            glam::vec2(x - other_x, z - other_z)
        };
        let still = play(json!([]), json!([]));
        let by_key = way(play(json!([{ "key": "W" }]), json!([])), still);
        let full = way(play(json!([]), json!([{ "at": [0, 1] }])), still);
        assert!(full.length() > 5.0, "{full}");
        assert!(full.distance(by_key) < 0.1, "{full} {by_key}");
        // A little is slower.
        let half = way(play(json!([]), json!([{ "at": [0, 0.5] }])), still);
        assert!((half.length() / full.length() - 0.5).abs() < 0.05, "{half}");
        // Pressing the stick once is enough to run.
        let tap = json!([{ "key": "PadL3", "from": 0.2, "until": 0.3 }]);
        let run = way(play(tap, json!([{ "at": [0, 1] }])), still);
        assert!(run.length() > full.length() * 1.5, "{run}");
        // The right one turns to the right, and then ahead is there.
        let both =
            json!([{ "right": true, "at": [1, 0], "until": 0.5 }, { "at": [0, 1], "from": 0.5 }]);
        let turned = way(play(json!([]), both), still);
        assert!(full.perp_dot(turned) > 1.0, "{full} {turned}");
        let jump = play(json!([{ "key": "PadA", "from": 1.7 }]), json!([]));
        assert!(jump[1] > still[1] + 0.5, "{jump:?} {still:?}");
    }

    #[test]
    fn scripts_know_the_controller_and_slow_the_look() {
        let mut editor = editor();
        let code = "use maximus::*;\n\ngame! { pub struct Pad {} }\n\nimpl Game for Pad {\n    \
                    fn start(&mut self) {\n        camera::place(Vec3::Y, Vec3::Y - Vec3::Z);\n        \
                    camera::look_speed(0.5);\n    }\n    \
                    fn update(&mut self, _dt: f32) {\n        \
                    log(format!(\"{:.1} {} {} {} {:.1}\", trigger(Side::Right), \
                    key(Key::PadR2), uses_controller(), button_name(Key::PadA), look_stick().0));\n    }\n}\n";
        let file = json!({ "file": "pad.rs", "code": code });
        call(&mut editor, "change_code", file).unwrap();
        let mut play = |keys: serde_json::Value, sticks: serde_json::Value| {
            let game = json!({ "seconds": 1, "keys": keys, "sticks": sticks });
            let end = call(&mut editor, "try_game", game)?;
            let said = end["console"].as_array().unwrap();
            Ok::<_, String>(said.last().unwrap().as_str().unwrap().to_owned())
        };
        assert_eq!(play(json!([]), json!([])).unwrap(), "0.0 false false A 0.0");
        let little = json!([{ "key": "PadR2", "pulled": 0.2 }]);
        let right = json!([{ "right": true, "at": [1, 0] }]);
        assert_eq!(play(little, right).unwrap(), "0.2 false true A 1.0");
        let barely = json!([{ "key": "PadL2", "pulled": 0.2 }]);
        assert_eq!(play(barely, json!([])).unwrap(), "0.0 false true A 0.0");
        let whole = play(json!([{ "key": "PadR2" }]), json!([]));
        assert_eq!(whole.unwrap(), "1.0 true true A 0.0");
        assert!(play(json!([{ "key": "W", "pulled": 0.5 }]), json!([])).is_err());
    }

    #[test]
    fn a_player_is_added_and_played() {
        let mut editor = editor();
        let player = call(
            &mut editor,
            "add_player",
            json!({ "position": [0, 0.5, 6] }),
        )
        .unwrap();
        assert_eq!(player["name"], "Player");
        let another = call(&mut editor, "add_player", json!({})).unwrap();
        assert_ne!(another["name"], "Player");
        assert_eq!(editor.document.scripts.len(), 1);
        let play = |action| json!({ "action": action });
        call(&mut editor, "play", play("play")).unwrap();
        assert!(editor.game.is_some(), "{:?}", editor.problems());
        assert!(call(&mut editor, "add_player", json!({})).is_err());
        call(&mut editor, "play", play("stop")).unwrap();
        assert!(editor.game.is_none() && editor.physics.is_none());
        let broken = json!({ "file": "player.rs", "code": "fn" });
        call(&mut editor, "change_code", broken).unwrap();
        let error = call(&mut editor, "play", play("play")).unwrap_err();
        assert!(error.contains("player.rs"), "{error}");
    }
}
