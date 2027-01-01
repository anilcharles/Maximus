//! What AI tools can do with the Mixer.

use std::sync::Arc;

use rmcp::model::JsonObject;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    document::Document,
    editor::Editor,
    mixer::{Group, MASTER, Mixer},
    sound_tools::new_name,
    tools::{Outcome, all_or_nothing, needs_editing, shown},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeMixer {
    /// Groups to make or change, one after the other.
    #[serde(default)]
    groups: Vec<GroupChange>,
    /// Names of groups to delete. What is in one goes to the group around it.
    #[serde(default)]
    delete: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GroupChange {
    /// Which one. A group that isn't there is made. All are in Master.
    name: String,
    /// What changes: name, inside (the name of the group that it is in), volume (-60 to 6 in decibels, 0
    /// leaves it as it is, and -60 is silent), muted, solo (only groups with it are heard), at_once
    /// (how many of its sounds play at the same time, 1 to 256), when_full (quietest_stops,
    /// farthest_stops, oldest_stops or new_dont_start), make_way (it gets quieter while another group
    /// is heard: group, a name or null, by, 0 to 40 decibels, and down and back, the seconds that it
    /// takes), and effects: low_cut and high_cut (in hertz, 20 to 20000), echo (how much goes to
    /// the echo of a volume, 0 to 1), compressor (what is louder than this is held back, -60 to 0
    /// decibels) and limiter (nothing gets louder, -20 to 0), each as {"on": true, "at": a number}, and
    /// strength (of the compressor, 1 to 20).
    #[serde(default)]
    set: JsonObject,
}

pub fn find_group(document: &Document, name: &str) -> Result<u32, String> {
    let known = document.mixer.called(name).map(|group| group.id);
    known.ok_or_else(|| format!("There is no group called {name:?} in the Mixer."))
}

/// What a group is called, or the one that is there for all without one.
pub fn group_name(document: &Document, id: Option<u32>) -> String {
    let mixer = &document.mixer;
    let group = mixer.group(mixer.known(id));
    group.map_or_else(String::new, |group| group.name.clone())
}

/// Puts new values over old ones, also inside of them.
fn put(value: &mut Value, set: JsonObject, where_: &str) -> Result<(), String> {
    for (name, new) in set {
        let Some(old) = value.get_mut(&name) else {
            return Err(format!("There is no {name:?} in {where_}."));
        };
        match new {
            Value::Object(new) if old.is_object() => put(old, new, &name)?,
            new => *old = new,
        }
    }
    Ok(())
}

fn change_group(editor: &mut Editor, mut change: GroupChange) -> Result<(), String> {
    let id = match find_group(&editor.document, &change.name) {
        Ok(id) => id,
        Err(_) => Arc::make_mut(&mut editor.document.mixer).add(&change.name, MASTER)?,
    };
    let name = new_name(&mut change.set)?;
    if change.set.contains_key("id") {
        return Err("The id can't be set.".into());
    }
    if let Some(inside) = change.set.get_mut("inside") {
        let name = inside.as_str().ok_or("inside should be a name.")?;
        *inside = find_group(&editor.document, name)?.into();
    }
    if let Some(way) = change.set.get_mut("make_way") {
        if way.is_null() {
            *way = json!({ "group": null });
        }
        if let Some(name) = way.get("group").and_then(Value::as_str) {
            way["group"] = find_group(&editor.document, name)?.into();
        }
    }
    let mixer = Arc::make_mut(&mut editor.document.mixer);
    let mut value = shown(mixer.group(id).ok_or("It is gone.")?);
    put(&mut value, change.set, "a group")?;
    let mut new: Group = serde_json::from_value(value).map_err(|error| error.to_string())?;
    new.name = name.unwrap_or(new.name);
    if id == MASTER && (new.solo || new.make_way.group.is_some() || new.name != "Master") {
        return Err(
            "The Master can't be renamed, and has no solo and nothing to make way for.".into(),
        );
    }
    mixer.change(new)
}

pub fn change_mixer(editor: &mut Editor, given: ChangeMixer) -> Result<Outcome, String> {
    needs_editing(editor)?;
    all_or_nothing(editor, |editor| {
        for change in given.groups {
            let name = change.name.clone();
            change_group(editor, change).map_err(|error| format!("{name}: {error}"))?;
        }
        for name in given.delete {
            let id = find_group(&editor.document, &name)?;
            editor.document.delete_group(id)?;
        }
        Ok(())
    })?;
    editor.materials.check(&editor.document);
    let answer = shown_mixer(&editor.document.mixer);
    Ok(Outcome::Done("Changed the Mixer".into(), answer))
}

/// All groups, each with what isn't as in a new one.
pub fn shown_mixer(mixer: &Mixer) -> Value {
    let usual = shown(&Group::default());
    let groups = mixer.order().into_iter().map(|(group, _)| {
        let mut value = shown(group);
        if let Some(value) = value.as_object_mut() {
            value.retain(|name, value| name == "volume" || usual[name.as_str()] != *value);
            value.remove("id");
        }
        value["name"] = group.name.clone().into();
        if group.id != MASTER {
            let around = mixer.group(group.inside);
            value["inside"] = around.map(|group| group.name.clone()).into();
        }
        let way = group.make_way.group.and_then(|id| mixer.group(id));
        if let Some(way) = way {
            value["make_way"]["group"] = way.name.clone().into();
        }
        value
    });
    groups.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::tests::{call, editor};

    #[test]
    fn groups_are_made_changed_and_deleted() {
        let mut editor = editor();
        let all = json!({ "groups": [
            { "name": "Steps", "set": {
                "inside": "Effects", "volume": -6, "at_once": 4, "when_full": "oldest_stops",
                "effects": { "low_cut": { "on": true }, "echo": { "on": true, "at": 0.5 } },
            } },
            { "name": "Music", "set": { "make_way": { "group": "Voices", "by": 12 } } },
        ] });
        let answer = call(&mut editor, "change_mixer", all).unwrap();
        let named = |answer: &Value, name: &str| {
            let groups = answer.as_array().unwrap().iter();
            let mut groups = groups.filter(|group| group["name"] == name);
            groups.next().cloned()
        };
        let steps = named(&answer, "Steps").unwrap();
        assert_eq!(steps["inside"], "Effects");
        assert_eq!(
            steps["effects"]["low_cut"],
            json!({ "on": true, "at": 80.0 })
        );
        let music = named(&answer, "Music").unwrap();
        assert_eq!(music["make_way"]["group"], "Voices");
        assert_eq!(music["make_way"]["by"], 12.0);
        let scene = call(&mut editor, "get_scene", json!({})).unwrap();
        assert_eq!(scene["mixer"], answer);

        let before = editor.document.clone();
        for set in [
            json!({ "volume": 20 }),
            json!({ "loud": 1 }),
            json!({ "inside": "Nowhere" }),
            json!({ "inside": "Steps" }),
            json!({ "make_way": { "group": "Steps" } }),
            json!({ "effects": { "echo": 1 } }),
            json!({ "id": 9 }),
        ] {
            let wrong = json!({ "groups": [
                { "name": "New" },
                { "name": "Effects", "set": set },
            ] });
            assert!(
                call(&mut editor, "change_mixer", wrong.clone()).is_err(),
                "{wrong}"
            );
            assert!(editor.document == before);
        }
        let calm = json!({
            "groups": [{ "name": "Music", "set": { "make_way": null } }],
            "delete": ["Effects"],
        });
        let answer = call(&mut editor, "change_mixer", calm).unwrap();
        assert!(named(&answer, "Effects").is_none());
        assert_eq!(named(&answer, "Steps").unwrap()["inside"], "Master");
        assert!(
            named(&answer, "Music")
                .unwrap()
                .get("make_way")
                .is_none_or(|way| way["group"].is_null())
        );
        let master = json!({ "delete": ["Master"] });
        assert!(call(&mut editor, "change_mixer", master).is_err());
    }
}
