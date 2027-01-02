//! What AI tools can do with procedural generation.

use rmcp::model::JsonObject;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    document::{Object, Shape},
    editor::Editor,
    procedural::{
        DENSITY, DISTANCE, Generation, HEIGHT, Layer, MOST_LAYERS, MOST_THINGS, PATCH, SINK, SIZE,
        SLOPE, Thing, can_hold,
    },
    tools::{Outcome, find, needs_editing, shown},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeGenerator {
    /// The name of the generator.
    object: String,
    /// Another whole number gives another arrangement.
    seed: Option<u32>,
    /// The name of the only object that things stand on, such as the ground. Nothing is placed where
    /// another object covers it. An empty text stands for whatever is
    /// highest. Plants, hidden objects and what moves don't count.
    surface: Option<String>,
    /// All of its layers, in order. The clearance of each is to the ones before it. A layer that has the
    /// name of one from before keeps what isn't given here. Layers that aren't in the list are removed.
    #[schemars(schema_with = "layers_schema")]
    layers: Option<Vec<JsonObject>>,
    /// Replaces the generator with an object for each thing that it places, after the other changes.
    #[serde(default)]
    turn_into_objects: bool,
}

fn layers_schema(_: &mut SchemaGenerator) -> Schema {
    let number = |[low, high]: [f32; 2], about: &str| {
        json!({
            "type": "number", "minimum": low, "maximum": high, "description": about,
        })
    };
    let range = |[low, high]: [f32; 2], about: &str| {
        json!({
            "type": "array", "minItems": 2, "maxItems": 2, "description": about,
            "items": { "type": "number", "minimum": low, "maximum": high },
        })
    };
    let flag = |about: &str| json!({ "type": "boolean", "description": about });
    let part = [0.0, 1.0];
    json_schema!({
        "type": "array",
        "maxItems": MOST_LAYERS,
        "items": {
            "type": "object",
            "required": ["name"],
            "additionalProperties": false,
            "properties": {
                "name": { "type": "string" },
                "on": flag("Whether it places anything."),
                "things": {
                    "type": "array",
                    "maxItems": MOST_THINGS,
                    "description": "One of these is chosen at each place.",
                    "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "object": {
                                "type": "string",
                                "description": "The name of an object in the scene, or of a piece of an imported model. It is copied, \
                                                with its size, colors and material.",
                            },
                            "shape": {
                                "enum": ["plane", "cube", "sphere", "torus", "post", "rock", "tree",
                                         "grass"],
                                "description": "A plain shape, instead of an object.",
                            },
                            "keep": {
                                "type": "string",
                                "description": "Instead, the name of something that the layer has.",
                            },
                            "share": number([0.0, 1000.0],
                                "How often it is chosen, compared with the others. 1 is usual."),
                        },
                    },
                },
                "density": number(DENSITY, "How many there are on 100 square meters, at most."),
                "spacing": number(DISTANCE, "The least meters between two of them."),
                "clearance": number(DISTANCE, "The least meters to things of the layers before it."),
                "size": range(SIZE, "The smallest and largest, compared with the thing itself."),
                "slope": range(SLOPE, "How steep the ground can be, in degrees from level."),
                "height": range(HEIGHT, "How high the ground can be, in meters."),
                "coverage": number(part, "How much of the ground has any. Less than 1 leaves patches."),
                "patch": number(PATCH, "How large those patches are, in meters."),
                "turn": flag("Turned at random around the upright axis."),
                "downhill": flag("Its front (+z) looks downhill, more or less. For cliffs with an open back."),
                "lean": number(part, "How much it leans with the ground."),
                "sink": number(SINK, "How many meters deep it stands in the ground."),
                "solid": flag("Other objects collide with it while the scene plays."),
            },
        },
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GivenThing {
    object: Option<String>,
    shape: Option<Shape>,
    keep: Option<String>,
    share: Option<f32>,
}

/// The rules of a generator and what they lead to. Nothing for other objects.
pub fn shown_generation(editor: &Editor, object: &Object) -> Option<Value> {
    let generation = object.generation.as_ref()?;
    let made = editor.library.made_by(&editor.document, object);
    let layers = generation.layers.iter().enumerate().map(|(index, layer)| {
        let mut value = shown(layer);
        let things = layer.things.iter().map(|thing| {
            json!({
                "name": thing.object.name,
                "shape": thing.object.shape,
                "share": shown(&thing.share),
            })
        });
        value["things"] = things.collect();
        value["placed"] = made.counts.get(index).copied().unwrap_or(0).into();
        if made.thinned.contains(&index) {
            value["note"] = "Too many for one layer, so there are fewer.".into();
        }
        value
    });
    Some(json!({
        "seed": generation.seed,
        "surface": generation.surface,
        "placed": made.objects.len(),
        "layers": layers.collect::<Vec<_>>(),
    }))
}

