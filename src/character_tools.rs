//! What AI tools can do with characters and their animations.

use std::{
    collections::BTreeMap,
    path::{PathBuf, absolute},
};

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    character_ui::file_names,
    cloth::{Kind, Loose},
    document::Object,
    editor::Editor,
    file_assets::FileKind,
    sound_tools::find_sound,
    tools::{Outcome, asset_file, find, find_all, needs_editing, shown},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeCharacters {
    /// The names of objects with a character in get_objects.
    objects: Vec<String>,
    /// More files with animations for the same bones: their names in the assets, or their paths. They
    /// have to be imported first, with import_model. They are added first, so that plays can name one of
    /// their animations.
    #[serde(default)]
    add_files: Vec<PathBuf>,
    /// Files that were added before, as get_objects has them.
    #[serde(default)]
    remove_files: Vec<PathBuf>,
    /// The name of the animation that it plays until a script says something else. Empty for none.
    plays: Option<String>,
    /// From -4 to 4. 1 is as it was made, and less than 0 is backwards.
    speed: Option<f32>,
    /// Over and over. Otherwise it stays as it is at the end.
    repeats: Option<bool>,
    /// How far into the animation it starts, in seconds, from 0 to 600.
    start: Option<f32>,
    /// Leaves out the way that the animation itself goes over the ground. Usual, because a script or
    /// a clip moves the object.
    in_place: Option<bool>,
    /// Lets the object go where its animations go, and stop at walls. Needs a script in the scene.
    moves_object: Option<bool>,
    /// Lets its feet stand on slopes and steps while a game with a script plays. On unless it is switched off.
    feet_on_ground: Option<bool>,
    /// Lets its body fall when it dies. Switched off, it never falls: enemies vanish, and the ready-made player
    /// starts again at once. On unless it is switched off.
    collapses: Option<bool>,
    /// The name of the sound that plays each time one of its feet lands. Empty for none. If it is a Sound
    /// Cue, its parameter Ground gets the name of the material under the foot.
    footsteps: Option<String>,
    /// Lets its eyes blink by themselves, if its face can. On unless it is switched off.
    blinks: Option<bool>,
    /// How strong shapes of its face are, by their names in get_objects, such as a smile, in addition to what
    /// its animations do: 0 is not at all and 1 as it was modelled, from -1 to 2. Others stay as they were.
    #[serde(default)]
    face: BTreeMap<String, f32>,
    /// Parts that swing, such as a cloak, a skirt or hair. What is left out stays as it was, or gets what is
    /// usual for its kind.
    #[serde(default)]
    swing: Vec<ChangeLoose>,
    /// Objects that the character holds or wears from now on. They stay with one of its bones, and keep
    /// their size. Only for one character at a time. Later, moving them with change_objects changes how
    /// they are held.
    #[serde(default)]
    attach: Vec<Attach>,
    /// The names of objects that it lets go of. They stay where they are.
    #[serde(default)]
    detach: Vec<String>,
    /// Lets all characters and particles move in the viewport while nothing plays, or no longer.
    preview: Option<bool>,
}

/// How a part of a character swings. Everything from 0 to 1, unless it says otherwise.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeLoose {
    /// One of the parts of the character in get_objects.
    part: String,
    /// False lets it follow the bones again.
    on: Option<bool>,
    /// Cloth is one sheet that is held at its top. Hair is many strips that are each held at their own
    /// top, and light acts on it as on hair.
    kind: Option<Kind>,
    /// How much of its height doesn't swing, from the top down.
    held: Option<f32>,
    /// How much it resists being bent.
    stiffness: Option<f32>,
    /// How much it goes back to how it was modelled.
    keeps_shape: Option<f32>,
    /// How quickly it comes to rest.
    damping: Option<f32>,
    /// How much the air takes it along, from 0 to 4. 1 is usual.
    wind: Option<f32>,
    /// How far it stays away from the body, in meters, from 0 to 0.2.
    gap: Option<f32>,
}

