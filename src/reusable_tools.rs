//! What AI tools can do with reusable objects.

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    document::{Document, Object},
    editor::Editor,
    material_editor::Asset,
    reusable::PARTS,
    tools::{Outcome, add, find_all, named, needs_editing, point},
};

/// How many one call can put into a scene.
const MOST: usize = 2000;

#[derive(Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Change {
    /// Makes a reusable object of the first of the objects. All of them follow it then, if they were
    /// alike before.
    Save,
    /// Puts copies that follow it into the open scene, one for each of the places.
    Place,
    /// Gives what was changed about the one object to the reusable one that it follows, and so to all
    /// that follow it, in every scene.
    Update,
    /// Takes back what is different about the objects, or only the named parts.
    Reset,
    /// Makes a variant: another reusable object that follows this one in what it doesn't change. With one
    /// object, it has the changes of that, which follows the variant from then on.
    Variant,
    /// The objects follow nothing any more.
    Unlink,
    Rename,
    /// Deletes a reusable object. What followed it stays as it is.
    Delete,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeReusables {
    action: Change,
    /// The name of the reusable object, for place, variant, rename and delete.
    reusable: Option<String>,
    /// The names of objects in the open scene, for save, update, reset, variant and unlink.
    #[serde(default)]
    objects: Vec<String>,
    /// For rename, and if you like for save and variant.
    new_name: Option<String>,
    /// For place.
    #[serde(default)]
    places: Vec<Place>,
    /// For reset: only these, by the names that get_objects gives under own.
    #[serde(default)]
    parts: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Place {
    position: [f32; 3],
    /// In degrees, as in add_objects.
    #[serde(default)]
    rotation: [f32; 3],
}

fn find_reusable(document: &Document, name: &str) -> Result<u32, String> {
    let known = document.reusable_called(name).map(|known| known.id);
    known.ok_or_else(|| {
        let names = document.reusables.iter().map(|known| known.name.as_str());
        let names: Vec<_> = names.take(200).collect();
        match names.is_empty() {
            true => "There are no reusable objects yet. Make one with save.".into(),
            false => format!(
                "No reusable object is called {name:?}. There is: {}.",
                names.join(", ")
            ),
        }
    })
}

/// A reusable object for change_folders.
pub fn reusable_asset(document: &Document, name: &str) -> Option<Asset> {
    let known = document.reusable_called(name)?;
    Some(Asset::Reusable(known.id))
}

pub fn change_reusables(editor: &mut Editor, given: ChangeReusables) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let places = match given.objects.is_empty() {
        true => Vec::new(),
        false => find_all(editor, &given.objects)?,
    };
    let one = || match places[..] {
        [place] => Ok(place),
        _ => Err("This needs exactly one object.".to_string()),
    };
    let some = || match places.is_empty() {
        true => Err("This needs objects.".to_string()),
        false => Ok(places.clone()),
    };
    let reusable = || {
        let name = given.reusable.as_deref();
        find_reusable(
            &editor.document,
            name.ok_or("This needs the name of a reusable object.")?,
        )
    };
    let mut document = editor.document.clone();
    let name_it = |document: &mut Document, id: u32| match &given.new_name {
        Some(name) if name.trim().is_empty() => Err("It needs a name.".to_string()),
        Some(name) => document.rename_reusable(id, name),
        None => Ok(()),
    };
    let what = match given.action {
        Change::Save => {
            let all = some()?;
            let id = document.save_reusable(all[0])?;
            let source = document.reusable(id).ok_or("It was not saved.")?.clone();
            for &place in &all[1..] {
                let object = &mut document.objects[place];
                let parts: Vec<_> = object.differences(&source.object).collect();
                if let Some(part) = parts.iter().find(|part| part.name != "scale") {
                    return Err(format!(
                        "{} is not like the first one: its {} is different. Make a variant of it instead.",
                        object.name, part.name
                    ));
                }
                object.reusable = Some(id);
            }
            name_it(&mut document, id)?;
            "Made a reusable object".into()
        }
        Change::Place => {
            let id = reusable()?;
            if given.places.is_empty() || given.places.len() > MOST {
                return Err(format!("This needs from 1 to {MOST} places."));
            }
            let objects = given.places.iter().map(|place| {
                let turn = point(place.rotation)?;
                Ok(Object {
                    rotation: turn,
                    ..document.one_of(id, point(place.position)?)?
                })
            });
            let objects = objects.collect::<Result<Vec<_>, String>>()?;
            let names = add(editor, objects);
            return Ok(Outcome::Done(
                format!("Added {}", named(&names)),
                json!({ "added": names }),
            ));
        }
        Change::Update => {
            let id = document.update_reusable(one()?)?;
            let name = document.reusable(id).map(|known| known.name.clone());
            format!("Updated {}", name.unwrap_or_default())
        }
        Change::Reset => {
            for name in &given.parts {
                if !PARTS.iter().any(|part| part.name == name) {
                    let names: Vec<_> = PARTS.iter().map(|part| part.name).collect();
                    let names = names.join(", ");
                    return Err(format!("There is no part {name:?}. There is: {names}."));
                }
            }
            for place in some()? {
                if given.parts.is_empty() {
                    document.reset_object(place, None)?;
                }
                for part in &given.parts {
                    document.reset_object(place, Some(part))?;
                }
            }
            format!("Reset {}", named(&given.objects))
        }
        Change::Variant => {
            let id = match places.is_empty() {
                true => document.add_variant(reusable()?)?,
                false => document.save_variant(one()?)?,
            };
            name_it(&mut document, id)?;
            "Made a variant".into()
        }
        Change::Unlink => {
            for place in some()? {
                document.objects[place].reusable = None;
            }
            format!("Unlinked {}", named(&given.objects))
        }
        Change::Rename => {
            let id = reusable()?;
            if given.new_name.is_none() {
                return Err("This needs a new_name.".into());
            }
            name_it(&mut document, id)?;
            "Renamed a reusable object".into()
        }
        Change::Delete => {
            document.delete_reusable(reusable()?)?;
            "Deleted a reusable object".into()
        }
    };
    editor.document = document;
    editor.materials.check(&editor.document);
    let answer = json!({ "reusable_objects": shown_reusables(&editor.document) });
    Ok(Outcome::Done(what, answer))
}

