//! What AI tools can do with screens. They use names where the project has numbers: of images, other screens and
//! scenes, and of the parts themselves.

use std::cell::Cell;

use egui::{Rect, pos2, vec2};
use rmcp::model::JsonObject;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    document::Document,
    editor::Editor,
    material_editor::Asset,
    screen_play::{Buttons, Pictures, paint_screen},
    screen_ui::{ScreenAct, move_part, sample},
    screens::{Kind, Opens, Part, READY_MADE, ScreenAsset},
    tools::{Outcome, all_or_nothing, needs_editing, shown},
    widgets::apply_style,
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeScreens {
    /// Screens to make.
    #[serde(default)]
    add: Vec<NewScreen>,
    /// Screens to change. With only a name, its parts are in the answer.
    #[serde(default)]
    screens: Vec<ScreenChange>,
    /// Names of screens to delete. No button may open them any more.
    #[serde(default)]
    delete: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NewScreen {
    name: String,
    /// What it starts with: Main Menu, Pause Menu, Health and Points, or Empty. Empty if left out.
    start: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ScreenChange {
    /// Which one.
    name: String,
    new_name: Option<String>,
    /// When it is seen: "esc" (or Start on a controller, for a pause menu), "code" (a script says screen::open with its
    /// name, or a button opens it), "every_scene", a list of names of scenes that it opens with, or {"keys": ["I", "PadY"]}
    /// for keys that open and close it, called as in scripts.
    opens: Option<Value>,
    /// The game waits while it is open.
    pauses: Option<bool>,
    /// Other screens, and the text that scripts show, aren't seen while it is open.
    hides_others: Option<bool>,
    /// Esc, and B on a controller, don't close it, because it needs an answer.
    needs_answer: Option<bool>,
    /// How much darker the game behind it is, from 0 to 1.
    darkens: Option<f32>,
    /// How long it takes to appear and to go, in seconds from 0 to 5.
    fades: Option<f32>,
    /// The name of the sound when another button is chosen, or null for none.
    #[serde(default, deserialize_with = "given")]
    choose_sound: Option<Option<String>>,
    /// The name of the sound when a button is pressed, or null for none.
    #[serde(default, deserialize_with = "given")]
    press_sound: Option<Option<String>>,
    /// Parts to add, change, move or delete, in this order.
    #[serde(default)]
    parts: Vec<PartChange>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PartChange {
    /// Its name. One that isn't there is added, and needs a kind.
    part: String,
    /// Of a new one: panel, text, picture, bar, button, slider or switch.
    kind: Option<String>,
    /// The panel it goes into. null is the picture itself. Left out, it stays where it is.
    #[serde(default, deserialize_with = "given")]
    inside: Option<Option<String>>,
    /// Its place among the others there, from 0. What is later is in front, or further down in a column.
    index: Option<usize>,
    /// What changes, in the form of the answer. All lengths are for a picture whose shorter side is 1080 (so
    /// 1920 x 1080). Every part has name, hidden, only_if (a remembered value without which it isn't there, or a
    /// comparison such as weapon = bow or health < 30), follows (the name of an object that it stays over in the game) and above (meters),
    /// and place: anchor (start, middle or end for both directions), offset (from there towards the middle), size,
    /// and extent (fixed, room for as much as is free, or content for as much as it needs). A panel has order
    /// (free, column or row), gap, padding (sides, and top and bottom) and look (color as #RRGGBBAA, corners, outline, outline_color). A text has
    /// text, size, bold, color, align and shadow (a color). {points} in a text is what scripts remember as points, and {time:1} has
    /// one digit after the point. A picture has image (a name), value (a remembered value that names another image), fit (inside, fill or stretch), color and corners.
    /// A bar has value (the name of a remembered value), full (a number or a name), color and look. A button has words
    /// (as a text), act, and normal, chosen and pressed, each with look and text_color. act is nothing, back,
    /// continue, saved_games, settings, quit, {"open_screen": a name}, {"new_game": a scene or null for the next
    /// one} or {"go_to_scene": the same}. Scripts are told about every button with game.pressed.
    /// A slider has value (the remembered value that players set), from, to, step, start, keeps (true if it is the same in all saved games), color, normal and chosen (looks).
    /// A switch has value (1 or 0), start, keeps, color, normal and chosen. Scripts are told when they change, too.
    #[serde(default)]
    set: JsonObject,
    /// Takes it away, with what is in it.
    #[serde(default)]
    delete: bool,
}

/// Tells null from what was left out.
fn given<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(from).map(Some)
}

pub fn find_screen(document: &Document, name: &str) -> Result<u32, String> {
    let known = document.screens.iter().find(|known| known.name == name);
    let known = known.map(|known| known.id);
    known.ok_or_else(|| format!("There is no screen called {name:?}."))
}

/// For change_folders.
pub fn screen_asset(document: &Document, name: &str) -> Option<Asset> {
    find_screen(document, name).map(Asset::Screen).ok()
}

/// The screens in short, for get_scene.
pub fn shown_screens(editor: &Editor) -> Value {
    let screens = editor.document.screens.iter().map(|screen| {
        let parts = screen.all_parts();
        let buttons = parts.iter().filter(|part| part.is_control());
        let buttons: Vec<_> = buttons.map(|part| &part.name).collect();
        json!({
            "name": screen.name,
            "opens": shown_opens(editor, &screen.opens),
            "pauses": screen.pauses,
            "parts": parts.len(),
            "buttons": buttons,
        })
    });
    screens.collect()
}

fn scene_place(editor: &Editor, name: &str) -> Result<u64, String> {
    let mut places = 0..editor.scenes.count();
    let place = places.find(|place| editor.scene_name(*place) == Some(name));
    place
        .map(|place| editor.scene_number(place))
        .ok_or_else(|| format!("There is no scene called {name:?}."))
}

fn scene_called(editor: &Editor, number: u64) -> Option<String> {
    let mut places = 0..editor.scenes.count();
    let place = places.find(|place| editor.scene_number(*place) == number)?;
    editor.scene_name(place).map(str::to_string)
}

fn shown_opens(editor: &Editor, opens: &Opens) -> Value {
    match opens {
        Opens::WithEsc => "esc".into(),
        Opens::ByCode => "code".into(),
        Opens::WithKeys(keys) => json!({ "keys": keys }),
        Opens::WithScenes(scenes) if scenes.is_empty() => "every_scene".into(),
        Opens::WithScenes(scenes) => {
            let names = scenes
                .iter()
                .filter_map(|number| scene_called(editor, *number));
            json!(names.collect::<Vec<_>>())
        }
    }
}

fn read_opens(editor: &Editor, value: &Value) -> Result<Opens, String> {
    Ok(match value {
        Value::String(word) if word == "esc" => Opens::WithEsc,
        Value::String(word) if word == "code" => Opens::ByCode,
        Value::String(word) if word == "every_scene" => Opens::WithScenes(Vec::new()),
        Value::Array(names) if !names.is_empty() => {
            let numbers = names.iter().map(|name| {
                let name = name.as_str().ok_or("A scene should be a name.")?;
                scene_place(editor, name)
            });
            Opens::WithScenes(numbers.collect::<Result<_, String>>()?)
        }
        Value::Object(keys) if keys.len() == 1 && keys.contains_key("keys") => {
            let keys = serde_json::from_value(keys["keys"].clone());
            Opens::WithKeys(keys.map_err(|_| "keys is a list of names such as I or PadY.")?)
        }
        _ => {
            return Err(
                "opens is esc, code, every_scene, a list of scenes or {\"keys\": [names]}.".into(),
            );
        }
    })
}

/// A part as tools see it, without what is in it.
fn shown_part(editor: &Editor, part: &Part) -> Value {
    let mut part = part.clone();
    part.parts.clear();
    let mut value = shown(&part);
    if let Some(all) = value.as_object_mut() {
        all.remove("id");
    }
    match &part.kind {
        Kind::Picture { image, .. } => {
            let image = image.and_then(|id| editor.document.image(id));
            value["kind"]["picture"]["image"] = json!(image.map(|image| &image.name));
        }
        Kind::Button(_) => {
            let act = &mut value["kind"]["button"]["act"];
            if let Some(id) = act.get("open_screen").and_then(Value::as_u64) {
                let screen = editor.document.screen(id as u32);
                act["open_screen"] = json!(screen.map(|screen| &screen.name));
            }
            for goes in ["new_game", "go_to_scene"] {
                if let Some(number) = act.get(goes).and_then(Value::as_u64) {
                    act[goes] = json!(scene_called(editor, number));
                }
            }
        }
        _ => {}
    }
    value
}

/// Puts the changes into what was there. Lists and words are replaced, and objects keep the rest.
fn merge(into: &mut Value, new: Value, path: &str) -> Result<(), String> {
    match (into, new) {
        // What a button does is one of many, not a mixture of two.
        (into, new) if path.ends_with(".act") => *into = new,
        (Value::Object(known), Value::Object(new)) => {
            for (name, value) in new {
                let path = format!("{path}.{name}");
                let known = known
                    .get_mut(&name)
                    .ok_or_else(|| format!("There is no {}.", path.trim_start_matches('.')))?;
                merge(known, value, &path)?;
            }
        }
        (into, new) => *into = new,
    }
    Ok(())
}

/// Changes a part as a tool says, whose names become numbers.
fn changed_part(editor: &Editor, part: &Part, set: JsonObject) -> Result<Part, String> {
    let mut value = shown_part(editor, part);
    let kind = part.kind.name().to_lowercase();
    // These are always there for tools, also where files leave them out.
    for (name, usual) in [
        ("hidden", json!(part.hidden)),
        ("only_if", json!(part.only_if)),
        ("follows", json!(part.follows)),
        ("above", json!(part.above)),
    ] {
        value[name] = usual;
    }
    for (name, new) in set {
        match name.as_str() {
            "name" | "hidden" | "only_if" | "follows" | "above" | "place" => {
                merge(&mut value, json!({ name: new }), "")?;
            }
            // What only this kind has can be named without it.
            // A text has a text too, which is no object.
            _ if name == "kind" || name == kind && new.is_object() => {
                let new = if name == "kind" {
                    new
                } else {
                    json!({ name: new })
                };
                merge(&mut value["kind"], new, "kind")?;
            }
            _ => merge(&mut value["kind"][&kind], json!({ name: new }), &kind)?,
        }
    }
    let kinds = &mut value["kind"];
    if let Some(image) = kinds
        .get_mut("picture")
        .and_then(|own| own.get_mut("image"))
        && let Some(name) = image.as_str()
    {
        let mut images = editor.document.images.iter();
        let known = images.find(|known| known.name == name);
        let known = known.ok_or_else(|| format!("There is no image called {name:?}."))?;
        *image = known.id.into();
    }
    if let Some(Value::Object(act)) = kinds.get_mut("button").and_then(|own| own.get_mut("act")) {
        if let Some(screen) = act.get_mut("open_screen") {
            let name = screen
                .as_str()
                .ok_or("open_screen needs the name of a screen.")?;
            *screen = find_screen(&editor.document, name)?.into();
        }
        for goes in ["new_game", "go_to_scene"] {
            if let Some(scene) = act.get_mut(goes)
                && let Some(name) = scene.as_str()
            {
                *scene = scene_place(editor, name)?.into();
            }
        }
    }
    value["id"] = part.id.into();
    let read: Part = serde_json::from_value(value)
        .map_err(|error| format!("The part {:?} can't be like this: {error}.", part.name))?;
    Ok(Part {
        parts: part.parts.clone(),
        ..read
    })
}

/// A part by its name, which only one may have.
fn find_part(screen: &ScreenAsset, name: &str) -> Result<Option<u32>, String> {
    let all = screen.all_parts().into_iter();
    let mut all = all.filter(|part| part.name == name);
    match (all.next(), all.next()) {
        (known, None) => Ok(known.map(|part| part.id)),
        _ => Err(format!(
            "Several parts are called {name:?}. Give them other names first."
        )),
    }
}

fn change_part(editor: &Editor, screen: &mut ScreenAsset, given: PartChange) -> Result<(), String> {
    let known = find_part(screen, &given.part)?;
    let missing = || {
        format!(
            "There is no part called {:?}. A new one needs a kind.",
            given.part
        )
    };
    if given.delete {
        screen.take(known.ok_or_else(missing)?);
        return Ok(());
    }
    let panel = match &given.inside {
        Some(Some(name)) => {
            let id = find_part(screen, name)?;
            let is_panel = |id: &u32| {
                let part = screen.part(*id);
                part.is_some_and(|part| matches!(part.kind, Kind::Panel { .. }))
            };
            let id = id.filter(is_panel);
            Some(Some(id.ok_or_else(|| {
                format!("There is no panel called {name:?}.")
            })?))
        }
        Some(None) => Some(None),
        None => None,
    };
    let id = match known {
        Some(id) => {
            if given.kind.is_some() {
                let name = &given.part;
                return Err(format!(
                    "There is a part called {name:?} already, and its kind stays."
                ));
            }
            let around = screen.around(id).map(|panel| panel.id);
            if panel.is_some() || given.index.is_some() {
                let panel = panel.unwrap_or(around);
                let mut index = given.index.unwrap_or(usize::MAX);
                // It is counted without the part itself, which is taken out first.
                let list = screen.list_mut(panel);
                let was = list.and_then(|list| list.iter().position(|part| part.id == id));
                if was.is_some_and(|was| was < index) {
                    index = index.saturating_add(1);
                }
                move_part(screen, id, panel, index);
                if screen.around(id).map(|panel| panel.id) != panel {
                    return Err(format!("{:?} can't be inside of itself.", given.part));
                }
            }
            id
        }
        None => {
            let kind = given.kind.as_ref().ok_or_else(missing)?;
            let kinds = Kind::NAMES.iter();
            let place = kinds
                .clone()
                .position(|name| name.eq_ignore_ascii_case(kind));
            let place =
                place.ok_or("The kind is panel, text, picture, bar, button, slider or switch.")?;
            let mut part = Part::new(place);
            part.name.clone_from(&given.part);
            screen.put(part, panel.flatten(), given.index.unwrap_or(usize::MAX))
        }
    };
    let part = screen.part(id).ok_or_else(missing)?;
    let new = changed_part(editor, part, given.set)?;
    if let Some(part) = screen.part_mut(id) {
        *part = new;
    }
    Ok(())
}

/// Where each part is in a window of 1920 x 1080: its left and top, and how wide and high it is.
fn places(screen: &ScreenAsset) -> Vec<(u32, [f32; 4])> {
    let context = egui::Context::default();
    apply_style(&context);
    let placed = Cell::new(Vec::new());
    // The fonts are only there from the second time on.
    for _ in 0..2 {
        let mut output = context.run_ui(egui::RawInput::default(), |ui| {
            let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1920.0, 1080.0));
            let values = |name: &str| Some(sample(screen, name));
            let (buttons, mut pictures) = (Buttons::default(), Pictures::default());
            let painter = ui.painter();
            let none = |_: Option<u32>, _: &str| None;
            placed.set(paint_screen(
                painter,
                screen,
                &none,
                &mut pictures,
                rect,
                &values,
                &buttons,
            ));
        });
        output.textures_delta.clear();
    }
    let placed = placed.into_inner().into_iter();
    placed
        .map(|(id, rect)| {
            let all = [rect.left(), rect.top(), rect.width(), rect.height()];
            (id, all.map(f32::round))
        })
        .collect()
}