impl ChangeLoose {
    fn apply(&self, parts: &[String], all: &mut Vec<Loose>) -> Result<(), String> {
        let known = all.iter().position(|one| one.part == self.part);
        if self.on == Some(false) {
            all.retain(|one| one.part != self.part);
            return Ok(());
        }
        if known.is_none() && !parts.contains(&self.part) {
            let parts = parts.join(", ");
            return Err(format!("There is no part {:?}, only: {parts}", self.part));
        }
        let kind = self.kind.or(known.map(|at| all[at].kind));
        let kind = kind.or(Kind::of_name(&self.part)).unwrap_or_default();
        let mut one = match known {
            Some(at) if all[at].kind == kind => all[at].clone(),
            _ => kind.usual(&self.part),
        };
        for (value, given) in [
            (&mut one.held, self.held),
            (&mut one.stiffness, self.stiffness),
            (&mut one.keeps_shape, self.keeps_shape),
            (&mut one.damping, self.damping),
            (&mut one.wind, self.wind),
            (&mut one.gap, self.gap),
        ] {
            *value = given.unwrap_or(*value);
        }
        match known {
            Some(at) => all[at] = one,
            None => all.push(one),
        }
        Ok(())
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Attach {
    /// The name of the object.
    object: String,
    /// The name of a bone, such as RightHand. get_objects has all of them.
    bone: String,
    /// Puts it right at the bone. Otherwise it stays where it is, as seen from the bone when nothing plays.
    #[serde(default)]
    at_bone: bool,
}

pub fn change_characters(editor: &mut Editor, given: ChangeCharacters) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let places = find_all(editor, &given.objects)?;
    let before = editor.document.clone();
    let changed = change(editor, &places, &given);
    if changed.is_err() {
        editor.document = before;
    }
    changed?;
    if let Some(on) = given.preview {
        editor.preview_characters(on);
    }
    let answer = places.iter().map(|&place| {
        let object = &editor.document.objects[place];
        json!({ "name": object.name, "character": shown_character(editor, object) })
    });
    let answer = answer.collect();
    let what = format!("Changed the animation of {}", given.objects.join(", "));
    Ok(Outcome::Done(what, answer))
}

fn change(editor: &mut Editor, places: &[usize], given: &ChangeCharacters) -> Result<(), String> {
    for file in &given.add_files {
        let file = asset_file(editor, FileKind::Model, file)?;
        editor.add_animations(places, &file)?;
    }
    for &place in places {
        let mut object = editor.document.objects[place].clone();
        let none = || format!("{:?} has no skeleton and no animations.", object.name);
        editor.library.cast(&object).ok_or_else(none)?;
        let mut animator = object.animator.take().unwrap_or_default();
        for file in &given.remove_files {
            let path = absolute(file).unwrap_or_else(|_| file.clone());
            let known = animator
                .files
                .iter()
                .position(|own| own == file || *own == path);
            let known = known.ok_or_else(|| format!("{} was not added.", file.display()))?;
            animator.files.remove(known);
        }
        animator.speed = given.speed.unwrap_or(animator.speed);
        animator.repeats = given.repeats.unwrap_or(animator.repeats);
        animator.start = given.start.unwrap_or(animator.start);
        animator.in_place = given.in_place.unwrap_or(animator.in_place);
        animator.carries = given.moves_object.unwrap_or(animator.carries);
        animator.stands = given.feet_on_ground.unwrap_or(animator.stands);
        animator.collapses = given.collapses.unwrap_or(animator.collapses);
        if let Some(name) = &given.footsteps {
            let sound = (!name.is_empty()).then(|| find_sound(&editor.document, name));
            animator.steps = sound.transpose()?;
        }
        object.animator = Some(animator);
        let Some(cast) = editor.library.cast(&object) else {
            continue;
        };
        if let Some(animator) = &mut object.animator {
            match &given.plays {
                Some(name) if name.is_empty() => animator.clip.clear(),
                Some(name) => {
                    let clip = cast.find(name).ok_or_else(|| {
                        let known = cast.names().join(", ");
                        format!(
                            "{:?} has no animation {name:?}. It has: {known}",
                            object.name
                        )
                    })?;
                    animator.clip.clone_from(&clip.name);
                }
                // What played was from a file that is gone.
                None if !animator.clip.is_empty() && cast.find(&animator.clip).is_none() => {
                    animator.clip = cast.usual();
                }
                None => {}
            }
        }
        if let Some(animator) = &mut object.animator {
            animator.blinks = given.blinks.unwrap_or(animator.blinks);
            for (name, &strength) in &given.face {
                let face = &cast.rig.face;
                let found = face.find(name).ok_or_else(|| {
                    let known = face.shapes.join(", ");
                    format!(
                        "The face of {:?} has no {name:?}. It has: {known}",
                        object.name
                    )
                })?;
                let name = &face.shapes[found];
                match strength == 0.0 {
                    true => animator.face.remove(name),
                    false => animator.face.insert(name.clone(), strength),
                };
            }
            for change in &given.swing {
                change.apply(&cast.parts, &mut animator.loose)?;
            }
        }
        object.animator = object.animator.and_then(|own| own.kept(&cast.rig));
        object.check()?;
        editor.document.objects[place] = object;
    }
    attach(editor, places, given)?;
    Ok(())
}

fn attach(editor: &mut Editor, places: &[usize], given: &ChangeCharacters) -> Result<(), String> {
    if given.attach.is_empty() && given.detach.is_empty() {
        return Ok(());
    }
    let [owner] = *places else {
        return Err("Name one character for attach and detach.".into());
    };
    let owner = editor.document.objects[owner].name.clone();
    for name in &given.detach {
        let index = find(editor, name)?;
        let object = &mut editor.document.objects[index];
        let held = object.attached.take_if(|own| own.to == owner);
        held.ok_or_else(|| format!("{:?} is not attached to {owner:?}.", object.name))?;
    }
    for new in &given.attach {
        let index = find(editor, &new.object)?;
        let (library, document) = (&editor.library, &mut editor.document);
        library.attach(document, index, &owner, &new.bone, new.at_bone)?;
    }
    Ok(())
}

/// What an object is attached to. Nothing for others.
pub fn shown_attached(object: &Object) -> Option<Value> {
    let attached = object.attached.as_ref()?;
    Some(json!({ "to": attached.to, "bone": attached.bone }))
}

/// What a character can play, and what it plays. Nothing for other objects.
pub fn shown_character(editor: &Editor, object: &Object) -> Option<Value> {
    let cast = editor.library.cast(object)?;
    let animator = object.animator.clone().unwrap_or_default();
    let clips = cast
        .clips
        .iter()
        .map(|clip| json!({ "name": clip.name, "seconds": shown(&clip.animation.length) }));
    Some(json!({
        "animations": clips.collect::<Vec<_>>(),
        "plays": animator.clip,
        "bones": cast.rig.bones.iter().map(|bone| &bone.name).collect::<Vec<_>>(),
        "speed": shown(&animator.speed),
        "repeats": animator.repeats,
        "start": shown(&animator.start),
        "in_place": animator.in_place,
        "moves_object": animator.carries,
        "feet_on_ground": animator.stands,
        "collapses": animator.collapses,
        "files": file_names(&animator.files),
        "parts": cast.parts,
        "swinging": animator.loose.iter().map(shown).collect::<Vec<_>>(),
        "face_shapes": cast.rig.face.shapes,
        "face": animator.face.iter().map(|(name, strength)| (name, shown(strength))).collect::<BTreeMap<_, _>>(),
        "blinks": animator.blinks && cast.rig.face.can_blink(),
        "footsteps": animator.steps.and_then(|id| editor.document.sound(id)).map(|known| &known.name),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_assets::FileAct;
    use crate::{
        document::Document,
        editor::Command,
        tools::tests::{call, editor},
    };
    use std::fs::remove_dir_all;

    #[test]
    fn a_tool_changes_a_face() {
        let mut editor = editor();
        editor.run_for_tool(Command::New);
        let file = crate::model::tests::write_pillar_with_face("face-tool");
        let added = call(&mut editor, "import_model", json!({ "file": file })).unwrap();
        let place = json!({ "model": added["added"] });
        let added = call(&mut editor, "place_model", place).unwrap();
        remove_dir_all(file.parent().unwrap()).unwrap();
        let name = added["added"][0].as_str().unwrap().to_owned();
        let change = json!({ "objects": [name], "face": { "bulge": 0.5 }, "blinks": false });
        let answer = call(&mut editor, "change_characters", change).unwrap();
        let character = &answer[0]["character"];
        assert_eq!(character["face_shapes"], json!(["Bulge", "Blink"]));
        assert_eq!(character["face"], json!({ "Bulge": 0.5 }));
        assert_eq!(character["blinks"], false);
        for wrong in [json!({ "Smile": 1.0 }), json!({ "Bulge": 9.0 })] {
            let change = json!({ "objects": [name], "face": wrong });
            assert!(call(&mut editor, "change_characters", change).is_err());
        }
        let change = json!({ "objects": [name], "face": { "Bulge": 0.0 } });
        let answer = call(&mut editor, "change_characters", change).unwrap();
        assert_eq!(answer[0]["character"]["face"], json!({}));
    }

    #[test]
    fn a_tool_chooses_what_a_character_plays() {
        let mut editor = editor();
        editor.run_for_tool(Command::New);
        let file = crate::model::tests::write_pillar("characters");
        let added = call(&mut editor, "import_model", json!({ "file": file })).unwrap();
        let place = json!({ "model": added["added"] });
        let added = call(&mut editor, "place_model", place).unwrap();
        let name = added["added"][0].as_str().unwrap().to_owned();
        let animations = added["characters"][&name].as_array().unwrap();
        assert_eq!(animations.len(), 2);
        let get = json!({ "objects": [name] });
        let object = call(&mut editor, "get_objects", get.clone()).unwrap();
        // It stands still by itself.
        assert_eq!(object[0]["character"]["plays"], "Idle");
        let wave = file.with_file_name("wave.gltf");
        let change = json!({
            "objects": [name], "add_files": [wave], "plays": "wave", "speed": -0.5, "start": 0.25,
            "repeats": false, "preview": true
        });
        assert!(call(&mut editor, "change_characters", change.clone()).is_err());
        call(&mut editor, "import_model", json!({ "file": wave })).unwrap();
        let answer = call(&mut editor, "change_characters", change).unwrap();
        let character = &answer[0]["character"];
        assert_eq!(character["plays"], "wave");
        assert_eq!(character["animations"].as_array().unwrap().len(), 3);
        assert!(editor.is_previewing_characters());
        let sound = r#"{"id": 7, "name": "Steps", "file": "steps.ogg"}"#;
        let sound = serde_json::from_str(sound).unwrap();
        editor.document.sounds.push(std::sync::Arc::new(sound));
        let walk = json!({ "objects": [name], "footsteps": "Steps" });
        let answer = call(&mut editor, "change_characters", walk).unwrap();
        assert_eq!(answer[0]["character"]["footsteps"], "Steps");
        let gone = json!({ "objects": [name], "footsteps": "Clogs" });
        assert!(call(&mut editor, "change_characters", gone).is_err());
        let off = json!({ "objects": [name], "footsteps": "" });
        call(&mut editor, "change_characters", off).unwrap();
        editor.document.sounds.clear();
        editor.advance(0.5);
        assert_eq!(editor.shown_time(), 0.5);
        // What is wrong changes nothing.
        let before = editor.document.clone();
        for wrong in [
            json!({ "objects": [name], "plays": "Fly" }),
            json!({ "objects": [name], "speed": 40 }),
            json!({ "objects": [name], "add_files": [wave] }),
            json!({ "objects": [name], "remove_files": ["nothing.glb"] }),
            json!({ "objects": ["Cube"], "plays": "Idle" }),
            json!({ "objects": [name], "add_files": ["nothing.glb"] }),
        ] {
            assert!(
                call(&mut editor, "change_characters", wrong.clone()).is_err(),
                "{wrong}"
            );
            assert!(editor.document == before);
        }
        // It is in the scene's file, by a path that moves along with it.
        let scene = file.with_file_name("scene.json");
        editor.save_file(scene.clone()).unwrap();
        let text = std::fs::read_to_string(&scene).unwrap();
        assert!(
            text.contains(r#""wave.gltf""#) && text.contains(r#""clip": "wave""#),
            "{text}"
        );
        call(&mut editor, "open_scene", json!({ "file": "scene.json" })).unwrap();
        let again = call(&mut editor, "get_objects", get).unwrap();
        assert_eq!(again[0]["character"], *character);
        // Without its file, it stands still again. Undo takes that back.
        let remove = json!({ "objects": [name], "remove_files": [wave] });
        let answer = call(&mut editor, "change_characters", remove).unwrap();
        assert_eq!(answer[0]["character"]["plays"], "Idle");
        call(&mut editor, "undo", json!({})).unwrap();
        let object = editor
            .document
            .objects
            .iter()
            .find(|object| object.name == name);
        assert_eq!(object.unwrap().animator.as_ref().unwrap().clip, "wave");
        remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_file_with_only_animations_goes_to_the_selected_character() {
        let mut editor = editor();
        editor.run_for_tool(Command::New);
        let file = crate::model::tests::write_pillar("dropped");
        let wave = file.with_file_name("wave.gltf");
        editor.run_for_tool(Command::Select(None));
        let objects = editor.document.objects.len();
        let imported = call(&mut editor, "import_model", json!({ "file": wave })).unwrap();
        assert_eq!(imported["animations"], json!(["wave"]));
        let place = json!({ "model": imported["added"] });
        assert!(call(&mut editor, "place_model", place).is_err());
        editor.run_for_tool(Command::ImportFile(file.clone()));
        let pillar = editor.document.files.last().unwrap().id;
        editor.run_for_tool(Command::File(FileAct::Place(pillar, None)));
        assert_eq!(editor.document.objects.len(), objects + 1);
        // As in the window, where the inspector shows the object now.
        editor.materials.asset = None;
        // A second one, which takes it at the same time.
        editor.run_for_tool(Command::Duplicate);
        editor.run_for_tool(Command::ToggleSelected(objects));
        editor.run_for_tool(Command::AddAnimations(wave.clone()));
        assert_eq!(editor.document.objects.len(), objects + 2);
        for object in &editor.document.objects[objects..] {
            let animator = object.animator.as_ref().unwrap();
            assert!(animator.clip == "Idle" && animator.files == [wave.clone()]);
            assert_eq!(editor.library.cast(object).unwrap().names().len(), 3);
        }
        remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_character_is_found_where_it_is_seen() {
        let mut library = crate::document::Library::new();
        let file = crate::model::tests::write_pillar("found");
        let mut object = library.import(&file).unwrap().0.remove(0);
        remove_dir_all(file.parent().unwrap()).unwrap();
        let hits = |object: &Object, time, x| {
            let bent = library.bent(object, time).unwrap();
            bent.hit(glam::vec3(x, 1.0, 5.0), glam::Vec3::NEG_Z)
                .is_some()
        };
        assert!(hits(&object, 0.9, 0.0) && !hits(&object, 0.9, -0.9));
        object.animator.as_mut().unwrap().clip = "Lean".into();
        assert!(hits(&object, 0.9, -0.9) && !hits(&object, 0.0, -0.9));
        assert!(
            library
                .bent(&object, 0.9)
                .unwrap()
                .points()
                .any(|point| point.x < -0.9)
        );
    }

    #[test]
    fn scenes_from_before_there_were_characters_still_open() {
        let text = serde_json::to_string(&Document::default()).unwrap();
        assert!(!text.contains("animator"));
        let object: Object = serde_json::from_str(r#"{"shape": "model", "animator": {}}"#).unwrap();
        assert_eq!(
            object.animator,
            Some(crate::characters::Animator::default())
        );
    }

    #[test]
    fn a_tool_lets_parts_of_a_character_swing() {
        let mut editor = editor();
        editor.run_for_tool(Command::New);
        let file = crate::model::tests::write_pillar_of("loose", "Red Cloak");
        let added = call(&mut editor, "import_model", json!({ "file": file })).unwrap();
        let place = json!({ "model": added["added"] });
        let added = call(&mut editor, "place_model", place).unwrap();
        let name = added["added"][0].as_str().unwrap().to_owned();
        let get = json!({ "objects": [name] });
        let shown = call(&mut editor, "get_objects", get.clone()).unwrap();
        // It swings by itself, because of its name.
        let character = &shown[0]["character"];
        assert_eq!(character["parts"], json!(["Red Cloak"]));
        assert_eq!(character["swinging"][0]["part"], "Red Cloak");
        assert_eq!(character["swinging"][0]["kind"], "Cloth");
        let mut swing = |change: serde_json::Value| {
            let change = json!({ "objects": [name], "swing": [change] });
            let before = editor.document.clone();
            let answer = call(&mut editor, "change_characters", change);
            if answer.is_err() {
                assert!(editor.document == before);
            }
            answer.map(|answer| answer[0]["character"]["swinging"].clone())
        };
        let changed = swing(json!({ "part": "Red Cloak", "stiffness": 0.8 })).unwrap();
        assert_eq!(changed[0]["stiffness"], 0.8);
        assert!(swing(json!({ "part": "Red Cloak", "stiffness": 3 })).is_err());
        assert!(swing(json!({ "part": "Hat" })).is_err());
        let changed = swing(json!({ "part": "Red Cloak", "kind": "Hair", "wind": 2 })).unwrap();
        assert_eq!(
            (&changed[0]["kind"], &changed[0]["wind"]),
            (&json!("Hair"), &json!(2.0))
        );
        assert_eq!(changed.as_array().unwrap().len(), 1);

        let scene = file.with_file_name("scene.json");
        let again = |editor: &mut crate::editor::Editor| {
            editor.save_file(scene.clone()).unwrap();
            call(editor, "open_scene", json!({ "file": "scene.json" })).unwrap();
            let shown = call(editor, "get_objects", get.clone()).unwrap();
            shown[0]["character"]["swinging"].clone()
        };
        assert_eq!(again(&mut editor), changed);
        // What was switched off stays so, and so does what older scenes have.
        let off = json!({ "objects": [name], "swing": [{ "part": "Red Cloak", "on": false }] });
        call(&mut editor, "change_characters", off).unwrap();
        assert_eq!(again(&mut editor), json!([]));
        assert!(!std::fs::read_to_string(&scene).unwrap().contains("loose"));
        remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