/// All of them, for get_scene.
pub fn shown_reusables(document: &Document) -> Value {
    let all = document.reusables.iter().map(|known| {
        let mut value = json!({
            "name": known.name,
            "shape": known.object.shape,
            "in_this_scene": document.followers(known.id).count(),
        });
        let base = known.base.and_then(|base| document.reusable(base));
        if let Some(base) = base {
            value["variant_of"] = base.name.clone().into();
            let parts = known.object.differences(&base.object);
            value["own"] = parts.map(|part| part.name).collect();
        }
        value
    });
    all.collect()
}

/// What an object follows, and what it has for itself, for get_objects.
pub fn shown_source(document: &Document, object: &Object) -> Option<Value> {
    let source = document.source_of(object)?;
    let own = object.differences(&source.object).map(|part| part.name);
    Some(json!({ "follows": source.name, "own": own.collect::<Vec<_>>() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        editor::Command,
        scene_tabs::SceneAct,
        tools::tests::{call, editor},
    };

    #[test]
    fn a_tool_makes_and_changes_reusable_objects() {
        let mut editor = editor();
        editor.run_for_tool(Command::New);
        let add = json!({ "objects": [{ "shape": "cube", "name": "Crate", "color": [1, 0, 0] }] });
        call(&mut editor, "add_objects", add).unwrap();
        let change = |editor: &mut Editor, given| call(editor, "change_reusables", given);
        let save = json!({ "action": "save", "objects": ["Crate"] });
        let answer = change(&mut editor, save).unwrap();
        assert_eq!(answer["reusable_objects"][0]["name"], "Crate");
        let places =
            json!([{ "position": [3, 0, 0] }, { "position": [5, 0, 0], "rotation": [0, 45, 0] }]);
        let place = json!({ "action": "place", "reusable": "Crate", "places": places });
        let added = change(&mut editor, place.clone()).unwrap();
        let names = added["added"].as_array().unwrap().clone();
        assert_eq!(names.len(), 2);

        let green = json!({ "changes": [{ "object": names[0], "set": { "color": [0, 1, 0] } }] });
        call(&mut editor, "change_objects", green).unwrap();
        let seen = call(&mut editor, "get_objects", json!({ "objects": [names[0]] })).unwrap();
        assert_eq!(
            seen[0]["reusable"],
            json!({ "follows": "Crate", "own": ["color"] })
        );
        let variant =
            json!({ "action": "variant", "objects": [names[0]], "new_name": "Green Crate" });
        change(&mut editor, variant).unwrap();
        let big = json!({ "changes": [{ "object": "Crate", "set": { "scale": [2, 2, 2] } }] });
        call(&mut editor, "change_objects", big).unwrap();
        change(
            &mut editor,
            json!({ "action": "update", "objects": ["Crate"] }),
        )
        .unwrap();
        let scale = editor.document.objects.last().unwrap().scale.x;
        assert_eq!(scale, 2.0);
        let green = editor.document.reusable_called("Green Crate").unwrap();
        assert_eq!(
            (green.object.scale.x, green.object.color),
            (2.0, [0.0, 1.0, 0.0])
        );

        // Another scene has them too.
        editor.run_for_tool(Command::Scene(SceneAct::Add));
        change(&mut editor, place).unwrap();
        assert_eq!(editor.document.objects.last().unwrap().scale.x, 2.0);
        let wrong = json!({ "action": "place", "reusable": "Barrel", "places": [{ "position": [0, 0, 0] }] });
        assert!(
            change(&mut editor, wrong)
                .unwrap_err()
                .contains("Green Crate")
        );
        change(
            &mut editor,
            json!({ "action": "delete", "reusable": "Crate" }),
        )
        .unwrap();
        assert!(
            editor
                .document
                .objects
                .iter()
                .all(|object| object.reusable.is_none())
        );
        call(&mut editor, "undo", json!({})).unwrap();
        assert!(
            editor
                .document
                .objects
                .iter()
                .any(|object| object.reusable.is_some())
        );
    }
}
