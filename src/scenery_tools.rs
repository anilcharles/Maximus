//! What AI tools can do with terrain and post process volumes.

use glam::{vec2, vec3};
use rmcp::model::JsonObject;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    document::Object,
    editor::Editor,
    heights::HeightMap,
    sculpt::{RADIUS, Sculpted, Stroke, Tool},
    sky::LOOKS,
    sound_tools::read_echo,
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
    /// true takes away everything that was shaped with sculpt_terrain or by hand.
    clear_sculpting: Option<bool>,
}

pub fn change_terrain(editor: &mut Editor, given: ChangeTerrain) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let place = find(editor, &given.object)?;
    let mut object = editor.document.objects[place].clone();
    let known = object.ground().map(|terrain| (**terrain).clone());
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
    if given.clear_sculpting == Some(true) {
        terrain.sculpted = Sculpted::default();
    }
    object.terrain = Some(terrain.into());
    object.check()?;
    let answer = shown_scenery(&object).unwrap_or_default();
    editor.document.objects[place] = object;
    Ok(Outcome::Done(format!("Changed {}", given.object), answer))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SculptTerrain {
    /// The name of the terrain.
    object: String,
    /// flatten makes a level place such as for a house, ramp goes evenly from the height at the first point to
    /// that at the last, such as a road, and noise adds bumps. erode lets rain carve gullies.
    tool: Tool,
    /// Where the stroke goes, as x and z in the scene, in meters. One point is a single dab.
    points: Vec<[f32; 2]>,
    /// How far it reaches to each side, in meters, from 1 to 500. 20 if left out.
    radius: Option<f32>,
    /// How much of the radius gets weaker towards the edge, from 0 to 1. 0.8 if left out.
    softness: Option<f32>,
    /// For raise, lower and noise how many meters, up to 1000. 5 if left out. For smooth, flatten, ramp and erode
    /// how much of it is done, from 0 to 1. 1 if left out.
    amount: Option<f32>,
    /// Only for flatten: how high the ground gets in the scene, in meters. If left out, as high as it is at
    /// the first point.
    height: Option<f32>,
}

pub fn sculpt_terrain(editor: &mut Editor, given: SculptTerrain) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let index = find(editor, &given.object)?;
    let seed = editor.sculpting.next_rain();
    let object = &editor.document.objects[index];
    let ground = object.ground();
    let ground = ground.ok_or_else(|| format!("{:?} is not a terrain.", given.object))?;
    let in_meters = matches!(given.tool, Tool::Raise | Tool::Lower | Tool::Noise);
    let (usual, most) = if in_meters { (5.0, 1000.0) } else { (1.0, 1.0) };
    let radius = given.radius.unwrap_or(20.0);
    let softness = given.softness.unwrap_or(0.8);
    let amount = given.amount.unwrap_or(usual);
    for (name, value, [low, high]) in [
        ("radius", radius, RADIUS),
        ("softness", softness, [0.0, 1.0]),
        ("amount", amount, [0.0, most]),
    ] {
        if !(low..=high).contains(&value) {
            return Err(format!("{name} has to be from {low} to {high}."));
        }
    }
    if !(1..=200).contains(&given.points.len()) {
        return Err("A stroke needs 1 to 200 points.".into());
    }
    let is_near = |value: &f32| value.abs() <= 1e5;
    if !given
        .points
        .iter()
        .flatten()
        .chain(&given.height)
        .all(is_near)
    {
        return Err("A place has to be at most 100 km away.".into());
    }
    if given.height.is_some() && given.tool != Tool::Flatten {
        return Err("Only flatten takes a height.".into());
    }
    let to_scene = editor.shown(object).transform();
    let back = to_scene.inverse();
    let [x, y, z] = [0, 1, 2].map(|axis| to_scene.col(axis).truncate().length().max(1e-6));
    let places = given.points.iter().map(|[x, z]| {
        let height = given.height.unwrap_or(0.0);
        back.transform_point3(vec3(*x, height, *z))
    });
    let mut path: Vec<_> = places.collect();
    let flat: Vec<_> = path.iter().map(|place| vec2(place.x, place.z)).collect();
    if given.height.is_none() {
        let ends = ground.heights_at(&[flat[0], flat[flat.len() - 1]]);
        let ways = flat.windows(2).map(|ends| ends[0].distance(ends[1]));
        let whole = ways.clone().sum::<f32>().max(1e-6);
        path[0].y = ends[0];
        let mut far = 0.0;
        for (place, way) in path[1..].iter_mut().zip(ways) {
            far += way;
            let rise = if given.tool == Tool::Ramp {
                ends[1] - ends[0]
            } else {
                0.0
            };
            place.y = ends[0] + rise * far / whole;
        }
    }
    let stroke = Stroke {
        tool: given.tool,
        path,
        radius: radius / (x * z).sqrt(),
        softness,
        amount: if in_meters { amount / y } else { amount },
        seed,
    };
    let Some((new, _)) = ground.sculpt(&[stroke], false) else {
        return Err(format!("The stroke is beside {:?}.", given.object));
    };
    new.check()?;
    let heights = new.heights_at(&flat);
    let heights = flat.iter().zip(heights).map(|(place, height)| {
        let place = to_scene.transform_point3(vec3(place.x, height, place.y));
        shown(&place.y)
    });
    let answer = json!({ "heights_at_points": heights.collect::<Vec<_>>() });
    editor.document.objects[index].terrain = Some(new);
    Ok(Outcome::Done(format!("Shaped {}", given.object), answer))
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
    /// What it changes: fog (0 to 0.5), exposure (0.05 to 10), look, echo and outside. null leaves one as the
    /// world has it. echo is how sounds echo while the camera is inside: Small Room, Hall, Bathroom, Cave,
    /// Cathedral or Forest, or an object with some of amount, size and softness, from 0 to 1. outside is how
    /// much its walls muffle sounds from outside, from 0 to 1.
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
            ("echo", new) => volume.echo = read_echo(volume.echo, new)?,
            ("outside", new) => volume.outside = serde_json::from_value(new).map_err(wrong)?,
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
        // Its heights would fill pages.
        value["sculpted"] = json!(!terrain.sculpted.is_empty());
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
            "echo": shown(&volume.echo),
            "outside": shown(&volume.outside),
        },
    }))
}