fn whole_screen(editor: &Editor, screen: &ScreenAsset) -> Value {
    let places = places(screen);
    fn list(editor: &Editor, parts: &[Part], places: &[(u32, [f32; 4])]) -> Value {
        let parts = parts.iter().map(|part| {
            let mut value = shown_part(editor, part);
            let place = places.iter().find(|(id, _)| *id == part.id);
            value["drawn_at"] = json!(place.map(|(_, place)| place));
            if !part.parts.is_empty() {
                value["parts"] = list(editor, &part.parts, places);
            }
            value
        });
        parts.collect()
    }
    let sound = |id: Option<u32>| {
        let sound = id.and_then(|id| editor.document.sound(id));
        sound.map(|sound| sound.name.clone())
    };
    json!({
        "name": screen.name,
        "opens": shown_opens(editor, &screen.opens),
        "pauses": screen.pauses,
        "hides_others": screen.alone,
        "needs_answer": screen.stays,
        "darkens": shown(&screen.darkens),
        "fades": shown(&screen.fades),
        "choose_sound": sound(screen.choose_sound),
        "press_sound": sound(screen.press_sound),
        "parts": list(editor, &screen.parts, &places),
    })
}

pub fn change_screens(editor: &mut Editor, given: ChangeScreens) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let changed = all_or_nothing(editor, |editor| {
        let mut changed: Vec<u32> = Vec::new();
        for new in given.add {
            if find_screen(&editor.document, &new.name).is_ok() {
                return Err(format!("There is a screen called {:?} already.", new.name));
            }
            let start = new.start.as_deref().unwrap_or("Empty");
            let names = READY_MADE.map(|(name, _)| name);
            let start = names
                .iter()
                .position(|name| name.eq_ignore_ascii_case(start));
            let start = start.ok_or_else(|| format!("start is one of {}.", names.join(", ")))?;
            let scene = editor.scene_number(editor.scenes.place());
            let mut screen = ScreenAsset::ready_made(start, &editor.name(), scene);
            screen.name = new.name;
            changed.extend(editor.screen_act_quietly(ScreenAct::Add(screen.into()))?);
        }
        for change in given.screens {
            let id = find_screen(&editor.document, &change.name)?;
            let known = editor
                .document
                .screen(id)
                .ok_or("There is no such screen.")?;
            let mut screen = (**known).clone();
            if let Some(name) = change.new_name {
                if name != change.name && find_screen(&editor.document, &name).is_ok() {
                    return Err(format!("There is a screen called {name:?} already."));
                }
                screen.name = name;
            }
            if let Some(opens) = &change.opens {
                screen.opens = read_opens(editor, opens)?;
            }
            screen.pauses = change.pauses.unwrap_or(screen.pauses);
            screen.alone = change.hides_others.unwrap_or(screen.alone);
            screen.stays = change.needs_answer.unwrap_or(screen.stays);
            screen.darkens = change.darkens.unwrap_or(screen.darkens);
            screen.fades = change.fades.unwrap_or(screen.fades);
            let sound = |name: Option<String>| match name {
                None => Ok(None),
                Some(name) => {
                    let mut sounds = editor.document.sounds.iter();
                    let known = sounds.find(|known| known.name == name);
                    let missing = || format!("There is no sound called {name:?}.");
                    known.map(|known| Some(known.id)).ok_or_else(missing)
                }
            };
            if let Some(name) = change.choose_sound {
                screen.choose_sound = sound(name)?;
            }
            if let Some(name) = change.press_sound {
                screen.press_sound = sound(name)?;
            }
            for part in change.parts {
                change_part(editor, &mut screen, part)?;
            }
            editor.screen_act_quietly(ScreenAct::Change(screen.into()))?;
            if !changed.contains(&id) {
                changed.push(id);
            }
        }
        for name in &given.delete {
            let id = find_screen(&editor.document, name)?;
            editor.screen_act_quietly(ScreenAct::Delete(id))?;
            changed.retain(|known| *known != id);
        }
        Ok(changed)
    })?;
    let screens = changed.iter().filter_map(|id| editor.document.screen(*id));
    let screens: Vec<Value> = screens.map(|screen| whole_screen(editor, screen)).collect();
    let mut answer = Map::new();
    answer.insert("changed".into(), screens.into());
    answer.insert("all_screens".into(), shown_screens(editor));
    Ok(Outcome::Done("Changed screens".into(), answer.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        screens::{Act, Side},
        tools::tests::{call, editor},
    };

    #[test]
    fn a_menu_is_made_and_changed_by_names() {
        let mut editor = editor();
        let all = json!({
            "add": [{ "name": "Help" }, { "name": "Start", "start": "Main Menu" }],
            "screens": [
                { "name": "Help", "opens": "code", "parts": [
                    { "part": "Box", "kind": "panel", "set": { "order": "column" } },
                    { "part": "Close", "kind": "button", "inside": "Box",
                      "set": { "act": "back", "words": { "text": "Close" } } },
                ]},
                { "name": "Start", "darkens": 0.2, "parts": [
                    { "part": "How to Play", "kind": "button", "inside": "Menu", "index": 2, "set": {
                        "act": { "open_screen": "Help" }, "words": { "text": "How to Play" },
                        "chosen": { "look": { "color": "#FF8800" } } } },
                    { "part": "New Game", "set": { "act": { "new_game": "Scene" } } },
                    { "part": "Quit", "delete": true },
                    { "part": "Title", "set": { "text": "My Game", "place": { "anchor": ["end", "start"] } } },
                ]},
            ],
        });
        let answer = call(&mut editor, "change_screens", all).unwrap();
        let help = find_screen(&editor.document, "Help").unwrap();
        let start = find_screen(&editor.document, "Start").unwrap();
        let screen = editor.document.screen(start).unwrap().clone();
        let names: Vec<_> = screen
            .all_parts()
            .iter()
            .map(|part| part.name.clone())
            .collect();
        let wanted = [
            "Side",
            "Title",
            "Menu",
            "Continue",
            "New Game",
            "How to Play",
            "Load Game",
            "Settings",
        ];
        assert_eq!(names, wanted);
        let part = |name: &str| {
            screen
                .part(find_part(&screen, name).unwrap().unwrap())
                .unwrap()
        };
        let Kind::Button(button) = &part("How to Play").kind else {
            panic!("no button");
        };
        assert_eq!(button.act, Act::OpenScreen(help));
        assert_eq!(button.chosen.look.color.text(), "#FF8800");
        // The rest of the look is still there.
        assert_eq!(button.chosen.look.corners, 8.0);
        assert_eq!(part("Title").place.anchor[0], Side::End);
        let number = editor.scene_number(0);
        let Kind::Button(button) = &part("New Game").kind else {
            panic!("no button");
        };
        assert_eq!(button.act, Act::NewGame(Some(number)));
        // The answer has names again, and says where everything is.
        let text = answer.to_string();
        assert!(text.contains(r#"{"open_screen":"Help"}"#), "{text}");
        let menu = &answer["changed"].as_array().unwrap()[1]["parts"][0];
        assert_eq!(menu["drawn_at"], json!([0.0, 0.0, 640.0, 1080.0]));
        let scene = call(&mut editor, "get_scene", json!({})).unwrap();
        assert_eq!(scene["screens"][1]["opens"], json!(["Scene"]));

        let before = editor.document.clone();
        for wrong in [
            json!({ "delete": ["Help"] }),
            json!({ "add": [{ "name": "Start" }] }),
            json!({ "add": [{ "name": "New" }], "screens": [{ "name": "Gone" }] }),
            json!({ "screens": [{ "name": "Start", "opens": ["Nowhere"] }] }),
            json!({ "screens": [{ "name": "Start", "parts": [{ "part": "New" }] }] }),
            json!({ "screens": [{ "name": "Start", "parts": [{ "part": "Side", "inside": "Menu" }] }] }),
            json!({ "screens": [{ "name": "Start", "parts": [
                { "part": "Title", "set": { "loud": true } }] }] }),
            json!({ "screens": [{ "name": "Start", "parts": [
                { "part": "Title", "set": { "size": 5000 } }] }] }),
        ] {
            assert!(
                call(&mut editor, "change_screens", wrong.clone()).is_err(),
                "{wrong}"
            );
            assert!(editor.document == before, "{wrong}");
        }
        call(
            &mut editor,
            "change_screens",
            json!({ "delete": ["Start"] }),
        )
        .unwrap();
        call(&mut editor, "change_screens", json!({ "delete": ["Help"] })).unwrap();
        assert!(editor.document.screens.is_empty());
    }

    #[test]
    fn options_and_markers_are_made_by_names() {
        let mut editor = editor();
        let all = json!({
            "add": [{ "name": "Options" }],
            "screens": [{ "name": "Options", "opens": { "keys": ["I", "PadY"] }, "fades": 0.2, "parts": [
                { "part": "Volume", "kind": "slider", "set": { "value": "volume", "to": 10, "start": 7, "step": 1 } },
                { "part": "Subtitles", "kind": "switch", "set": { "slider": null } },
            ]}],
        });
        // A switch is no slider.
        assert!(call(&mut editor, "change_screens", all.clone()).is_err());
        let mut all = all;
        all["screens"][0]["parts"][1]["set"] = json!({ "start": true });
        let parts = all["screens"][0]["parts"].as_array_mut().unwrap();
        parts.push(json!({ "part": "Marker", "kind": "picture", "set": {
            "follows": "Cube", "above": 1.5, "value": "icon", "only_if": "volume > 2" } }));
        let answer = call(&mut editor, "change_screens", all).unwrap();
        let screen = &answer["changed"][0];
        assert_eq!(screen["opens"], json!({ "keys": ["I", "PadY"] }));
        assert_eq!(screen["parts"][0]["kind"]["slider"]["start"], json!(7.0));
        assert_eq!(screen["parts"][2]["follows"], "Cube");
        for wrong in [
            json!({ "opens": { "keys": ["Ö"] } }),
            json!({ "fades": 60 }),
            json!({ "press_sound": "Nothing" }),
            json!({ "parts": [{ "part": "Volume", "set": { "step": 0 } }] }),
        ] {
            let mut change = wrong.clone();
            change["name"] = "Options".into();
            let change = json!({ "screens": [change] });
            assert!(
                call(&mut editor, "change_screens", change).is_err(),
                "{wrong}"
            );
        }
    }
}