pub fn change_generator(editor: &mut Editor, given: ChangeGenerator) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let place = find(editor, &given.object)?;
    let mut object = editor.document.objects[place].clone();
    let old = object.generation.take();
    let old = old.ok_or_else(|| format!("{:?} is not a generator.", given.object))?;
    let mut new = Generation {
        seed: given.seed.unwrap_or(old.seed),
        ..old.clone()
    };
    if let Some(surface) = given.surface {
        new.surface = match surface.is_empty() {
            true => None,
            false => {
                let known = &editor.document.objects[find(editor, &surface)?];
                if !can_hold(known) {
                    return Err(format!(
                        "Nothing can stand on {surface:?}: only on shapes and models that aren't hidden, plants or moving."
                    ));
                }
                Some(surface)
            }
        };
    }
    if let Some(layers) = given.layers {
        let layers = layers
            .into_iter()
            .map(|layer| read_layer(editor, &old, layer));
        new.layers = layers.collect::<Result<_, _>>()?;
    }
    object.generation = Some(new);
    object.check()?;
    let before = std::mem::replace(&mut editor.document.objects[place], object);
    // Also models that are only in the assets so far.
    editor.load_used_models();
    if given.turn_into_objects {
        let selected = editor.selected.clone();
        let count = editor.document.objects.len();
        if let Err(error) = editor.turn_into_objects(place) {
            editor.document.objects[place] = before;
            return Err(error);
        }
        // The person keeps what they had selected.
        let kept = selected.into_iter().filter(|&index| index != place);
        editor.selected = kept.map(|i| i - usize::from(i > place)).collect();
        let added = editor.document.objects.len() + 1 - count;
        let what = format!("Turned {} into {added} objects", given.object);
        return Ok(Outcome::Done(what, json!({ "added": added })));
    }
    let answer = shown_generation(editor, &editor.document.objects[place]);
    let what = format!("Changed {}", given.object);
    Ok(Outcome::Done(what, answer.unwrap_or_default()))
}

fn read_layer(editor: &Editor, old: &Generation, mut given: JsonObject) -> Result<Layer, String> {
    let name = given.get("name").and_then(Value::as_str);
    let name = name.ok_or("Every layer needs a name.")?.to_string();
    let wrong = |error: String| format!("Layer {name:?}: {error}");
    let known = old.layers.iter().find(|layer| layer.name == name);
    let mut layer = known.cloned().unwrap_or_default();
    if let Some(things) = given.remove("things") {
        let things: Vec<GivenThing> =
            serde_json::from_value(things).map_err(|error| wrong(error.to_string()))?;
        let things = things.into_iter().map(|given| {
            let mut thing = match (given.object, given.shape, given.keep) {
                (Some(name), None, None) => {
                    let thing = match find(editor, &name) {
                        Ok(index) => Thing::new(&editor.document.objects[index]),
                        // One that was only imported.
                        Err(error) => {
                            let mut models = editor.models_to_place().into_iter();
                            let piece = models.find(|piece| piece.name == name);
                            Thing::new(&piece.ok_or(error)?)
                        }
                    };
                    thing.ok_or_else(|| format!("{name:?} can't be placed"))
                }
                (None, Some(shape), None) => {
                    Thing::new(&Object::new(shape)).ok_or_else(|| "that can't be placed".into())
                }
                (None, None, Some(name)) => (layer.things.iter())
                    .find(|thing| thing.object.name == name)
                    .cloned()
                    .ok_or_else(|| format!("it has no {name:?} to keep")),
                _ => Err("a thing needs an object, a shape or something to keep".into()),
            }?;
            thing.share = given.share.unwrap_or(thing.share);
            Ok(thing)
        });
        layer.things = things.collect::<Result<_, String>>().map_err(wrong)?;
    }
    let mut value = shown(&layer);
    for (name, new) in given {
        if value.get(&name).is_none() {
            return Err(wrong(format!("there is no {name:?}")));
        }
        value[name] = new;
    }
    serde_json::from_value(value).map_err(|error| wrong(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::tests::{call, editor};

    #[test]
    fn what_was_only_imported_can_be_placed_and_turned_into_objects() {
        let path = crate::model::tests::write_square("tool-generator", [0, 1, 2, 0, 2, 3]);
        let mut editor = editor();
        editor.run_for_tool(crate::editor::Command::New);
        call(&mut editor, "import_model", json!({ "file": path })).unwrap();
        let forest = json!({ "objects": [{ "name": "Signs", "shape": "generator" }] });
        call(&mut editor, "add_objects", forest).unwrap();
        let things = json!([{ "object": "square" }]);
        let change = json!({
            "object": "Signs", "layers": [{ "name": "Trees", "things": things }],
            "turn_into_objects": true
        });
        call(&mut editor, "change_generator", change).unwrap();
        let mut objects = editor.document.objects.iter();
        assert!(objects.any(|object| object.model.as_ref() == Some(&path)));
        assert!(editor.library.has_model(&path));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
