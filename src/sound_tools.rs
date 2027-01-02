//! What AI tools can do with sounds.

use std::{collections::HashMap, path::PathBuf};

use rmcp::model::JsonObject;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    cue_graph::arrange,
    cues::{self, Cue, CueKind, CueNode, word},
    document::{Document, Object},
    editor::Editor,
    hearing::{At, OWN, Order},
    made_tools::{
        MusicChange, SynthChange, change_music, change_synth, hit_name, section_name, shown_music,
        shown_synth,
    },
    material_editor::Asset,
    mixer::PRIORITY,
    mixer_tools::{find_group, group_name},
    music::SECTION,
    sound_editor::SoundAct,
    sounds::{Attenuation, AttenuationAsset, Echo, ObjectSound, PITCH, SoundAsset, VOLUME},
    tools::{Outcome, all_or_nothing, find, folder, needs_editing, shown},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeSounds {
    /// Files to add to the assets: .wav, .ogg, .mp3 or .flac.
    #[serde(default)]
    import: Vec<ImportSound>,
    /// Attenuations to make or change. They say how sounds get quieter with the distance, and several
    /// sounds can share one.
    #[serde(default)]
    attenuations: Vec<Changed>,
    /// Sound Cues to make or change. A cue is a sound of the assets that plays others by rules, such as one
    /// of five steps, a little higher or lower each time. Objects and scripts play it like any other sound.
    #[serde(default)]
    cues: Vec<CueChange>,
    /// Synths to make or change. A synth is a sound of the assets that is computed while it plays, such as an
    /// engine that gets higher with its speed, without a file.
    #[serde(default)]
    synths: Vec<SynthChange>,
    /// Music to make or change. It has sections such as calm and fight, each with a loop for every layer, and goes
    /// from one to another on the beat.
    #[serde(default)]
    music: Vec<MusicChange>,
    /// Sounds of the assets to change. What can be set: name, volume (0 to 4, 1 is as loud as the file),
    /// pitch (0.1 to 4, 2 is twice as fast), repeats, streams (read from the disk while it plays, for
    /// music and other long ones), plays_in_pause, group (the name of one of the Mixer: see change_mixer),
    /// priority (1 to 10, those with more stay when a group is full), and attenuation (a name or null),
    /// for when a script plays it in a place. The volume and pitch of a cue are in its output, and it
    /// repeats with a loop, so it has only name, group, priority, plays_in_pause and attenuation. Synths and
    /// music have the same.
    #[serde(default)]
    sounds: Vec<Changed>,
    /// Objects that play a sound, or stop doing so. What can be set: sound (the name of one), volume, pitch,
    /// starts (false waits for a script, or until the object breaks), everywhere (equally loud wherever the camera is, such as
    /// music), group (the name of one of the Mixer, or null for that of the sound), around (null, or an
    /// object with wait, distance and above, for a sound that plays again and again around the camera, such as
    /// birds: wait has the least and the most seconds in between, distance the same in meters from the camera,
    /// and above is how many meters higher it can be. The attenuation is then the area where the camera
    /// has to be), and attenuation: the name of a shared one, or an object with what one can have, for this
    /// object alone. With set null, the object has no sound any more.
    #[serde(default)]
    objects: Vec<ObjectChange>,
    /// Names of sounds and attenuations to delete. Nothing may use them any more.
    #[serde(default)]
    delete: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ImportSound {
    /// The whole path, or one from the folder that list_scenes gives.
    file: PathBuf,
    /// What scripts call it. Without one, it is called like its file.
    name: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Changed {
    /// Which one. An attenuation that isn't there is made.
    name: String,
    /// What changes. An attenuation has name, form (sphere, capsule, box or cone), size (three numbers
    /// in meters in which it is as loud as it gets: the radius of a sphere or cone, the radius and
    /// half height of a capsule, or half of each side of a box), angles (two, in degrees from the
    /// middle of a cone: loud inside the first, silent outside the second), falloff (meters from
    /// there to silence, 0.1 to 5000), curve (linear, logarithmic, inverse, log_reverse, natural or
    /// custom), points (of a custom curve: pairs of the part of the way and how loud it is, from 0 to 1),
    /// directional, and from 0 to 1: air (duller with the distance), walls (quieter behind something)
    /// and echo (how much goes to the echo of a volume). And doppler, from 0 to 5: higher while it comes
    /// closer and lower while it goes away, where 1 is as in the air. binaural (true lets it come from all
    /// around for headphones), and reflections, from 0 to 4: how loud it comes back from the real walls
    /// of the scene, where 1 is as in reality. sounds_like of an object says what such a wall is made of.
    set: JsonObject,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CueChange {
    /// Which one. A cue that isn't there is made.
    name: String,
    /// All nodes of its graph, in the place of those it had. Each is an object with id (a number of its own; 1
    /// is for the output), kind, inputs (a list of {"from": the id of a node, "value": a number}), and
    /// if you like label (what it is called) and at (two numbers, its place; without it for any node, all are
    /// put in order). Kinds, with what else each has: output (volume, pitch); sound (sound: the name of a sound
    /// or another cue); random (no_repeat; the value of an input is how often it comes, 0 to 1); in_order;
    /// switch and blend (by: the id of a parameter. A switch plays the input that has the place of the
    /// choice; a blend goes from input to input, where value is the number of each, or meters from the
    /// camera without by); delay (from, to, in seconds); loop (times, 0 is without an end); series (one after
    /// another); mix (all together; value is the volume); vary (volume in decibels, and pitch as a part, such as 0.08, both up and
    /// down); fade (in, hold, out, in seconds; with hold 0 it ends by itself); cut (low, high, in hertz); attenuation
    /// (attenuation: a name); doppler (amount); parameter (name, choices: words or an empty list for a number,
    /// value: the number, or the place of a choice, limits: two numbers or null); comment (size: two numbers). What a script changes with
    /// set is a parameter.
    nodes: Vec<JsonObject>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ObjectChange {
    /// The name of the object.
    object: String,
    set: Option<JsonObject>,
}

pub fn find_sound(document: &Document, name: &str) -> Result<u32, String> {
    let known = document.sounds.iter().find(|known| known.name == name);
    let known = known.map(|known| known.id);
    known.ok_or_else(|| format!("There is no sound called {name:?} in the assets."))
}

fn find_attenuation(document: &Document, name: &str) -> Result<u32, String> {
    let mut all = document.attenuations.iter();
    let known = all.find(|known| known.name == name);
    let known = known.map(|known| known.id);
    known.ok_or_else(|| format!("There is no attenuation called {name:?}."))
}

/// A sound or an attenuation, for change_folders.
pub fn sound_asset(document: &Document, name: &str) -> Option<Asset> {
    let sound = find_sound(document, name).map(Asset::Sound);
    sound
        .or_else(|_| find_attenuation(document, name).map(Asset::Attenuation))
        .ok()
}

/// Puts new values in the place of old ones.
pub fn with<T: Serialize + DeserializeOwned>(
    known: &T,
    set: JsonObject,
    names: &[&str],
) -> Result<T, String> {
    let mut value = shown(known);
    for (name, new) in set {
        if !names.contains(&name.as_str()) {
            return Err(format!(
                "{name:?} can't be set here, only {}.",
                names.join(", ")
            ));
        }
        value[name] = new;
    }
    serde_json::from_value(value).map_err(|error| error.to_string())
}

pub fn is_within(what: &str, value: f32, [low, high]: [f32; 2]) -> Result<(), String> {
    match (low..=high).contains(&value) {
        true => Ok(()),
        false => Err(format!("The {what} should be from {low} to {high}.")),
    }
}

const ATTENUATION: [&str; 13] = [
    "doppler",
    "binaural",
    "reflections",
    "form",
    "size",
    "angles",
    "falloff",
    "curve",
    "points",
    "directional",
    "air",
    "walls",
    "echo",
];

fn with_settings(known: &Attenuation, set: JsonObject) -> Result<Attenuation, String> {
    let new = with(known, set, &ATTENUATION)?;
    new.check()
        .map_err(|_| "A number of the attenuation is too large or too small.")?;
    Ok(new)
}

/// The name that something should have. It isn't a setting like the others.
pub fn new_name(set: &mut JsonObject) -> Result<Option<String>, String> {
    match set.remove("name") {
        None => Ok(None),
        Some(Value::String(name)) if !name.trim().is_empty() => Ok(Some(name)),
        Some(_) => Err("A name should be some text.".into()),
    }
}

/// Turns the name of an attenuation into its id.
fn with_id(document: &Document, value: &Value) -> Result<Value, String> {
    match value {
        Value::Null => Ok(Value::Null),
        Value::String(name) => Ok(find_attenuation(document, name)?.into()),
        _ => Err("The attenuation should be a name or null.".into()),
    }
}

/// The same for the name of a group.
fn with_group(document: &Document, value: &Value) -> Result<Value, String> {
    match value {
        Value::Null => Ok(Value::Null),
        Value::String(name) => Ok(find_group(document, name)?.into()),
        _ => Err("The group should be a name or null.".into()),
    }
}

/// Every kind of node as it is when it is new, by the name that files have for it.
fn kinds() -> HashMap<String, CueKind> {
    let comment = CueKind::Comment {
        size: [240.0, 160.0],
    };
    let output = Cue::default().nodes.swap_remove(0).kind;
    let all = CueKind::all().into_iter().chain([output, comment]);
    all.map(|kind| {
        (
            shown(&kind)["kind"].as_str().unwrap_or("").to_string(),
            kind,
        )
    })
    .collect()
}

pub fn read_node(document: &Document, mut set: JsonObject) -> Result<CueNode, String> {
    let kinds = kinds();
    let kind = set.remove("kind");
    let name = kind.as_ref().and_then(Value::as_str).unwrap_or("nothing");
    let kind = kinds.get(name).ok_or_else(|| {
        let mut names: Vec<_> = kinds.keys().map(String::as_str).collect();
        names.sort_unstable();
        format!(
            "The kind of a node is one of {}, not {name}.",
            names.join(", ")
        )
    })?;
    if let Some(value) = set.get_mut("attenuation") {
        *value = with_id(document, value)?;
    }
    if let Some(value) = set.get_mut("sound") {
        *value = match &*value {
            Value::Null => Value::Null,
            Value::String(name) => find_sound(document, name)?.into(),
            _ => return Err("The sound of a node should be a name or null.".into()),
        };
    }
    let usual = CueNode::new(0, kind.clone(), [0.0; 2]);
    let own = shown(kind);
    let mut names: Vec<_> = own
        .as_object()
        .into_iter()
        .flat_map(|own| own.keys())
        .collect();
    names.retain(|name| *name != "kind");
    let mut names: Vec<_> = names.into_iter().map(String::as_str).collect();
    names.extend(["id", "at", "inputs", "by", "label"]);
    if name == "parameter" {
        names.push("limits");
    }
    with(&usual, set, &names).map_err(|error| format!("A node of the kind {name}: {error}"))
}

fn change_cue(editor: &mut Editor, change: CueChange) -> Result<(), String> {
    let has_places = change.nodes.iter().all(|node| node.contains_key("at"));
    let nodes = change.nodes.into_iter();
    let nodes = nodes.map(|node| read_node(&editor.document, node));
    let mut cue = Cue {
        nodes: nodes.collect::<Result<_, _>>()?,
    };
    cue.check()?;
    if !has_places {
        arrange(&mut cue);
    }
    let id = find_or_make(editor, &change.name, SoundAct::NewCue(Vec::new()))?;
    let mut new = (**editor.document.sound(id).ok_or("It is gone.")?).clone();
    if !new.is_cue() {
        return Err(format!("This is a {}, not a Sound Cue.", new.kind()));
    }
    (new.name, new.cue) = (change.name, Some(cue));
    editor.sound_act_quietly(SoundAct::Change(new.into()))?;
    Ok(())
}

/// The sound with this name, or a new one.
pub fn find_or_make(editor: &mut Editor, name: &str, act: SoundAct) -> Result<u32, String> {
    match find_sound(&editor.document, name) {
        Ok(id) => Ok(id),
        Err(_) => Ok(editor.sound_act_quietly(act)?.ok_or("It is gone.")?),
    }
}

/// The nodes of a cue, with the names of what they use.
fn shown_cue(document: &Document, cue: &Cue) -> Value {
    let nodes = cue.nodes.iter().map(|node| {
        let mut value = shown(node);
        match node.kind {
            CueKind::Sound { sound } => {
                let sound = sound.and_then(|id| document.sound(id));
                value["sound"] = sound.map(|sound| sound.name.clone()).into();
            }
            CueKind::Attenuation { attenuation } => {
                let known = attenuation.and_then(|id| document.attenuation(id));
                value["attenuation"] = known.map(|known| known.name.clone()).into();
            }
            _ => {}
        }
        value
    });
    nodes.collect()
}

fn change_object(editor: &mut Editor, change: ObjectChange) -> Result<(), String> {
    let place = find(editor, &change.object)?;
    let Some(mut set) = change.set else {
        editor.sound_act_quietly(SoundAct::Remove(vec![place]))?;
        return Ok(());
    };
    let known = editor.document.objects[place].sound.clone();
    let sound = match set.remove("sound") {
        Some(Value::String(name)) => Some(find_sound(&editor.document, &name)?),
        None => known.and_then(|known| known.sound),
        Some(_) => return Err("The sound should be the name of one.".into()),
    };
    if sound.is_none() {
        return Err(format!("{} needs a sound to play.", change.object));
    }
    editor.sound_act_quietly(SoundAct::Give(vec![place], sound))?;
    let mut own = editor.document.objects[place]
        .sound
        .clone()
        .unwrap_or_default();
    match set.remove("attenuation") {
        None => {}
        Some(Value::Object(settings)) => {
            let shared = own.shared.and_then(|id| editor.document.attenuation(id));
            let from = shared.map_or(&own.attenuation, |shared| &shared.settings);
            own.attenuation = with_settings(from, settings)?;
            own.shared = None;
        }
        Some(name) => {
            own.shared = serde_json::from_value(with_id(&editor.document, &name)?)
                .map_err(|error| error.to_string())?
        }
    }
    if let Some(value) = set.get_mut("group") {
        *value = with_group(&editor.document, value)?;
    }
    let names = ["group", "volume", "pitch", "starts", "everywhere", "around"];
    let own: ObjectSound = with(&own, set, &names)?;
    is_within("volume", own.volume, VOLUME)?;
    is_within("pitch", own.pitch, PITCH)?;
    own.check()
        .map_err(|error| format!("{} {error}.", change.object))?;
    editor.document.objects[place].sound = Some(own);
    Ok(())
}

fn change_all(editor: &mut Editor, given: ChangeSounds) -> Result<(), String> {
    for new in given.import {
        let path = match new.file.is_absolute() {
            true => new.file,
            false => folder(editor)?.join(new.file),
        };
        let made = editor.sound_act_quietly(SoundAct::ImportFile(path, Vec::new()))?;
        let id = made.ok_or("It is gone.")?;
        let mut sound = (**editor.document.sound(id).ok_or("It is gone.")?).clone();
        if let Some(name) = new.name {
            sound.name = name;
            editor.sound_act_quietly(SoundAct::Change(sound.into()))?;
        }
    }
    for mut change in given.attenuations {
        let id = match find_attenuation(&editor.document, &change.name) {
            Ok(id) => id,
            Err(_) => {
                let made = editor.sound_act_quietly(SoundAct::NewAttenuation(Vec::new()))?;
                let name = change.set.entry("name");
                name.or_insert(change.name.clone().into());
                made.ok_or("It is gone.")?
            }
        };
        let known = editor.document.attenuation(id).ok_or("It is gone.")?;
        let mut new: AttenuationAsset = (**known).clone();
        new.name = new_name(&mut change.set)?.unwrap_or(new.name);
        new.settings = with_settings(&new.settings, change.set)?;
        editor.sound_act_quietly(SoundAct::ChangeAttenuation(new.into()))?;
    }
    for change in given.cues {
        let name = change.name.clone();
        change_cue(editor, change).map_err(|error| format!("{name}: {error}"))?;
    }
    for change in given.synths {
        let name = change.name.clone();
        change_synth(editor, change).map_err(|error| format!("{name}: {error}"))?;
    }
    for change in given.music {
        let name = change.name.clone();
        change_music(editor, change).map_err(|error| format!("{name}: {error}"))?;
    }
    for mut change in given.sounds {
        let id = find_sound(&editor.document, &change.name)?;
        let known: SoundAsset = (**editor.document.sound(id).ok_or("It is gone.")?).clone();
        let name = new_name(&mut change.set)?;
        if let Some(value) = change.set.get_mut("attenuation") {
            *value = with_id(&editor.document, value)?;
        }
        if let Some(value) = change.set.get_mut("group") {
            *value = with_group(&editor.document, value)?;
        }
        let names = [
            "group",
            "priority",
            "volume",
            "pitch",
            "repeats",
            "streams",
            "plays_in_pause",
            "attenuation",
        ];
        let names = match known.has_file() {
            true => &names[..],
            // The rest is in its nodes, or in its sections.
            false => &["group", "priority", "plays_in_pause", "attenuation"][..],
        };
        let mut new = with(&known, change.set, names)?;
        is_within("volume", new.volume, VOLUME)?;
        is_within("pitch", new.pitch, PITCH)?;
        is_within("priority", new.priority, PRIORITY)?;
        new.name = name.unwrap_or(new.name);
        editor.sound_act_quietly(SoundAct::Change(new.into()))?;
    }
    for change in given.objects {
        let name = change.object.clone();
        change_object(editor, change).map_err(|error| format!("{name}: {error}"))?;
    }
    for name in given.delete {
        let act = match sound_asset(&editor.document, &name) {
            Some(Asset::Sound(id)) => SoundAct::Delete(id),
            Some(Asset::Attenuation(id)) => SoundAct::DeleteAttenuation(id),
            _ => return Err(format!("There is no sound or attenuation called {name:?}.")),
        };
        editor.sound_act_quietly(act)?;
    }
    Ok(())
}

pub fn change_sounds(editor: &mut Editor, given: ChangeSounds) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let before: Vec<u32> = editor
        .document
        .sounds
        .iter()
        .map(|sound| sound.id)
        .collect();
    all_or_nothing(editor, |editor| change_all(editor, given))?;
    let sounds = editor.document.sounds.iter();
    let new = sounds.filter(|sound| !before.contains(&sound.id));
    let added: Vec<_> = new.map(|sound| sound.name.clone()).collect();
    editor.materials.check(&editor.document);
    let mut answer = shown_sounds(&editor.document);
    answer["added"] = added.into();
    Ok(Outcome::Done("Changed sounds".into(), answer))
}

/// The sounds and attenuations in the assets, for get_scene.
pub fn shown_sounds(document: &Document) -> Value {
    let name = |id: Option<u32>| {
        let known = id.and_then(|id| document.attenuation(id));
        known.map(|known| known.name.clone())
    };
    let sounds = document.sounds.iter().map(|sound| {
        let mut value = shown(&**sound);
        value["attenuation"] = name(sound.attenuation).into();
        value["group"] = group_name(document, sound.group).into();
        if let Some(value) = value.as_object_mut() {
            value.remove("id");
            value.remove("folder");
        }
        if let Some(music) = &sound.music {
            value["music"] = shown_music(document, music);
        }
        match &sound.cue {
            Some(cue) if cue.is_synth() => {
                value["synth"] = shown_synth(document, cue);
                value.as_object_mut().map(|value| value.remove("cue"));
            }
            Some(cue) => value["cue"] = shown_cue(document, cue),
            None => {}
        }
        if !sound.has_file() {
            for name in ["volume", "pitch", "repeats", "streams"] {
                value.as_object_mut().map(|value| value.remove(name));
            }
        }
        value["played_by"] = document.players(sound.id).count().into();
        value
    });
    let attenuations = document.attenuations.iter().map(|known| {
        let mut value = shown(&known.settings);
        value["name"] = known.name.clone().into();
        value
    });
    json!({
        "sounds": sounds.collect::<Vec<_>>(),
        "attenuations": attenuations.collect::<Vec<_>>(),
    })
}

/// What an object plays, for get_objects.
pub fn shown_object_sound(document: &Document, object: &Object) -> Option<Value> {
    let own = object.sound.as_ref()?;
    let mut value = shown(own);
    let sound = own.sound.and_then(|id| document.sound(id));
    if own.group.is_some() {
        value["group"] = group_name(document, own.group).into();
    }
    value["sound"] = sound.map(|sound| sound.name.clone()).into();
    if let Some(shared) = own.shared.and_then(|id| document.attenuation(id)) {
        value["attenuation"] = shared.name.clone().into();
    }
    value.as_object_mut()?.remove("shared");
    Some(value)
}

/// The sounds that scripts started, for try_game. Each with how often, and when first.
pub fn shown_orders(document: &Document, orders: &[(f32, Order)]) -> Value {
    let mut all: Vec<(String, f32, usize)> = Vec::new();
    // Which sound has which number.
    let mut playing: HashMap<u32, u32> = HashMap::new();
    let sound_of = |playing: &HashMap<u32, u32>, number: u32| {
        let object = document.objects.get(number.wrapping_sub(OWN) as usize);
        let own = object.and_then(|object| object.sound.as_ref()?.sound);
        playing.get(&number).copied().or(own).unwrap_or(0)
    };
    let name = |sound: u32| document.sound(sound).map_or("", |sound| &sound.name);
    for (time, order) in orders {
        let text = match *order {
            Order::Play(number, sound, at) => {
                playing.insert(number, sound);
                let sound = name(sound);
                match at {
                    At::Everywhere => sound.to_string(),
                    At::Place(_) => format!("{sound} in a place"),
                    At::Object(index) => {
                        let object = document.objects.get(index);
                        format!("{sound} at {}", object.map_or("", |object| &object.name))
                    }
                }
            }
            Order::Start(script) => {
                let object = document.objects.get(script.wrapping_sub(OWN) as usize);
                format!("the sound of {}", object.map_or("", |object| &object.name))
            }
            Order::Group(id, ..) => {
                let name = group_name(document, Some(id));
                format!("the volume of the group {name}")
            }
            Order::Hit(number, hit) => {
                let sound = sound_of(&playing, number);
                let Some(hit) = hit_name(document, sound, hit) else {
                    continue;
                };
                format!("{hit} of {}", name(sound))
            }
            Order::Set(number, parameter, cues::Value::Word(section))
                if parameter == word(SECTION) =>
            {
                let sound = sound_of(&playing, number);
                let Some(section) = section_name(document, sound, section) else {
                    continue;
                };
                format!("the section {section} of {}", name(sound))
            }
            _ => continue,
        };
        match all.iter_mut().find(|(known, ..)| *known == text) {
            Some((.., count)) => *count += 1,
            None => all.push((text, *time, 1)),
        }
    }
    let all = all.into_iter().take(200).map(
        |(text, time, count)| json!({ "sound": text, "first_at": shown(&time), "times": count }),
    );
    all.collect()
}

/// Reads the echo of a volume: one of the places that the editor has, or its numbers.
pub fn read_echo(known: Option<Echo>, value: Value) -> Result<Option<Echo>, String> {
    let echo = match value {
        Value::Null => None,
        Value::String(name) => {
            let place = Echo::PLACES.iter().find(|(known, _)| *known == name);
            let names = Echo::PLACES.map(|(name, _)| name).join(", ");
            let (_, echo) = place.ok_or_else(|| format!("The echo is one of {names}."))?;
            Some(*echo)
        }
        Value::Object(set) => {
            let names = ["amount", "size", "softness"];
            Some(with(&known.unwrap_or_default(), set, &names)?)
        }
        _ => return Err("The echo should be a name, an object or null.".into()),
    };
    Ok(echo)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        speakers::tests::write_tone,
        tools::tests::{call, editor},
    };

    #[test]
    fn sounds_are_imported_given_and_described() {
        let file = write_tone("tool.wav", 0.1);
        let mut editor = editor();
        let all = json!({
            "import": [{ "file": file, "name": "Hum" }],
            "attenuations": [{ "name": "Close", "set": { "falloff": 4, "curve": "natural" } }],
            "sounds": [{ "name": "Hum", "set": { "repeats": true, "attenuation": "Close" } }],
            "objects": [{ "object": "Cube", "set": { "sound": "Hum", "volume": 0.5 } }],
        });
        let answer = call(&mut editor, "change_sounds", all).unwrap();
        assert_eq!(answer["added"], json!(["Hum"]));
        assert_eq!(answer["sounds"][0]["attenuation"], "Close");
        let object = json!({ "objects": ["Cube"] });
        let shown = call(&mut editor, "get_objects", object.clone()).unwrap();
        // It starts with what the sound has.
        assert_eq!(shown[0]["sound"]["attenuation"], "Close");
        assert_eq!(shown[0]["sound"]["volume"], 0.5);
        // Its own settings start with the shared ones.
        let own = json!({ "objects": [
            { "object": "Cube", "set": { "attenuation": { "walls": 0 } } },
        ]});
        call(&mut editor, "change_sounds", own).unwrap();
        let shown = call(&mut editor, "get_objects", object).unwrap();
        assert_eq!(shown[0]["sound"]["attenuation"]["falloff"], 4.0);
        assert_eq!(shown[0]["sound"]["attenuation"]["walls"], 0.0);
        let scene = call(&mut editor, "get_scene", json!({})).unwrap();
        assert_eq!(scene["sounds"][0]["played_by"], 1);

        // Nothing changes if one thing is wrong.
        let before = editor.document.clone();
        for wrong in [
            json!({ "sounds": [{ "name": "Hum", "set": { "volume": 9 } }] }),
            json!({ "sounds": [{ "name": "Hum", "set": { "loud": true } }] }),
            json!({ "objects": [{ "object": "Floor", "set": { "volume": 1 } }] }),
            json!({ "attenuations": [
                { "name": "New", "set": {} },
                { "name": "Close", "set": { "falloff": -1 } },
            ]}),
            json!({ "delete": ["Hum"] }),
        ] {
            assert!(call(&mut editor, "change_sounds", wrong.clone()).is_err());
            assert!(editor.document == before, "{wrong}");
        }
        let gone = json!({
            "objects": [{ "object": "Cube", "set": null }],
            "delete": ["Hum", "Close"],
        });
        call(&mut editor, "change_sounds", gone).unwrap();
        assert!(editor.document.sounds.is_empty() && editor.document.attenuations.is_empty());
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn cues_are_made_changed_and_described() {
        let file = write_tone("cue_tool.wav", 0.1);
        let mut editor = editor();
        let cue = |nodes: Value| json!({ "cues": [{ "name": "Steps", "nodes": nodes }] });
        let mut all = cue(json!([
            { "id": 1, "kind": "output", "inputs": [{ "from": 2, "value": 1 }] },
            { "id": 2, "kind": "switch", "by": 3, "inputs": [
                { "from": 4, "value": 1 }, { "from": 5, "value": 1 },
            ]},
            { "id": 3, "kind": "parameter", "name": "Ground", "choices": ["Stone", "Grass"] },
            { "id": 4, "kind": "sound", "sound": "Stone" },
            { "id": 5, "kind": "vary", "pitch": 0.2, "inputs": [{ "from": 4, "value": 1 }] },
        ]));
        all["import"] = json!([{ "file": file, "name": "Stone" }]);
        let answer = call(&mut editor, "change_sounds", all.clone()).unwrap();
        assert_eq!(answer["added"], json!(["Stone", "Steps"]));
        let shown = &answer["sounds"][1];
        assert_eq!(shown["name"], "Steps");
        assert_eq!(shown["cue"][3]["sound"], "Stone");
        // They are in order, from the left to the right.
        let at = |place: usize| shown["cue"][place]["at"][0].as_f64().unwrap();
        assert!(at(3) < at(4) && at(4) < at(1) && at(1) < at(0));
        // What is shown can be given back.
        let again = cue(shown["cue"].clone());
        let before = editor.document.clone();
        call(&mut editor, "change_sounds", again).unwrap();
        assert!(editor.document == before);
        let output = json!({ "id": 1, "kind": "output" });
        for wrong in [
            cue(json!([])),
            cue(json!([output, { "id": 2, "kind": "bang" }])),
            cue(json!([output, { "id": 2, "kind": "delay", "loud": 1 }])),
            cue(json!([output, { "id": 2, "kind": "sound", "sound": "Steps" }])),
            cue(json!([output, { "id": 2, "kind": "sound", "sound": "Wood" }])),
            json!({ "cues": [{ "name": "Stone", "nodes": [output] }] }),
            json!({ "sounds": [{ "name": "Steps", "set": { "volume": 0.5 } }] }),
            json!({ "delete": ["Stone"] }),
        ] {
            assert!(
                call(&mut editor, "change_sounds", wrong.clone()).is_err(),
                "{wrong}"
            );
            assert!(editor.document == before, "{wrong}");
        }
        let gone = json!({ "delete": ["Steps", "Stone"] });
        call(&mut editor, "change_sounds", gone).unwrap();
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn sounds_play_at_keys_and_around_the_camera() {
        let file = write_tone("moment_tool.wav", 0.1);
        let mut editor = editor();
        let around = json!({ "wait": [1, 4], "distance": [3, 9], "above": 2 });
        let birds = json!({
            "import": [{ "file": file, "name": "Bird" }],
            "objects": [{ "object": "Cube", "set": {
                "sound": "Bird", "around": around, "attenuation": { "doppler": 1 },
            }}],
        });
        call(&mut editor, "change_sounds", birds).unwrap();
        let get = json!({ "objects": ["Cube"] });
        let cube = call(&mut editor, "get_objects", get.clone()).unwrap();
        assert_eq!(cube[0]["sound"]["around"]["wait"], json!([1.0, 4.0]));
        assert_eq!(cube[0]["sound"]["attenuation"]["doppler"], 1.0);
        let key = |value: Value, volume: Value| {
            json!({ "name": "Opens", "keys": [{
                "object": "Cube", "property": "sound", "time": 0.5, "value": value, "volume": volume,
            }]})
        };
        call(&mut editor, "add_clip", key(json!("Bird"), json!(0.5))).unwrap();
        let cube = call(&mut editor, "get_objects", get).unwrap();
        let keys = cube[0].to_string();
        assert!(
            keys.contains(r#""value":"Bird""#) && keys.contains(r#""volume":0.5"#),
            "{keys}"
        );
        let before = editor.document.clone();
        for wrong in [
            key(json!("Cat"), json!(1)),
            key(json!(3), json!(1)),
            key(json!("Bird"), json!(9)),
        ] {
            assert!(
                call(&mut editor, "add_clip", wrong.clone()).is_err(),
                "{wrong}"
            );
        }
        let far = json!({ "wait": [1, 4], "distance": [3, -9] });
        let far = json!({ "objects": [{ "object": "Cube", "set": { "around": far } }] });
        assert!(call(&mut editor, "change_sounds", far).is_err());
        assert!(editor.document == before);
        // The key still needs it.
        let gone = json!({ "objects": [{ "object": "Cube", "set": null }], "delete": ["Bird"] });
        assert!(call(&mut editor, "change_sounds", gone).is_err());
        let keys = json!({ "clip": "Opens", "keys": [{ "object": "Cube", "property": "sound" }] });
        call(&mut editor, "delete_keys", keys).unwrap();
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_volume_has_an_echo() {
        let mut editor = editor();
        let add = json!({ "objects": [{ "shape": "volume", "name": "Cave" }] });
        call(&mut editor, "add_objects", add).unwrap();
        let change = |changes: Value| json!({ "object": "Cave", "changes": changes });
        let echo = change(json!({ "echo": "Cave", "outside": 0.8 }));
        let answer = call(&mut editor, "change_volume", echo).unwrap();
        assert!(answer["changes"]["echo"]["size"].as_f64().unwrap() > 0.0);
        assert_eq!(answer["changes"]["outside"], 0.8);
        let echo = change(json!({ "echo": { "amount": 0.1 } }));
        let answer = call(&mut editor, "change_volume", echo).unwrap();
        assert_eq!(answer["changes"]["echo"]["amount"], 0.1);
        for wrong in [
            json!({ "echo": "Moon" }),
            json!({ "echo": { "amount": 3 } }),
        ] {
            assert!(call(&mut editor, "change_volume", change(wrong)).is_err());
        }
    }
}
