//! What AI tools can do with terrain and post process volumes.

use rmcp::model::JsonObject;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    document::Object,
    editor::Editor,
    heights::HeightMap,
    sky::LOOKS,
    terrain::Terrain,
    tools::{Outcome, find, folder, needs_editing, shown},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeTerrain {
    /// The name of the terrain.
    object: String,
    /// Another whole number gives another landscape.
    seed: Option<u32>,
    /// How long its sides are, in meters, from 50 to 4000.
    size: Option<f32>,
    /// How high its mountains are above the valley, in meters, up to 1500.
    height: Option<f32>,
    /// How wide the level ground along the river is, in meters, up to 1000.
    valley: Option<f32>,
    /// How wide the river bed is, in meters, up to 200. 0 is none. It is dry: add an object with the shape
    /// water just below 0 to fill it.
    river: Option<f32>,
    /// From 0 for soft hills to 1 for ridges and ravines that water carved.
    erosion: Option<f32>,
    /// How many ledges and bumps there are, from 0 to 1.
    roughness: Option<f32>,
    /// How far its points are from each other, in meters, from 0.25 to 16. A side has at most 1024.
    detail: Option<f32>,
    /// Pictures of how high the ground is, such as laser scans or what World Machine exports. They take
    /// the place of all numbers above. Smaller, more detailed ones can lie on a large one. An empty list
    /// goes back to the carved hills.
    heights: Option<Vec<HeightMap>>,
}

pub fn change_terrain(editor: &mut Editor, given: ChangeTerrain) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let place = find(editor, &given.object)?;
    let mut object = editor.document.objects[place].clone();
    let known = object
        .ground()
        .map(|terrain| Terrain::from(terrain.clone()));
    let mut terrain = known.ok_or_else(|| format!("{:?} is not a terrain.", given.object))?;
    terrain.seed = given.seed.unwrap_or(terrain.seed);
    for (value, new) in [
        (&mut terrain.size, given.size),
        (&mut terrain.height, given.height),
        (&mut terrain.valley, given.valley),
        (&mut terrain.river, given.river),
        (&mut terrain.erosion, given.erosion),
        (&mut terrain.roughness, given.roughness),
        (&mut terrain.detail, given.detail),
    ] {
        *value = new.unwrap_or(*value);
    }
    if let Some(mut heights) = given.heights {
        for map in &mut heights {
            if !map.file.is_absolute() {
                map.file = folder(editor)?.join(&map.file);
            }
            map.check()?;
            map.check_file()?;
        }
        terrain.heights = heights;
    }
    object.terrain = Some(terrain.into());
    object.check()?;
    let answer = shown_scenery(&object).unwrap_or_default();
    editor.document.objects[place] = object;
    Ok(Outcome::Done(format!("Changed {}", given.object), answer))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeVolume {
    /// The name of the volume.
    object: String,
    /// It counts everywhere, whatever its box is.
    everywhere: Option<bool>,
    /// From 0 to 100. Where volumes overlap, the one with more goes over the others.
    priority: Option<f32>,
    /// How far outside of its box it begins to count, in meters, up to 500.
    blend: Option<f32>,
    /// How much it counts inside, from 0 to 1.
    weight: Option<f32>,
    /// What it changes: fog (0 to 0.5), exposure (0.05 to 10) and look. null leaves one as the world has it.
    /// look is Plain, Film, Warm or Bleak, or an object with some of film_tone, bloom, contrast,
    /// saturation, temperature, tint, vignette and grain, with the limits of change_world.
    #[serde(default)]
    changes: JsonObject,
}

pub fn change_volume(editor: &mut Editor, given: ChangeVolume) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let place = find(editor, &given.object)?;
    let mut object = editor.document.objects[place].clone();
    let known = object.volume.as_ref();
    let mut volume = *known.ok_or_else(|| format!("{:?} is not a volume.", given.object))?;
    volume.everywhere = given.everywhere.unwrap_or(volume.everywhere);
    volume.priority = given.priority.unwrap_or(volume.priority);
    volume.blend = given.blend.unwrap_or(volume.blend);
    volume.weight = given.weight.unwrap_or(volume.weight);
    let wrong = |error: serde_json::Error| error.to_string();
    for (name, new) in given.changes {
        match (name.as_str(), new) {
            ("fog", new) => volume.fog = serde_json::from_value(new).map_err(wrong)?,
            ("exposure", new) => volume.exposure = serde_json::from_value(new).map_err(wrong)?,
            ("look", Value::Null) => volume.look = None,
            ("look", Value::String(name)) => {
                let known = LOOKS.iter().find(|(known, _)| *known == name);
                let (_, look) = known.ok_or_else(|| format!("There is no look {name:?}."))?;
                volume.look = Some(*look);
            }
            ("look", Value::Object(parts)) => {
                let mut look = shown(&volume.look.unwrap_or_default());
                for (name, new) in parts {
                    if look.get(&name).is_none() {
                        return Err(format!("A look has no {name:?}."));
                    }
                    look[name] = new;
                }
                volume.look = Some(serde_json::from_value(look).map_err(wrong)?);
            }
            (name, _) => return Err(format!("A volume can't change {name:?} like this.")),
        }
    }
    object.volume = Some(volume);
    object.check()?;
    let answer = shown_scenery(&object).unwrap_or_default();
    editor.document.objects[place] = object;
    Ok(Outcome::Done(format!("Changed {}", given.object), answer))
}

/// What a terrain or a volume has. Nothing for other objects.
pub fn shown_scenery(object: &Object) -> Option<Value> {
    if let Some(terrain) = object.ground() {
        let mut value = shown(terrain);
        if terrain.heights.is_empty() {
            value["points_apart"] = shown(&terrain.spacing());
        }
        return Some(value);
    }
    let volume = object.volume.as_ref()?;
    Some(json!({
        "everywhere": volume.everywhere,
        "priority": shown(&volume.priority),
        "blend": shown(&volume.blend),
        "weight": shown(&volume.weight),
        "changes": {
            "fog": shown(&volume.fog),
            "exposure": shown(&volume.exposure),
            "look": shown(&volume.look),
        },
    }))
}
