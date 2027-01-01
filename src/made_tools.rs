//! What AI tools can do with synths and music. sound_tools.rs has the rest of the sounds.

use std::collections::BTreeMap;

use rmcp::model::JsonObject;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    cue_graph::arrange,
    cues::{Cue, CueInput, CueKind, CueNode, OUTPUT, word},
    document::Document,
    editor::Editor,
    music::{Cell, Hit, Layer, Music, Parameter, Section, Starts, Then},
    sound_editor::SoundAct,
    sound_tools::{find_sound, read_node, with},
    synth::{Line, SynthKind, Takes, hit_word},
    tools::shown,
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SynthChange {
    /// Which one. A synth that isn't there is made.
    pub name: String,
    /// All nodes of its graph, in the place of those it had. Each is an object with id (a number of its own; 1
    /// is for the output), kind, inputs (an object with a number for each, or {"from": the id of a node};
    /// those that aren't there are as usual), and if you like label and at (two numbers, its place; without
    /// it for any node, all are put in order). Kinds, with their inputs: output (sound, volume); wave (shape:
    /// sine, triangle, saw or square; pitch in hertz, volume); noise (volume); sound (sound: the name of one
    /// with a file, repeats; start, volume, pitch); envelope (sound, start, and rise, hold and fall in seconds.
    /// Without a sound it gives a number from 0 to 1); slow_wave (per_second, low, high); trigger (name; every,
    /// in seconds, where 0 waits for a script that calls hit with the name); random (start, low, high: another
    /// number each time it starts); filter (keeps: low, high or band; sound, cutoff in hertz, peak); delay (sound,
    /// time, echo); distort (sound, amount); mix (inputs is a list of ids); multiply (a, b: a number as b makes
    /// the sound a louder and softer); add (a, b: numbers); map_range (in, from, from_high, to, to_high);
    /// parameter (name, value, limits: two numbers or null, what scripts change with set; no inputs);
    /// comment (size: two numbers). sound and mix take a sound, start takes a trigger or another
    /// number, and the others take a number, or a sound that moves them as fast as it swings. hold, rise, fall,
    /// low, high and the four of map_range take no wire. start without a wire starts once.
    nodes: Vec<JsonObject>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MusicChange {
    /// Which one. Music that isn't there is made.
    pub name: String,
    /// Beats in a minute, from 20 to 400. All loops should have this tempo.
    #[serde(default = "tempo")]
    tempo: f32,
    /// Beats in a bar, from 1 to 16.
    #[serde(default = "beats")]
    beats: u32,
    /// All of them, in the place of those it had. It starts with the first. A script goes to another with
    /// set("Section", name).
    sections: Vec<GivenSection>,
    /// All of them, such as drums and bass, which play at the same time.
    layers: Vec<GivenLayer>,
    /// Short sounds that play once on the beat, when a script calls hit with the name.
    #[serde(default)]
    hits: Vec<GivenHit>,
    /// What the parameters of the layers are until a script says something else, from 0 to 1.
    #[serde(default)]
    parameters: BTreeMap<String, f32>,
}

fn tempo() -> f32 {
    120.0
}

fn beats() -> u32 {
    4
}

fn one() -> f32 {
    1.0
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GivenSection {
    name: String,
    /// How long it is, from 1 to 64.
    bars: u32,
    /// What comes after it: "repeats", "ends", or {"goes": the name of a section}.
    #[serde(default = "repeats")]
    then: Value,
    /// How long the music waits before it goes here: now, half_beat, beat, bar, two_bars, four_bars or end
    /// (of the section that plays).
    #[serde(default = "bar")]
    starts: String,
    /// How many beats it takes to get loud, while the one before gets silent. After the end of a section, the
    /// next one is loud at once.
    #[serde(default = "one")]
    fade: f32,
    #[serde(default = "one")]
    volume: f32,
    /// What plays in it, by the name of the layer: the name of a sound, or an object with sound and volume.
    /// A shorter one repeats, and one that is longer than the section is cut at its end.
    #[serde(default)]
    loops: BTreeMap<String, Value>,
}

fn repeats() -> Value {
    "repeats".into()
}

fn bar() -> String {
    "bar".into()
}

fn beat() -> String {
    "beat".into()
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GivenLayer {
    name: String,
    /// The parameter that makes it louder, such as Danger. Without one it is always heard.
    #[serde(default)]
    by: Option<String>,
    /// Where the parameter makes it silent, from 0 to 1.
    #[serde(default = "silent_at")]
    silent_at: f32,
    /// Where it is as loud as it gets. Below silent_at, it gets quieter with the parameter.
    #[serde(default = "full_at")]
    full_at: f32,
}

fn silent_at() -> f32 {
    0.3
}

fn full_at() -> f32 {
    0.7
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GivenHit {
    name: String,
    /// The name of a sound.
    sound: String,
    /// As for a section.
    #[serde(default = "beat")]
    starts: String,
    #[serde(default = "one")]
    volume: f32,
}

/// What tools call a line of a node.
fn key(line: &Line) -> String {
    line.name
        .to_lowercase()
        .replace(", ", "_")
        .replace(' ', "_")
}

/// The name that files have for a kind, and what else it has there.
fn own(kind: &SynthKind) -> (String, JsonObject) {
    let mut own = shown(kind).as_object().cloned().unwrap_or_default();
    let name = own.remove("make");
    let name = name.as_ref().and_then(Value::as_str).unwrap_or("");
    (name.to_string(), own)
}

fn read_input(name: &str, usual: f32, value: Value) -> Result<CueInput, String> {
    let wrong = || format!("{name} should be a number or {{\"from\": the id of a node}}");
    match value {
        Value::Number(number) => Ok(CueInput {
            from: None,
            value: number.as_f64().ok_or_else(wrong)? as f32,
        }),
        Value::Object(given) => {
            let from = given.get("from").and_then(Value::as_u64);
            let from = from.and_then(|from| u32::try_from(from).ok());
            if from.is_none() || given.len() > 1 {
                return Err(wrong());
            }
            Ok(CueInput { from, value: usual })
        }
        _ => Err(wrong()),
    }
}

fn read_inputs(kind: &SynthKind, given: Value) -> Result<Vec<CueInput>, String> {
    if *kind == SynthKind::Mix {
        let Value::Array(all) = given else {
            return Err("the inputs should be a list of ids".into());
        };
        let all = all.into_iter().map(|id| match id {
            Value::Object(_) => read_input("an input", 1.0, id),
            id => read_input("an input", 1.0, json!({ "from": id })),
        });
        return all.collect();
    }
    let Value::Object(mut given) = given else {
        return Err("the inputs should be an object".into());
    };
    let lines = kind.lines();
    let inputs = lines.iter().map(|line| {
        let name = key(line);
        let input = match given.remove(&name) {
            Some(value) => read_input(&name, line.usual, value)?,
            None => CueInput {
                from: None,
                value: line.usual,
            },
        };
        let needs_wire = matches!(line.takes, Takes::Sound | Takes::Start);
        // A number there would do nothing.
        match needs_wire && input.from.is_none() && input.value != line.usual {
            true => Err(format!("{name} takes only the output of another node")),
            false => Ok(input),
        }
    });
    let inputs = inputs.collect::<Result<_, String>>()?;
    match given.keys().next() {
        None => Ok(inputs),
        Some(name) => {
            let known: Vec<_> = lines.iter().map(key).collect();
            Err(format!(
                "there is no input {name}, only {}",
                known.join(", ")
            ))
        }
    }
}

fn read_synth_node(document: &Document, mut set: JsonObject) -> Result<CueNode, String> {
    let name = match set.remove("kind") {
        Some(Value::String(name)) => name,
        _ => return Err("A node needs a kind.".into()),
    };
    if name == "parameter" || name == "comment" {
        set.insert("kind".into(), name.into());
        return read_node(document, set);
    }
    let mut all = vec![SynthKind::Output];
    all.extend(SynthKind::all());
    let Some(kind) = all.iter().find(|kind| own(kind).0 == name) else {
        let mut names: Vec<_> = all.iter().map(|kind| own(kind).0).collect();
        names.extend(["parameter".into(), "comment".into()]);
        let names = names.join(", ");
        return Err(format!("The kind of a node is one of {names}, not {name}."));
    };
    let wrong = |error: String| format!("A node of the kind {name}: {error}");
    let inputs = set.remove("inputs");
    if let (SynthKind::Sound { .. }, Some(sound)) = (kind, set.get_mut("sound")) {
        *sound = match &*sound {
            Value::Null => Value::Null,
            Value::String(name) => find_sound(document, name)?.into(),
            _ => return Err(wrong("the sound should be a name or null".into())),
        };
    }
    let (_, fields) = own(kind);
    let mut names = Map::new();
    for name in ["id", "at", "label"] {
        if let Some(value) = set.remove(name) {
            names.insert(name.into(), value);
        }
    }
    let fields: Vec<_> = fields.keys().map(String::as_str).collect();
    let kind: SynthKind = with(kind, set, &fields).map_err(wrong)?;
    let usual = CueNode::new(0, CueKind::Synth(kind.clone()), [0.0; 2]);
    let mut node: CueNode = with(&usual, names, &["id", "at", "label"]).map_err(wrong)?;
    if let Some(inputs) = inputs {
        node.inputs = read_inputs(&kind, inputs).map_err(wrong)?;
    }
    Ok(node)
}

/// The sound with this name, or a new one.
fn find_or_make(editor: &mut Editor, name: &str, act: SoundAct) -> Result<u32, String> {
    match find_sound(&editor.document, name) {
        Ok(id) => Ok(id),
        Err(_) => Ok(editor.sound_act_quietly(act)?.ok_or("It is gone.")?),
    }
}

pub fn change_synth(editor: &mut Editor, change: SynthChange) -> Result<(), String> {
    let has_places = change.nodes.iter().all(|node| node.contains_key("at"));
    let nodes = change.nodes.into_iter();
    let nodes = nodes.map(|node| read_synth_node(&editor.document, node));
    let mut cue = Cue {
        nodes: nodes.collect::<Result<_, _>>()?,
    };
    if !cue.is_synth() {
        return Err(format!(
            "A node of the kind output should have the id {OUTPUT}."
        ));
    }
    cue.check()?;
    if !has_places {
        arrange(&mut cue);
    }
    let id = find_or_make(editor, &change.name, SoundAct::NewSynth)?;
    let mut new = (**editor.document.sound(id).ok_or("It is gone.")?).clone();
    if !new.is_synth() {
        return Err(format!("This is a {}, not a synth.", new.kind()));
    }
    (new.name, new.cue) = (change.name, Some(cue));
    editor.sound_act_quietly(SoundAct::Change(new.into()))?;
    Ok(())
}

/// The nodes of a synth, as they can be given back.
pub fn shown_synth(document: &Document, cue: &Cue) -> Value {
    let nodes = cue.nodes.iter().map(|node| {
        let Some((id, kind, inputs)) = node.made() else {
            return shown(node);
        };
        let (name, mut value) = own(kind);
        if let SynthKind::Sound { sound, .. } = kind {
            let sound = sound.and_then(|id| document.sound(id));
            value["sound"] = sound.map(|sound| sound.name.clone()).into();
        }
        value.insert("id".into(), id.into());
        value.insert("kind".into(), name.into());
        value.insert("at".into(), shown(&node.at));
        if !node.label.is_empty() {
            value.insert("label".into(), node.label.clone().into());
        }
        let inputs = match kind {
            SynthKind::Mix => inputs.iter().filter_map(|input| input.from).collect(),
            _ => {
                let all = kind.lines().iter().zip(inputs);
                let all = all.filter_map(|(line, input)| match (input.from, line.takes) {
                    (Some(from), _) => Some((key(line), json!({ "from": from }))),
                    (None, Takes::Sound | Takes::Start) => None,
                    (None, _) => Some((key(line), shown(&input.value))),
                });
                Value::Object(all.collect())
            }
        };
        value.insert("inputs".into(), inputs);
        Value::Object(value)
    });
    nodes.collect()
}

fn read_starts(name: &str) -> Result<Starts, String> {
    serde_json::from_value(name.into()).map_err(|_| {
        let names = Starts::ALL.map(|(starts, _)| shown(&starts));
        let names: Vec<_> = names.iter().filter_map(Value::as_str).collect();
        format!("starts is one of {}, not {name}", names.join(", "))
    })
}

fn read_loop(document: &Document, given: &Value) -> Result<(u32, f32), String> {
    let (name, volume) = match given {
        Value::String(name) => (Some(name.as_str()), Some(1.0)),
        Value::Object(given) if given.keys().all(|key| key == "sound" || key == "volume") => (
            given.get("sound").and_then(Value::as_str),
            given.get("volume").map_or(Some(1.0), Value::as_f64),
        ),
        _ => (None, None),
    };
    let (Some(name), Some(volume)) = (name, volume) else {
        return Err("a loop is the name of a sound, or an object with sound and volume".into());
    };
    Ok((find_sound(document, name)?, volume as f32))
}

/// Gives every part an id. Those with a name that was there keep theirs, so that what plays goes on.
struct Ids<'a> {
    known: &'a Music,
    next: u32,
}

impl Ids<'_> {
    fn of<T>(&mut self, all: &[T], part: impl Fn(&T) -> (u32, &str), name: &str) -> u32 {
        let known = all.iter().map(part);
        let mut known = known.filter(|(_, known)| word(known) == word(name));
        known.next().map_or_else(
            || {
                self.next += 1;
                self.next
            },
            |(id, _)| id,
        )
    }
}

fn read_music(document: &Document, given: MusicChange, known: &Music) -> Result<Music, String> {
    let parts = known.sections.iter().map(|part| part.id);
    let parts = parts.chain(known.layers.iter().map(|part| part.id));
    let parts = parts.chain(known.hits.iter().map(|part| part.id));
    let next = parts.max().unwrap_or(0);
    let mut ids = Ids { known, next };
    let known = ids.known;
    let layers = given.layers.into_iter().map(|layer| Layer {
        id: ids.of(&known.layers, |known| (known.id, &known.name), &layer.name),
        name: layer.name,
        by: layer.by,
        silent_at: layer.silent_at,
        full_at: layer.full_at,
    });
    let layers: Vec<_> = layers.collect();
    let sections: Vec<_> = (given.sections.iter())
        .map(|section| {
            let name = section.name.as_str();
            (
                name,
                ids.of(&known.sections, |known| (known.id, &known.name), name),
            )
        })
        .collect();
    let mut new = Music {
        tempo: given.tempo,
        beats: given.beats,
        sections: Vec::new(),
        layers,
        cells: Vec::new(),
        hits: Vec::new(),
        parameters: Vec::new(),
    };
    for (section, (name, id)) in given.sections.iter().zip(&sections) {
        let wrong = |error: String| format!("the section {name}: {error}");
        let then = match &section.then {
            Value::String(then) if then == "repeats" => Then::Repeats,
            Value::String(then) if then == "ends" => Then::Ends,
            then => {
                let to = then.get("goes").and_then(Value::as_str);
                let to = to.and_then(|to| {
                    let mut all = sections.iter();
                    all.find(|(known, _)| word(known) == word(to))
                });
                let (_, id) = to.ok_or_else(|| {
                    wrong(
                        "then is \"repeats\", \"ends\" or {\"goes\": the name of a section}".into(),
                    )
                })?;
                Then::Goes(*id)
            }
        };
        new.sections.push(Section {
            id: *id,
            name: section.name.clone(),
            bars: section.bars,
            then,
            starts: read_starts(&section.starts).map_err(wrong)?,
            fade: section.fade,
            volume: section.volume,
        });
        for (layer, given) in &section.loops {
            let known = new.layers.iter();
            let mut known = known.filter(|known| word(&known.name) == word(layer));
            let layer = known
                .next()
                .ok_or_else(|| wrong(format!("there is no layer called {layer}")))?;
            let (sound, volume) = read_loop(document, given).map_err(wrong)?;
            new.cells.push(Cell {
                section: *id,
                layer: layer.id,
                sound,
                volume,
            });
        }
    }
    for hit in given.hits {
        new.hits.push(Hit {
            id: ids.of(&known.hits, |known| (known.id, &known.name), &hit.name),
            sound: find_sound(document, &hit.sound)?,
            starts: read_starts(&hit.starts).map_err(|error| format!("{}: {error}", hit.name))?,
            volume: hit.volume,
            name: hit.name,
        });
    }
    let layers: Vec<_> = new.layers.iter().map(|layer| layer.id).collect();
    for id in layers {
        let layer = new.layers.iter().find(|layer| layer.id == id);
        if let Some(by) = layer.and_then(|layer| layer.by.clone()) {
            new.louden(id, Some(&by));
        }
    }
    for (name, value) in given.parameters {
        let mut all = new.parameters.iter_mut();
        let known: &mut Parameter = all
            .find(|known| word(&known.name) == word(&name))
            .ok_or_else(|| format!("no layer gets louder with {name}"))?;
        known.value = value;
    }
    new.check()?;
    Ok(new)
}

pub fn change_music(editor: &mut Editor, change: MusicChange) -> Result<(), String> {
    let name = change.name.clone();
    let id = find_or_make(editor, &name, SoundAct::NewMusic)?;
    let mut new = (**editor.document.sound(id).ok_or("It is gone.")?).clone();
    let Some(known) = &new.music else {
        return Err(format!("This is a {}, not music.", new.kind()));
    };
    let music = read_music(&editor.document, change, known)?;
    (new.name, new.music) = (name, Some(music));
    editor.sound_act_quietly(SoundAct::Change(new.into()))?;
    Ok(())
}

/// What music is made of, as it can be given back.
pub fn shown_music(document: &Document, music: &Music) -> Value {
    let sound = |id: u32| document.sound(id).map_or("", |sound| &sound.name);
    let starts = |starts: Starts| shown(&starts).as_str().unwrap_or("").to_string();
    let sections = music.sections.iter().map(|section| {
        let loops = music.layers.iter().filter_map(|layer| {
            let cell = music.cell(section.id, layer.id)?;
            let given = match cell.volume == 1.0 {
                true => sound(cell.sound).into(),
                false => json!({ "sound": sound(cell.sound), "volume": shown(&cell.volume) }),
            };
            Some((layer.name.clone(), given))
        });
        let then = match section.then {
            Then::Repeats => repeats(),
            Then::Ends => "ends".into(),
            Then::Goes(id) => {
                json!({ "goes": music.section(id).map_or("", |section| &section.name) })
            }
        };
        shown(&GivenSection {
            name: section.name.clone(),
            bars: section.bars,
            then,
            starts: starts(section.starts),
            fade: section.fade,
            volume: section.volume,
            loops: loops.collect(),
        })
    });
    let layers = music.layers.iter().map(|layer| {
        shown(&GivenLayer {
            name: layer.name.clone(),
            by: layer.by.clone(),
            silent_at: layer.silent_at,
            full_at: layer.full_at,
        })
    });
    let hits = music.hits.iter().map(|hit| {
        shown(&GivenHit {
            name: hit.name.clone(),
            sound: sound(hit.sound).into(),
            starts: starts(hit.starts),
            volume: hit.volume,
        })
    });
    let parameters = music.parameters.iter();
    let parameters = parameters.map(|known| (known.name.clone(), shown(&known.value)));
    json!({
        "tempo": shown(&music.tempo),
        "beats": music.beats,
        "sections": sections.collect::<Vec<_>>(),
        "layers": layers.collect::<Vec<_>>(),
        "hits": hits.collect::<Vec<_>>(),
        "parameters": Value::Object(parameters.collect()),
    })
}

/// What a script hit in a sound, by its name.
pub fn hit_name(document: &Document, sound: u32, hit: u64) -> Option<String> {
    let mut all = document.hits_of(sound).into_iter();
    all.find(|name| hit_word(name) == hit)
}

/// The section of music that a script went to.
pub fn section_name(document: &Document, sound: u32, section: u64) -> Option<String> {
    let mut all = document.sections_of(sound).into_iter();
    all.find(|name| word(name) == section)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cues,
        hearing::{At, Order},
        sound_tools::shown_orders,
        speakers::tests::write_tone,
        tools::tests::{call, editor},
    };

    #[test]
    fn synths_are_made_changed_and_described() {
        let mut editor = editor();
        let synth = |nodes: Value| json!({ "synths": [{ "name": "Engine", "nodes": nodes }] });
        let all = synth(json!([
            { "id": 1, "kind": "output", "inputs": { "sound": { "from": 2 }, "volume": 0.5 } },
            { "id": 2, "kind": "mix", "inputs": [3, 4] },
            { "id": 3, "kind": "wave", "shape": "saw", "inputs": { "pitch": { "from": 5 } } },
            { "id": 4, "kind": "envelope", "inputs": { "sound": { "from": 7 }, "start": { "from": 8 }, "fall": 1 } },
            { "id": 5, "kind": "map_range", "label": "Hertz", "inputs": { "in": { "from": 6 }, "to": 40, "to_high": 200 } },
            { "id": 6, "kind": "parameter", "name": "Speed", "value": 0.5, "choices": [], "limits": [0, 1] },
            { "id": 7, "kind": "noise" },
            { "id": 8, "kind": "trigger", "name": "Bang", "inputs": { "every": 0 } },
        ]));
        let answer = call(&mut editor, "change_sounds", all).unwrap();
        let shown = &answer["sounds"][0];
        assert!(shown.get("cue").is_none() && shown.get("volume").is_none());
        let nodes = &shown["synth"];
        assert_eq!(nodes[1]["inputs"], json!([3, 4]));
        assert_eq!(
            nodes[2]["inputs"],
            json!({ "pitch": { "from": 5 }, "volume": 0.5 })
        );
        assert_eq!(nodes[4]["inputs"]["from_high"], 1.0);
        let at = |place: usize| nodes[place]["at"][0].as_f64().unwrap();
        assert!(at(5) < at(4) && at(4) < at(2) && at(2) < at(1) && at(1) < at(0));
        // What is shown can be given back.
        let before = editor.document.clone();
        call(&mut editor, "change_sounds", synth(nodes.clone())).unwrap();
        assert!(editor.document == before);

        let output = json!({ "id": 1, "kind": "output" });
        for wrong in [
            synth(json!([])),
            synth(json!([{ "id": 1, "kind": "noise" }])),
            synth(json!([output, { "id": 2, "kind": "bang" }])),
            synth(json!([output, { "id": 2, "kind": "switch" }])),
            synth(json!([output, { "id": 2, "kind": "wave", "shape": "round" }])),
            synth(json!([output, { "id": 2, "kind": "wave", "inputs": { "loud": 1 } }])),
            synth(json!([output, { "id": 2, "kind": "wave", "inputs": { "volume": 9 } }])),
            synth(json!([output, { "id": 2, "kind": "filter", "inputs": { "sound": 1 } }])),
            synth(
                json!([output, { "id": 2, "kind": "slow_wave", "inputs": { "low": { "from": 3 } } }, { "id": 3, "kind": "random" }]),
            ),
            json!({ "cues": [{ "name": "Engine", "nodes": [{ "id": 1, "kind": "output" }] }] }),
            json!({ "music": [{ "name": "Engine", "sections": [{ "name": "A", "bars": 1 }], "layers": [{ "name": "B" }] }] }),
            json!({ "sounds": [{ "name": "Engine", "set": { "volume": 0.5 } }] }),
        ] {
            let answer = call(&mut editor, "change_sounds", wrong.clone());
            assert!(answer.is_err(), "{wrong}");
            assert!(editor.document == before, "{wrong}");
        }
        // For try_game.
        let id = editor.document.sounds[0].id;
        let orders = [
            (0.0, Order::Play(1, id, At::Everywhere)),
            (1.0, Order::Hit(1, hit_word("bang"))),
        ];
        let shown = shown_orders(&editor.document, &orders);
        assert_eq!(shown[1]["sound"], "Bang of Engine");
    }

    #[test]
    fn music_is_made_changed_and_described() {
        let file = write_tone("music_tool.wav", 0.1);
        let mut editor = editor();
        let all = json!({
            "import": [{ "file": file, "name": "Kick" }],
            "music": [{
                "name": "Chase",
                "tempo": 140,
                "sections": [
                    { "name": "Calm", "bars": 2, "loops": { "Drums": "Kick" } },
                    { "name": "Fight", "bars": 4, "then": { "goes": "Calm" }, "starts": "beat",
                      "loops": { "drums": { "sound": "Kick", "volume": 0.5 } } },
                ],
                "layers": [{ "name": "Drums", "by": "Danger" }],
                "hits": [{ "name": "Boom", "sound": "Kick" }],
                "parameters": { "Danger": 0.4 },
            }],
        });
        let answer = call(&mut editor, "change_sounds", all).unwrap();
        let shown = answer["sounds"][1]["music"].clone();
        assert_eq!(shown["sections"][0]["then"], "repeats");
        assert_eq!(shown["sections"][1]["then"], json!({ "goes": "Calm" }));
        assert_eq!(shown["sections"][1]["loops"]["Drums"]["volume"], 0.5);
        assert_eq!(shown["parameters"]["Danger"], json!(0.4));
        let before = editor.document.clone();
        let with = |name: &str, value: Value| {
            let mut music = shown.clone();
            music["name"] = "Chase".into();
            music[name] = value;
            json!({ "music": [music] })
        };
        // What is shown can be given back.
        call(&mut editor, "change_sounds", with("tempo", json!(140))).unwrap();
        assert!(editor.document == before);
        for wrong in [
            with("tempo", json!(5)),
            with("sections", json!([])),
            with(
                "sections",
                json!([{ "name": "A", "bars": 1, "then": "stops" }]),
            ),
            with(
                "sections",
                json!([{ "name": "A", "bars": 1, "starts": "later" }]),
            ),
            with(
                "sections",
                json!([{ "name": "A", "bars": 1, "loops": { "Bass": "Kick" } }]),
            ),
            with(
                "sections",
                json!([{ "name": "A", "bars": 1, "loops": { "Drums": "Snare" } }]),
            ),
            with("layers", json!([{ "name": "Drums", "by": "Section" }])),
            with("parameters", json!({ "Speed": 1 })),
            json!({ "delete": ["Kick"] }),
        ] {
            let answer = call(&mut editor, "change_sounds", wrong.clone());
            assert!(answer.is_err(), "{wrong}");
            assert!(editor.document == before, "{wrong}");
        }
        // For try_game.
        let id = editor.document.sounds[1].id;
        let orders = [
            (0.0, Order::Play(1, id, At::Everywhere)),
            (
                1.0,
                Order::Set(1, word("Section"), cues::Value::Word(word("fight"))),
            ),
            (2.0, Order::Hit(1, hit_word("Boom"))),
        ];
        let shown = shown_orders(&editor.document, &orders);
        assert_eq!(shown[1]["sound"], "the section Fight of Chase");
        assert_eq!(shown[2]["sound"], "Boom of Chase");
        std::fs::remove_file(file).unwrap();
    }
}
