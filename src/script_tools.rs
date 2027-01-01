//! What AI tools can do with code files and the scripts of objects.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    animation::Moves,
    code_editor::CodeAct,
    document::{Body, Document, Object, Shape},
    editor::{Command, Editor},
    game::{Button, Game, KEYS},
    hearing::{Order, Unheard},
    material_editor::Asset,
    physics::{self, Physics, STEP},
    scripts::{Outcome as Build, Start, Value as Setting, module_name},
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
    /// Also gives everything that scripts can use, as the Rust file it is made of. Read it before
    /// you write your first script.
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
    /// Adds an enemy. It uses the first code file with an enemy, or gets a new one.
    #[serde(default)]
    enemy: bool,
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
    /// The names of objects whose places at the end are wanted.
    #[serde(default)]
    objects: Vec<String>,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Held {
    /// As in Key of the code, such as W, Up, Space, Shift, Digit1 or MouseLeft.
    key: String,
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
    /// What scripts said about sounds, and when.
    pub sounds: Vec<(f32, Order)>,
}

impl Ahead {
    /// The objects, which scripts may have changed.
    pub fn document<'a>(&'a self, editor: &'a Editor) -> &'a Document {
        self.game.as_ref().map_or(&editor.document, Game::document)
    }
}

/// Plays the scene from its start.
pub fn play_ahead(editor: &mut Editor, time: f32, keys: &[Held]) -> Result<Ahead, String> {
    let keys = keys.iter().map(|held| {
        let known = KEYS.iter().find(|(name, _)| *name == held.key);
        let (_, buttons) = known.ok_or_else(|| format!("There is no key {:?}.", held.key))?;
        let until = held.until.unwrap_or(f32::INFINITY);
        Ok::<_, String>((buttons[0], held.from..until))
    });
    let keys: Vec<(Button, _)> = keys.collect::<Result<_, _>>()?;
    let mut game = None;
    if editor.document.has_running_scripts() {
        let build = editor.builds.wait(&editor.document.scripts);
        let Build::Ready(built) = &build else {
            return Err(build.error(&editor.document.scripts).unwrap_or_default());
        };
        game = Some(Game::new(
            &editor.document,
            &editor.library,
            built,
            editor.camera,
        )?);
    }
    let mut physics = Physics::new(&editor.document, &editor.library);
    let falls = |object: &Object| object.body == Body::Moving && !object.hidden;
    if game.is_none() && !editor.document.objects.iter().any(falls) {
        // It is only there for sounds, which a picture doesn't show.
        physics = None;
    }
    if (physics.is_some() || game.is_some()) && time > LONGEST_FALL {
        return Err(format!(
            "With scripts or objects that fall, the time should be up to {LONGEST_FALL} seconds."
        ));
    }
    let mut sounds = Vec::new();
    let mut unheard = Unheard::new(&editor.document);
    if game.is_none() {
        physics::advance(&mut physics, &mut game, time);
    } else {
        for step in 0..(time / STEP).ceil() as u32 {
            let now = step as f32 * STEP;
            if let Some(game) = &mut game {
                for (button, when) in &keys {
                    let is_down = when.contains(&now);
                    if is_down != game.input.held.contains(button) {
                        game.input.set(*button, is_down);
                    }
                }
            }
            physics::advance(&mut physics, &mut game, now + STEP * 0.5);
            if let Some(game) = &mut game {
                for order in game.take_sound_orders() {
                    unheard.follow(game.document(), order, now);
                    sounds.push((now, order));
                }
                game.hear(&unheard.over(now));
            }
            if game.as_ref().is_some_and(Game::has_ended) {
                break;
            }
        }
    }
    Ok(Ahead {
        physics,
        game,
        sounds,
    })
}

fn find_file(editor: &Editor, name: &str) -> Result<u32, String> {
    let wanted = module_name(name.strip_suffix(".rs").unwrap_or(name));
    let mut scripts = editor.document.scripts.iter();
    let known = scripts.find(|script| script.name == wanted);
    known
        .map(|script| script.id)
        .ok_or_else(|| format!("No code file is called {name:?}."))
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
        let users = document.objects.iter();
        let users = users.filter(|object| {
            let mut scripts = object.scripts.iter();
            scripts.any(|given| given.script == script.id)
        });
        let users: Vec<_> = users.map(|object| &object.name).take(100).collect();
        let mut value = json!({ "file": script.file(), "on_objects": users });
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
        answer["what_scripts_can_use"] = crate::scripts::API.into();
    }
    Ok(Outcome::Tell(answer))
}

pub fn change_code(editor: &mut Editor, given: ChangeCode) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let known = find_file(editor, &given.file).ok();
    if given.delete {
        let id = find_file(editor, &given.file)?;
        editor.document.delete_script(id);
        editor.codes.check(&editor.document);
        editor.materials.check(&editor.document);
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
    if let Some(name) = given.new_name {
        let name = name.strip_suffix(".rs").unwrap_or(&name);
        let name = editor.document.free_script_name(name, Some(id));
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
        if given.enemy {
            return Err(
                "For an enemy, give the object a file with enemy! by change_scripts.".into(),
            );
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
    match given.position {
        Some(position) => {
            if !position.iter().all(|number| number.abs() <= 1e5) {
                return Err("The position should be from -100000 to 100000.".into());
            }
            let place = match given.enemy {
                true => editor.document.add_enemy(position.into())?,
                false => editor.document.add_player(position.into())?,
            };
            editor.run_for_tool(Command::Select(Some(place)));
        }
        None => {
            let act = match given.enemy {
                true => CodeAct::AddEnemy,
                false => CodeAct::AddPlayer,
            };
            editor.run_for_tool(Command::Code(act));
        }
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
    let places = given.objects.iter().map(|name| find(editor, name));
    let places: Vec<_> = places.collect::<Result<_, _>>()?;
    let mut ahead = play_ahead(editor, given.seconds, &given.keys)?;
    let mut answer = json!({});
    let mut things = Vec::new();
    for place in places {
        let object = &ahead.document(editor).objects[place];
        let physics = ahead.physics.as_ref();
        let now = physics.and_then(|physics| physics.place_now(place));
        let posed = ahead
            .document(editor)
            .posed(object, Moves::Game, given.seconds);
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
        if let Some(error) = game.take_error() {
            answer["stopped_with"] = error.into();
        }
        let said = game.take_said().into_iter().map(|(_, text)| text);
        answer["console"] = said.take(200).collect();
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
