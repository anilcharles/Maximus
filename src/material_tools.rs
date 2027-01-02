//! What AI tools can do with materials and images. The list of all tools is in tools.rs.

use std::{collections::HashMap, path::PathBuf};

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    document::Document,
    editor::Editor,
    material_editor::{Act, Edit, is_image},
    material_graph::{
        Blend, Displacement, Graph, KINDS, Kind, Node, Pin, Shading, Value as Setting,
    },
    materials::Source,
    tools::{
        Nothing, Outcome, all_or_nothing, find_all, find_file, folder, import_each, named,
        needs_editing, needs_list, shown,
    },
};

/// The most nodes that one material can get from tools.
const MOST: usize = 200;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetMaterial {
    /// The name of the material.
    material: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddMaterial {
    /// What it is called. If the name is taken, it gets a number after it.
    name: Option<String>,
    /// Makes a Material Instance of this material: it looks the same, except for the parameters
    /// that get a value of their own.
    instance_of: Option<String>,
    /// Makes a copy of this material instead.
    copy_of: Option<String>,
    /// Makes a material that shows this image, by the image's name.
    image: Option<String>,
    /// Makes a Material Function instead: nodes that other materials use as one node. It starts with
    /// a FunctionInput connected to a FunctionOutput.
    #[serde(default)]
    function: bool,
    /// The names of objects that get it.
    #[serde(default)]
    objects: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeMaterial {
    /// The name of the material.
    material: String,
    /// What it should be called.
    name: Option<String>,
    /// How it and what is behind it are put together. Masked has holes where its Opacity Mask is less
    /// than the clip value. Translucent and Additive let through what their Opacity leaves.
    blend: Option<Blend>,
    /// Its back is seen too, as of a sheet of paper.
    two_sided: Option<bool>,
    /// From which value of the opacity mask on there is something. 0.333 is usual.
    clip: Option<f32>,
    /// How light acts on it. Some inputs of the Material node only count for one of them:
    /// Subsurface Color and Subsurface for Subsurface and Foliage, Clear Coat and Coat Roughness for
    /// ClearCoat, Fuzz Color and Cloth for Cloth, and Scatter and Backlit for Hair.
    shading: Option<Shading>,
    /// How much light shines through to the other side, from 0 to 1. More than 0 makes the shading
    /// Foliage, unless it is something special. 0.4 is usual for leaves.
    translucent: Option<f32>,
    /// How far light gets inside, from 0 to 20 millimeters. Skin has about 4. Only seen with the
    /// technique subsurface, and in Path Traced. More than 0 makes the shading Subsurface. With it,
    /// nothing shines through.
    subsurface: Option<f32>,
    /// How the Displacement of its Material node moves the surface.
    displacement: Option<ChangeDisplacement>,
    /// Every scene of the project has it, and not only this one. Those that reusable objects need are in
    /// every scene anyway.
    in_all_scenes: Option<bool>,
    /// For an instance: the material that it follows.
    parent: Option<String>,
    /// For an instance: values of parameters by their names: a number, a list of three, true or
    /// false, or the name of an image. null follows the parent again.
    #[serde(default)]
    #[schemars(schema_with = "values_schema")]
    values: Map<String, Value>,
}

/// What is left out stays as it is.
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ChangeDisplacement {
    /// How far it is from a place where the value is 0 to one where it is 1, in meters, up to 10.
    /// Noise goes from -1 to 1 unless its output_min is 0.
    height: Option<f32>,
    /// The value that stays where it is, from 0 to 1. Less goes in, and more comes out.
    center: Option<f32>,
    /// About how many thousands of triangles each object gets, from 1 to 1000.
    detail: Option<f32>,
}

fn values_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": "object", "additionalProperties": {} })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeNodes {
    /// The name of the material.
    material: String,
    /// Done in this order. If one doesn't work, nothing is changed.
    steps: Vec<Step>,
    /// Lets the scene show the changes. True if left out, unless the person has changes of their
    /// own that they haven't applied yet.
    apply: Option<bool>,
}

/// One change to the nodes.
#[derive(Deserialize, JsonSchema)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    /// Adds a node.
    Add {
        /// A kind from list_material_nodes, such as TextureSample.
        kind: String,
        /// A name for it in the steps after this one.
        #[serde(rename = "as")]
        alias: Option<String>,
        #[serde(default)]
        #[schemars(schema_with = "values_schema")]
        settings: Map<String, Value>,
        /// Its top left corner in the graph, in points. A free place if left out.
        place: Option<[f32; 2]>,
    },
    /// Changes a setting of a node.
    Set {
        node: NodeName,
        setting: String,
        /// A number, a list of three, text, or true or false. The name of the image for an image.
        #[schemars(schema_with = "anything_schema")]
        value: Value,
    },
    /// Connects an output to an input, in place of what was connected there.
    Connect {
        from: NodeName,
        output: String,
        to: NodeName,
        input: String,
    },
    /// Removes the wire to an input.
    Disconnect { node: NodeName, input: String },
    /// Removes nodes with their wires.
    Remove { nodes: Vec<NodeName> },
    /// Moves a node in the graph.
    Move { node: NodeName, place: [f32; 2] },
    /// Gives a node a name that the person sees. Without one, it is called what it is.
    Rename {
        node: NodeName,
        #[serde(default)]
        name: String,
    },
    /// Writes a note above a node, or removes it.
    Note {
        node: NodeName,
        #[serde(default)]
        text: String,
    },
    /// Lets the wire to an input go through a new point, a Reroute node.
    Reroute {
        node: NodeName,
        input: String,
        /// Where the point is in the graph.
        place: [f32; 2],
    },
    /// Gives a Reroute a name, by which NamedRerouteUsage nodes can use it without a wire.
    NameReroute { node: NodeName, name: String },
    /// Makes a Material Function of nodes, and puts a node that uses it in their place.
    Collapse {
        nodes: Vec<NodeName>,
        /// What the function is called.
        name: String,
    },
    /// Puts the nodes of a function in the place of a MaterialFunction node.
    Expand { node: NodeName },
    /// Says what this function does, for those that use it.
    About { text: String },
    /// Makes a constant, a color or a TextureSample into a parameter, which instances can change.
    MakeParameter { node: NodeName, name: String },
    /// Removes all nodes that reach neither the Material node nor a FunctionOutput.
    Clean,
    /// Throws away all changes that were not applied yet.
    Discard,
}

fn anything_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({})
}

/// The number that get_material gives, the name from a step before, or "material" for the node
/// that everything has to reach.
#[derive(Clone, Deserialize)]
#[serde(untagged)]
enum NodeName {
    Id(u32),
    Alias(String),
}

impl JsonSchema for NodeName {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "NodeName".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": ["integer", "string"],
            "description": "The id of a node, its name from the step that added it, or \"material\"."
        })
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteMaterials {
    /// The names of materials that nothing uses.
    #[serde(default)]
    materials: Vec<String>,
    /// The names of images that no material uses. Their files stay.
    #[serde(default)]
    images: Vec<String>,
    /// The names of 3D models and HDRIs that no object uses. Their files stay.
    #[serde(default)]
    files: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportImage {
    /// A .png or .jpg file on this computer: its full path, or only its name if it is in the
    /// folder that list_scenes gives.
    file: Option<PathBuf>,
    /// Several files at once, instead of `file`.
    #[serde(default)]
    files: Vec<PathBuf>,
    /// What it is called, for a single file. Made from the name of the file if left out.
    name: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameImage {
    /// The name of the image, the 3D model or the HDRI. An image comes first, so give the path of a model
    /// that has the same name.
    image: String,
    /// What it should be called.
    name: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShowMaterial {
    /// The name of the material. Goes back to the scene if left out.
    material: Option<String>,
}

pub fn find_material(document: &Document, name: &str) -> Result<u32, String> {
    let mut found = document.materials.iter().filter(|known| known.name == name);
    match (found.next(), found.next()) {
        (Some(material), None) => Ok(material.id),
        (Some(_), Some(_)) => Err(format!(
            "Several materials are called {name:?}. The person has to rename one of them."
        )),
        (None, _) => Err(format!("No material is called {name:?}.")),
    }
}

fn check_place(place: [f32; 2]) -> Result<(), String> {
    match place.iter().all(|x| x.abs() <= 1e5) {
        true => Ok(()),
        false => Err("That place is too far away.".into()),
    }
}

/// Whether a graph has room for more nodes.
fn check_room(graph: &Graph, more: usize) -> Result<(), String> {
    match graph.nodes.len() + more <= MOST {
        true => Ok(()),
        false => Err(format!("A material can have at most {MOST} nodes.")),
    }
}

fn find_image(document: &Document, name: &str) -> Result<u32, String> {
    let mut found = document.images.iter().filter(|known| known.name == name);
    match (found.next(), found.next()) {
        (Some(image), None) => Ok(image.id),
        (Some(_), Some(_)) => Err(format!(
            "Several images are called {name:?}. The person has to rename one of them."
        )),
        (None, _) => Err(format!(
            "No image is called {name:?}. import_image adds one."
        )),
    }
}

pub fn material_name(document: &Document, id: u32) -> Value {
    let known = document.material(id);
    known.map_or(Value::Null, |known| known.name.clone().into())
}

/// The materials and images of the scene, for get_scene.
pub fn overview(document: &Document) -> [Value; 2] {
    let materials = document.materials.iter().map(|material| {
        let mut value = json!({
            "name": material.name,
            "used_by": document.users(material.id),
        });
        if let Source::Instance { parent, .. } = material.source {
            value["instance_of"] = material_name(document, parent);
        }
        if let Some(graph) = material.draft().filter(|graph| graph.is_function()) {
            value["function"] = match graph.about.as_str() {
                "" => true.into(),
                about => about.into(),
            };
        }
        value
    });
    let images = document.images.iter();
    let images = images.map(|image| json!({ "name": image.name, "file": image.file }));
    [materials.collect(), images.collect()]
}

pub fn get_material(editor: &mut Editor, given: GetMaterial) -> Result<Outcome, String> {
    needs_list(editor)?;
    let document = &editor.document;
    let id = find_material(document, &given.material)?;
    let material = document.material(id).ok_or("It is gone.")?;
    let parameters = document.parameters(id).into_iter().map(|parameter| {
        let mut value = json!({
            "name": parameter.name,
            "value": match parameter.node.kind.has_image() {
                true => image_name(document, &parameter.value),
                false => shown(&parameter.value),
            },
            "group": shown(&parameter.node.get("group")),
        });
        if material.is_instance() {
            value["own"] = parameter.is_own.into();
        }
        value
    });
    let users = document.objects.iter();
    let users = users.filter(|object| object.uses(id));
    let mut answer = json!({
        "name": material.name,
        "parameters": parameters.collect::<Vec<_>>(),
        "objects": users.map(|object| object.name.as_str()).take(MOST).collect::<Vec<_>>(),
    });
    let callers = document.callers(id).map(|known| known.name.as_str());
    let callers: Vec<_> = callers.take(MOST).collect();
    if !callers.is_empty() {
        answer["materials_with_it_as_function"] = callers.into();
    }
    match &material.source {
        Source::Instance { parent, .. } => {
            answer["instance_of"] = material_name(document, *parent);
        }
        Source::Nodes { .. } => {
            if let Some(graph) = material.draft() {
                describe(document, graph, &mut answer);
            }
            answer["applied"] = (!material.is_waiting()).into();
        }
    }
    Ok(Outcome::Tell(answer))
}

fn image_name(document: &Document, id: &Setting) -> Value {
    let image = document.image(id.number() as u32);
    image.map_or(Value::Null, |image| image.name.clone().into())
}

/// Adds what a tool can know about nodes.
fn describe(document: &Document, graph: &Graph, answer: &mut Value) {
    let nodes = graph.nodes.iter().map(|node| {
        let settings = node.kind.info().settings.iter().map(|setting| {
            let value = match (node.kind, setting.id) {
                (kind, "image") if kind.has_image() => image_name(document, &node.get("image")),
                (Kind::MaterialFunction, "function") => {
                    material_name(document, node.get("function").number() as u32)
                }
                _ => shown(&node.get(setting.id)),
            };
            (setting.id.to_string(), value)
        });
        let mut answer = json!({
            "id": node.id,
            "kind": node.kind,
            "place": shown(&node.place),
            "settings": settings.collect::<Map<_, _>>(),
        });
        if let Some(call) = &node.call {
            let inputs = call.inputs.iter();
            let inputs =
                inputs.map(|(id, name, width)| json!({ "id": id, "name": name, "values": width }));
            answer["inputs"] = inputs.collect();
            let outputs = call.outputs.iter();
            answer["outputs"] = outputs
                .map(|(id, name)| json!({ "id": id, "name": name }))
                .collect();
        }
        for (id, text) in [("name", &node.label), ("note", &node.note)] {
            if !text.is_empty() {
                answer[id] = text.as_str().into();
            }
        }
        answer
    });
    answer["nodes"] = nodes.collect();
    answer["wires"] = shown(&graph.wires);
    answer["blend"] = json!(graph.blend);
    answer["two_sided"] = graph.two_sided.into();
    answer["clip"] = shown(&graph.clip);
    answer["shading"] = json!(graph.shading);
    answer["translucent"] = shown(&graph.translucent);
    answer["subsurface"] = shown(&graph.subsurface);
    answer["displacement"] = shown(&graph.displacement);
    let problems = graph.compile(None).problems.into_iter();
    let problems = problems.map(|problem| json!({ "node": problem.node, "text": problem.text }));
    answer["problems"] = problems.collect();
}

pub fn list_material_nodes(_: &mut Editor, _: Nothing) -> Result<Outcome, String> {
    let kinds = KINDS.iter().map(|info| {
        let inputs = info.inputs.iter().map(|input| match input.takes() {
            Some(values) => json!({ "id": input.id, "values": values }),
            None => json!({ "id": input.id }),
        });
        let settings = info.settings.iter();
        let settings = settings.map(|setting| (setting.id.into(), shown(&setting.usual.value())));
        let choices = info.settings.iter();
        let choices = choices
            .filter_map(|setting| Some((setting.id.into(), json!(info.kind.choices(setting.id)?))));
        json!({
            "kind": info.kind,
            "about": info.about,
            "inputs": inputs.collect::<Vec<_>>(),
            "outputs": info.outputs.iter().map(|output| output.id).collect::<Vec<_>>(),
            "settings": settings.collect::<Map<_, _>>(),
            "choices": choices.collect::<Map<_, _>>(),
        })
    });
    Ok(Outcome::Tell(json!({
        "nodes": kinds.collect::<Vec<_>>(),
        "note": "An input with a setting of the same name uses that while nothing is connected. \
                 Without wires, uvs are those of the surface, and position is that in the world.",
    })))
}

pub fn add_material(editor: &mut Editor, given: AddMaterial) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let objects = match given.objects.is_empty() {
        true => Vec::new(),
        false => find_all(editor, &given.objects)?,
    };
    let (instance, copy) = (given.instance_of.as_deref(), given.copy_of.as_deref());
    let find = |name| find_material(&editor.document, name);
    let act = match (instance, copy, given.image.as_deref()) {
        (None, None, None) if given.function => Act::NewFunction,
        _ if given.function => {
            return Err("A function can't be made of something else here.".into());
        }
        (None, None, None) => Act::New(Vec::new()),
        (Some(parent), None, None) => Act::Instance(find(parent)?, Vec::new()),
        (None, Some(known), None) => Act::Duplicate(find(known)?),
        (None, None, Some(image)) => {
            Act::FromImage(find_image(&editor.document, image)?, Vec::new())
        }
        _ => return Err("Give only one of instance_of, copy_of and image.".into()),
    };
    let name = all_or_nothing(editor, |editor| {
        let id = editor.act_quietly(act)?.ok_or("Nothing was made.")?;
        if let Some(name) = given.name {
            editor.act_quietly(Act::Rename(id, name))?;
        }
        if !objects.is_empty() {
            editor.act_quietly(Act::Assign(objects, Some(id)))?;
        }
        Ok(material_name(&editor.document, id))
    })?;
    let what = format!("Added the material {}", name.as_str().unwrap_or_default());
    Ok(Outcome::Done(what, json!({ "added": name })))
}

pub fn change_material(editor: &mut Editor, given: ChangeMaterial) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let id = find_material(&editor.document, &given.material)?;
    let mut acts = Vec::new();
    if let Some(parent) = &given.parent {
        acts.push(Act::SetParent(id, find_material(&editor.document, parent)?));
    }
    for (name, value) in given.values {
        let value = match value {
            Value::Null => None,
            Value::String(image) => {
                Some(Setting::Number(find_image(&editor.document, &image)? as f32))
            }
            value => Some(setting(value)?),
        };
        acts.push(Act::SetValue(id, name, value));
    }
    let blend = given.blend.is_some() || given.clip.is_some();
    let inside = given.translucent.is_some() || given.subsurface.is_some();
    if let Some(name) = &given.name {
        is_free(&editor.document, id, name)?;
        acts.push(Act::Rename(id, name.clone()));
    }
    if let Some(shared) = given.in_all_scenes {
        acts.push(Act::Share(id, shared));
    }
    if acts.is_empty()
        && !blend
        && !inside
        && given.shading.is_none()
        && given.two_sided.is_none()
        && given.displacement.is_none()
    {
        return Err("Say what to change.".into());
    }
    all_or_nothing(editor, |editor| {
        for act in acts {
            editor.act_quietly(act)?;
        }
        if blend
            || inside
            || given.two_sided.is_some()
            || given.shading.is_some()
            || given.displacement.is_some()
        {
            let material = editor.document.material(id).ok_or("It is gone.")?;
            let was_waiting = material.is_waiting();
            let graph = material.draft().ok_or(
                "Only its parent can be blended or shaded another way, be two-sided or displaced.",
            )?;
            let known = graph.displacement;
            let blending = given.blend.unwrap_or(graph.blend);
            let clip = given.clip.unwrap_or(graph.clip);
            let translucent = given.translucent.unwrap_or(graph.translucent);
            let subsurface = given.subsurface.unwrap_or(graph.subsurface);
            if blend {
                editor.act_quietly(Act::Edit(id, Edit::Blend(blending, clip)))?;
            }
            if let Some(two_sided) = given.two_sided {
                editor.act_quietly(Act::Edit(id, Edit::TwoSided(two_sided)))?;
            }
            if inside {
                editor.act_quietly(Act::Edit(id, Edit::Inside(translucent, subsurface)))?;
            }
            if let Some(shading) = given.shading {
                editor.act_quietly(Act::Edit(id, Edit::Shade(shading)))?;
            }
            if let Some(given) = given.displacement {
                let displacement = Displacement {
                    height: given.height.unwrap_or(known.height),
                    center: given.center.unwrap_or(known.center),
                    detail: given.detail.unwrap_or(known.detail),
                };
                editor.act_quietly(Act::Edit(id, Edit::Displace(displacement)))?;
            }
            if !was_waiting {
                editor.act_quietly(Act::Apply(id))?;
            }
        }
        Ok(())
    })?;
    let what = format!("Changed the material {}", given.material);
    Ok(Outcome::Done(what, Value::Null))
}

fn is_free(document: &Document, id: u32, name: &str) -> Result<(), String> {
    let mut others = document.materials.iter().filter(|known| known.id != id);
    if name.trim().is_empty() || others.any(|known| known.name == name.trim()) {
        return Err(format!("Another material is called {name:?} already."));
    }
    Ok(())
}

/// A value from a tool as the graph has it.
fn setting(value: Value) -> Result<Setting, String> {
    let wrong = format!("{value} should be a number, a list of three, text, or true or false.");
    serde_json::from_value(value).map_err(|_| wrong)
}

/// The value of a setting, with an image by its name.
fn setting_of(
    document: &Document,
    kind: Kind,
    name: &str,
    value: Value,
) -> Result<Setting, String> {
    if kind.has_image() && name == "image" {
        return match value {
            Value::Null => Ok(Setting::Number(0.0)),
            Value::String(image) => Ok(Setting::Number(find_image(document, &image)? as f32)),
            _ => Err("An image is given by its name.".into()),
        };
    }
    if kind == Kind::MaterialFunction && name == "function" {
        let Value::String(name) = value else {
            return Err("A function is given by its name.".into());
        };
        let id = find_material(document, &name)?;
        let graph = document.material(id).and_then(|known| known.draft());
        if !graph.is_some_and(|graph| graph.is_function()) {
            return Err(format!(
                "{name:?} has no FunctionOutput, so it is no function."
            ));
        }
        return Ok(Setting::Number(id as f32));
    }
    setting(value)
}

pub fn change_material_nodes(editor: &mut Editor, given: ChangeNodes) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let id = find_material(&editor.document, &given.material)?;
    let was_waiting = (editor.document.material(id)).is_some_and(|known| known.is_waiting());
    let discards = given.steps.iter().any(|step| matches!(step, Step::Discard));
    let apply = given.apply.unwrap_or(!was_waiting || discards);
    if given.steps.is_empty() && !apply {
        return Err("There are no steps.".into());
    }
    let names = all_or_nothing(editor, |editor| {
        let mut names = HashMap::new();
        let mut free = Vec::new();
        for (index, step) in given.steps.into_iter().enumerate() {
            let done = do_step(editor, id, step, &mut names, &mut free);
            done.map_err(|error| format!("Step {}: {error}", index + 1))?;
        }
        let places = arranged(graph_of(editor, id)?, &free);
        editor.act_quietly(Act::Edit(id, Edit::Place(places)))?;
        if apply {
            editor.act_quietly(Act::Apply(id))?;
        }
        Ok(names)
    })?;
    let mut answer = json!({ "added": names });
    if let Some(material) = editor.document.material(id) {
        answer["applied"] = (!material.is_waiting()).into();
        let problems = material.draft().map(|graph| graph.compile(None).problems);
        let problems = problems.into_iter().flatten().map(|problem| problem.text);
        answer["problems"] = problems.collect();
    }
    let what = format!("Changed the nodes of {}", given.material);
    Ok(Outcome::Done(what, answer))
}

fn graph_of(editor: &Editor, id: u32) -> Result<&Graph, String> {
    let material = editor.document.material(id);
    let graph = material.and_then(|known| known.draft());
    graph.ok_or_else(|| "A Material Instance has no nodes. Change those of its parent.".into())
}

/// `names` are those from the steps before, and `free` the nodes that still need a place.
fn do_step(
    editor: &mut Editor,
    id: u32,
    step: Step,
    names: &mut HashMap<String, u32>,
    free: &mut Vec<u32>,
) -> Result<(), String> {
    let graph = graph_of(editor, id)?;
    let find = |name: &NodeName| -> Result<&Node, String> {
        let (node, name) = match name {
            NodeName::Id(id) => (graph.node(*id), id.to_string()),
            NodeName::Alias(name) if name == "material" => (Some(graph.main()), name.clone()),
            NodeName::Alias(name) => (names.get(name).and_then(|id| graph.node(*id)), name.clone()),
        };
        node.ok_or_else(|| format!("There is no node {name}."))
    };
    let edit = match step {
        Step::Add {
            kind,
            alias,
            settings,
            place,
        } => {
            check_room(graph, 1)?;
            let kind: Kind = serde_json::from_value(kind.clone().into())
                .map_err(|_| format!("There is no kind of node {kind:?}."))?;
            let settings = settings.into_iter().map(|(name, value)| {
                let value = setting_of(&editor.document, kind, &name, value)?;
                Ok((name, value))
            });
            let settings = settings.collect::<Result<Vec<_>, String>>()?;
            // An image says how to read it, but not against what the tool wants.
            let (first, last) =
                (settings.into_iter()).partition::<Vec<_>, _>(|(n, _)| n == "image");
            place.map_or(Ok(()), check_place)?;
            let node = editor.act_quietly(Act::Edit(
                id,
                Edit::Add {
                    kind,
                    place: place.unwrap_or_default(),
                    settings: Vec::new(),
                    wire: None,
                },
            ))?;
            let node = node.ok_or("Nothing was added.")?;
            for (name, value) in first.into_iter().chain(last) {
                editor.act_quietly(Act::Edit(id, Edit::Set(node, name, value)))?;
            }
            if place.is_none() {
                free.push(node);
            }
            names.insert(alias.unwrap_or_else(|| node.to_string()), node);
            return Ok(());
        }
        Step::Set {
            node,
            setting,
            value,
        } => {
            let node = find(&node)?;
            let value = setting_of(&editor.document, node.kind, &setting, value)?;
            Edit::Set(node.id, setting, value)
        }
        Step::Connect {
            from,
            output,
            to,
            input,
        } => Edit::Connect(
            Pin::output(find(&from)?.id, &output),
            Pin::input(find(&to)?.id, &input),
        ),
        Step::Disconnect { node, input } => {
            let node = find(&node)?;
            if graph.wire_to(node.id, &input).is_none() {
                return Err(format!("Nothing is connected to {input:?}."));
            }
            Edit::Disconnect(Pin::input(node.id, &input))
        }
        Step::Remove { nodes } => {
            let nodes = nodes.iter().map(|node| Ok(find(node)?.id));
            Edit::Remove(nodes.collect::<Result<_, String>>()?)
        }
        Step::Move { node, place } => {
            check_place(place)?;
            Edit::Place(vec![(find(&node)?.id, place)])
        }
        Step::Rename { node, name } => Edit::Rename(find(&node)?.id, name),
        Step::Note { node, text } => Edit::Note(find(&node)?.id, text),
        Step::Reroute { node, input, place } => {
            check_place(place)?;
            check_room(graph, 1)?;
            Edit::Reroute(Pin::input(find(&node)?.id, &input), place)
        }
        Step::MakeParameter { node, name } => {
            let node = find(&node)?.id;
            editor.act_quietly(Act::Edit(id, Edit::MakeParameter(node)))?;
            Edit::Set(node, "name".into(), Setting::Text(name))
        }
        Step::NameReroute { node, name } => {
            let node = find(&node)?.id;
            editor.act_quietly(Act::Edit(id, Edit::NameReroute(node)))?;
            Edit::Set(node, "name".into(), Setting::Text(name))
        }
        Step::Collapse { nodes, name } => {
            let nodes = nodes.iter().map(|node| Ok(find(node)?.id));
            let nodes = nodes.collect::<Result<_, String>>()?;
            let made = editor.act_quietly(Act::Collapse(id, nodes))?;
            editor.act_quietly(Act::Rename(made.ok_or("Nothing was made.")?, name))?;
            return Ok(());
        }
        Step::Expand { node } => {
            let node = find(&node)?;
            let function = node.get("function").number() as u32;
            let inside = graph.linked.functions.get(&function);
            check_room(graph, inside.map_or(0, |inside| inside.nodes.len()))?;
            Edit::Expand(node.id)
        }
        Step::About { text } => Edit::About(text),
        Step::Clean => Edit::Clean,
        Step::Discard => {
            editor.act_quietly(Act::Discard(id))?;
            return Ok(());
        }
    };
    editor.act_quietly(Act::Edit(id, edit))?;
    Ok(())
}

/// Places for nodes that have none: each to the left of what it leads to, where nothing is yet.
fn arranged(graph: &Graph, free: &[u32]) -> Vec<(u32, [f32; 2])> {
    const COLUMN: f32 = 248.0;
    // More than the highest node.
    const ROW: f32 = 232.0;
    // How many wires it is away from the end, by the longest way.
    let mut steps: HashMap<u32, usize> = HashMap::from([(graph.main().id, 0)]);
    for _ in 0..graph.nodes.len() {
        for wire in &graph.wires {
            if let Some(&end) = steps.get(&wire.to) {
                let known = steps.entry(wire.from).or_default();
                *known = (*known).max(end + 1);
            }
        }
    }
    let [right, top] = graph.main().place;
    let near =
        |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 200.0 && (a[1] - b[1]).abs() < 224.0;
    let others = graph.nodes.iter().filter(|node| !free.contains(&node.id));
    let mut taken: Vec<_> = others.map(|node| node.place).collect();
    let mut places = Vec::new();
    for &id in free.iter().filter(|id| graph.node(**id).is_some()) {
        let column = steps.get(&id).copied().unwrap_or(1);
        let x = right - COLUMN * column as f32;
        let place = (0..)
            .map(|row| [x, top + ROW * row as f32])
            .find(|place| !taken.iter().any(|other| near(*other, *place)))
            .expect("there is always a free row further down");
        taken.push(place);
        places.push((id, place));
    }
    places
}

pub fn delete_materials(editor: &mut Editor, given: DeleteMaterials) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let names: Vec<_> = given
        .materials
        .iter()
        .chain(&given.images)
        .chain(&given.files)
        .cloned()
        .collect();
    if names.is_empty() {
        return Err("Name at least one material, image or file.".into());
    }
    all_or_nothing(editor, |editor| {
        for name in &given.materials {
            let id = find_material(&editor.document, name)?;
            editor.act_quietly(Act::Delete(id))?;
        }
        for name in &given.images {
            let id = find_image(&editor.document, name)?;
            editor.act_quietly(Act::DeleteImage(id))?;
        }
        for name in &given.files {
            let id = find_file(&editor.document, name)?;
            editor.document.delete_file(id)?;
        }
        Ok(())
    })?;
    editor.materials.check(&editor.document);
    Ok(Outcome::Done(
        format!("Deleted {}", named(&names)),
        Value::Null,
    ))
}

pub fn import_image(editor: &mut Editor, given: ImportImage) -> Result<Outcome, String> {
    needs_editing(editor)?;
    import_each(
        editor,
        given.file,
        given.files,
        given.name,
        import_one_image,
    )
}

fn import_one_image(
    editor: &mut Editor,
    file: PathBuf,
    name: Option<String>,
) -> Result<Outcome, String> {
    if !is_image(&file) {
        return Err("Only .png and .jpg files can be imported.".into());
    }
    let path = match file.is_absolute() {
        true => file,
        false => folder(editor)?.join(file),
    };
    let id = all_or_nothing(editor, |editor| {
        let id = editor.act_quietly(Act::ImportFile(path))?.unwrap_or(0);
        if let Some(name) = name {
            editor.act_quietly(Act::RenameImage(id, name))?;
        }
        Ok(id)
    })?;
    let image = editor.document.image(id).ok_or("It is gone.")?;
    let size = editor.library.image(&image.file).map(|image| image.size());
    let answer = json!({ "added": image.name, "read_as": image.reading(), "size": size });
    Ok(Outcome::Done(
        format!("Added the image {}", image.name),
        answer,
    ))
}

pub fn rename_image(editor: &mut Editor, given: RenameImage) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let name = match find_image(&editor.document, &given.image) {
        Ok(id) => {
            editor.act_quietly(Act::RenameImage(id, given.name))?;
            editor.document.image(id).map(|image| image.name.clone())
        }
        Err(error) => {
            let id = find_file(&editor.document, &given.image).map_err(|_| error)?;
            editor.document.rename_file(id, &given.name)?;
            editor.document.file(id).map(|file| file.name.clone())
        }
    };
    Ok(Outcome::Done(
        format!("Renamed {}", given.image),
        json!({ "name": name }),
    ))
}

pub fn show_material(editor: &mut Editor, given: ShowMaterial) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let Some(name) = given.material else {
        editor.act_now(Act::ShowScene)?;
        return Ok(Outcome::Done("Showed the scene".into(), Value::Null));
    };
    let id = find_material(&editor.document, &name)?;
    editor.act_now(Act::Open(id))?;
    Ok(Outcome::Done(
        format!("Showed the material {name}"),
        Value::Null,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::tests::{call, editor};

    #[test]
    fn nodes_get_names_and_the_surface_moves() {
        let mut editor = editor();
        let given = json!({ "name": "Rock", "objects": ["Cube"] });
        call(&mut editor, "add_material", given).unwrap();
        let steps = json!([
            { "do": "add", "kind": "Noise", "as": "bumps" },
            { "do": "rename", "node": "bumps", "name": "Rock Bumps" },
            { "do": "note", "node": "bumps", "text": "Large and soft" },
            { "do": "add", "kind": "SwitchParameter", "as": "switch" },
            { "do": "connect", "from": "bumps", "output": "out", "to": "switch", "input": "on" },
            { "do": "connect", "from": "switch", "output": "out", "to": "material", "input": "displacement" },
            { "do": "reroute", "node": "material", "input": "displacement", "place": [-60, 40] },
        ]);
        let given = json!({ "material": "Rock", "steps": steps });
        let done = call(&mut editor, "change_material_nodes", given).unwrap();
        assert_eq!(done["problems"], json!([]));
        let given = json!({ "material": "Rock", "displacement": { "height": 0.2, "detail": 2 } });
        call(&mut editor, "change_material", given).unwrap();
        let known = call(&mut editor, "get_material", json!({ "material": "Rock" })).unwrap();
        assert_eq!(known["displacement"]["center"], 0.5);
        assert!(known["nodes"].to_string().contains("Rock Bumps"));
        assert!(known["nodes"].to_string().contains("Large and soft"));
        let highest = |editor: &Editor| {
            let scene = editor.scene();
            let meshes = scene
                .objects
                .iter()
                .map(|object| &scene.meshes[object.mesh]);
            meshes.map(|mesh| mesh.indices.len()).max().unwrap()
        };
        assert!(highest(&editor) > 3000, "the cube has many triangles now");
        let given = json!({ "instance_of": "Rock", "name": "Flat", "objects": ["Cube"] });
        call(&mut editor, "add_material", given).unwrap();
        let given = json!({ "material": "Flat", "values": { "Switch": false } });
        call(&mut editor, "change_material", given).unwrap();
        let known = call(&mut editor, "get_material", json!({ "material": "Flat" })).unwrap();
        assert_eq!(known["parameters"][0]["value"], false);
    }

    #[test]
    fn a_material_can_be_made_of_nodes() {
        let mut editor = editor();
        let selected = editor.selected.clone();
        let given = json!({ "name": "Rust", "objects": ["Cube"] });
        let added = call(&mut editor, "add_material", given).unwrap();
        assert_eq!(added["added"], "Rust");
        // The person goes on with what they did.
        assert_eq!(
            (editor.materials.shown, &editor.selected),
            (None, &selected)
        );
        let steps = json!([
            { "do": "add", "kind": "Noise", "as": "spots", "settings": { "scale": 3 } },
            { "do": "add", "kind": "Constant3Vector", "as": "brown", "settings": { "value": [0.3, 0.1, 0.05] } },
            { "do": "make_parameter", "node": "brown", "name": "Rust Color" },
            { "do": "add", "kind": "Lerp", "as": "mix", "settings": { "a": 0.5 } },
            { "do": "connect", "from": "brown", "output": "out", "to": "mix", "input": "b" },
            { "do": "connect", "from": "spots", "output": "out", "to": "mix", "input": "alpha" },
            { "do": "connect", "from": "mix", "output": "out", "to": "material", "input": "base_color" },
            { "do": "set", "node": "material", "setting": "roughness", "value": 0.8 },
        ]);
        let given = json!({ "material": "Rust", "steps": steps });
        let done = call(&mut editor, "change_material_nodes", given).unwrap();
        assert_eq!(done["applied"], true);
        assert_eq!(done["problems"], json!([]));
        let known = call(&mut editor, "get_material", json!({ "material": "Rust" })).unwrap();
        assert_eq!(known["nodes"].as_array().unwrap().len(), 4);
        assert_eq!(known["wires"].as_array().unwrap().len(), 3);
        assert_eq!(known["parameters"][0]["name"], "Rust Color");
        assert_eq!(known["objects"], json!(["Cube"]));
        let mut places: Vec<_> = (known["nodes"].as_array().unwrap().iter())
            .map(|node| node["place"].to_string())
            .collect();
        places.sort();
        places.dedup();
        assert_eq!(places.len(), 4, "no node is on another");

        // An instance with a value of its own.
        let given = json!({ "instance_of": "Rust", "name": "Red Rust" });
        call(&mut editor, "add_material", given).unwrap();
        let values = json!({ "material": "Red Rust", "values": { "Rust Color": [1, 0, 0] } });
        call(&mut editor, "change_material", values).unwrap();
        let known = call(
            &mut editor,
            "get_material",
            json!({ "material": "Red Rust" }),
        )
        .unwrap();
        assert_eq!(known["parameters"][0]["value"], json!([1.0, 0.0, 0.0]));
        assert_eq!(known["parameters"][0]["own"], true);
        let gone = json!({ "materials": ["Rust"] });
        let error = call(&mut editor, "delete_materials", gone).unwrap_err();
        assert!(error.contains("can't be deleted"), "{error}");

        // Objects name their material.
        let set = json!({ "changes": [{ "object": "Cube", "set": { "material": "Red Rust" } }] });
        call(&mut editor, "change_objects", set).unwrap();
        let cube = call(&mut editor, "get_objects", json!({ "objects": ["Cube"] })).unwrap();
        assert_eq!(cube[0]["material"], "Red Rust");
        for (object, material) in [("Cube", json!("Gold")), ("Lamp", json!("Rust"))] {
            let set = json!({ "changes": [{ "object": object, "set": { "material": material } }] });
            assert!(call(&mut editor, "change_objects", set).is_err());
        }
        let set = json!({ "changes": [{ "object": "Cube", "set": { "material": null } }] });
        call(&mut editor, "change_objects", set).unwrap();
        assert_eq!(editor.document.objects[1].material, None);
        call(&mut editor, "undo", json!({})).unwrap();
        assert!(editor.document.objects[1].material.is_some());
        let scene = call(&mut editor, "get_scene", json!({})).unwrap();
        assert_eq!(scene["materials"][1]["instance_of"], "Rust");
        assert_eq!(scene["materials"][1]["used_by"], 1);
    }

    #[test]
    fn a_wrong_step_changes_nothing() {
        let mut editor = editor();
        call(&mut editor, "add_material", json!({ "name": "A" })).unwrap();
        let before = editor.document.clone();
        for wrong in [
            json!({ "do": "add", "kind": "Magic" }),
            json!({ "do": "add", "kind": "Material" }),
            json!({ "do": "set", "node": 99, "setting": "value", "value": 1 }),
            json!({ "do": "set", "node": "material", "setting": "roughness", "value": "much" }),
            json!({ "do": "set", "node": "one", "setting": "value", "value": { "a": 1 } }),
            json!({ "do": "connect", "from": "one", "output": "x", "to": "material", "input": "normal" }),
            json!({ "do": "disconnect", "node": "material", "input": "normal" }),
            json!({ "do": "remove", "nodes": ["material"] }),
            json!({ "do": "move", "node": "one", "place": [1e9, 0] }),
            json!({ "do": "make_parameter", "node": "one", "name": " " }),
        ] {
            let one = json!({ "do": "add", "kind": "Constant", "as": "one" });
            let given = json!({ "material": "A", "steps": [one, wrong] });
            let error = call(&mut editor, "change_material_nodes", given).unwrap_err();
            assert!(error.contains("Step 2"), "{error}");
            assert!(editor.document == before);
        }
    }

    #[test]
    fn changes_of_the_person_are_not_applied_for_them() {
        let mut editor = editor();
        call(&mut editor, "add_material", json!({ "name": "A" })).unwrap();
        let id = editor.document.materials[0].id;
        let edit = Edit::Set(1, "metallic".into(), Setting::Number(1.0));
        editor.act_quietly(Act::Edit(id, edit)).unwrap();
        let rough =
            json!([{ "do": "set", "node": "material", "setting": "roughness", "value": 1 }]);
        let given = json!({ "material": "A", "steps": rough });
        let done = call(&mut editor, "change_material_nodes", given).unwrap();
        assert_eq!(done["applied"], false);
        let given = json!({ "material": "A", "steps": [{ "do": "discard" }] });
        let done = call(&mut editor, "change_material_nodes", given).unwrap();
        assert_eq!(done["applied"], true);
        assert!(editor.document.materials[0].draft() == Some(&Graph::default()));
    }

    #[test]
    fn images_come_in_from_files() {
        let folder = std::env::temp_dir().join(format!("maximus-images-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("old_brick_rough.png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 100, 50, 255]))
            .save(&file)
            .unwrap();
        let mut editor = editor();
        let added = call(&mut editor, "import_image", json!({ "file": file })).unwrap();
        assert_eq!(added["added"], "Old Brick Rough");
        assert_eq!(added["read_as"], "Linear");
        assert!(call(&mut editor, "import_image", json!({ "file": "a.txt" })).is_err());
        assert!(call(&mut editor, "import_image", json!({ "file": "/none.png" })).is_err());
        let given = json!({ "image": "Old Brick Rough", "name": "Bricks" });
        call(&mut editor, "rename_image", given).unwrap();
        let given = json!({ "image": "Bricks", "objects": ["Cube"] });
        let made = call(&mut editor, "add_material", given).unwrap();
        let known = json!({ "material": made["added"] });
        let known = call(&mut editor, "get_material", known).unwrap();
        assert_eq!(known["nodes"][1]["settings"]["image"], "Bricks");
        let gone = json!({ "images": ["Bricks"] });
        assert!(call(&mut editor, "delete_materials", gone).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn tools_for_objects_work_while_a_material_is_seen() {
        let mut editor = editor();
        call(&mut editor, "add_material", json!({ "name": "A" })).unwrap();
        let steps = json!([{ "do": "add", "kind": "Constant" }]);
        let given = json!({ "material": "A", "steps": steps });
        call(&mut editor, "change_material_nodes", given).unwrap();
        call(&mut editor, "show_material", json!({ "material": "A" })).unwrap();
        let id = editor.document.materials[0].id;
        editor.materials.nodes = vec![2];
        let camera = editor.camera.position;
        call(&mut editor, "move_camera", json!({ "object": "Cube" })).unwrap();
        assert!(editor.camera.position != camera);
        for object in ["Cube", "Ground"] {
            let given = json!({ "objects": [object] });
            call(&mut editor, "select_objects", given).unwrap();
            assert_eq!(editor.selected.len(), 1);
        }
        let count = editor.document.objects.len();
        let given = json!({ "objects": ["Cube"] });
        call(&mut editor, "delete_objects", given).unwrap();
        call(&mut editor, "undo", json!({})).unwrap();
        call(&mut editor, "redo", json!({})).unwrap();
        assert_eq!(editor.document.objects.len(), count - 1);
        // The person still sees the same nodes.
        assert_eq!(editor.materials.shown, Some(id));
        assert_eq!(graph_of(&editor, id).unwrap().nodes.len(), 2);
        assert_eq!(editor.materials.nodes, [2]);
        // An asset that was chosen stays, too.
        call(&mut editor, "show_material", json!({})).unwrap();
        editor.choose(crate::material_editor::Asset::Material(id));
        call(&mut editor, "move_camera", json!({ "object": "Ground" })).unwrap();
        assert!(editor.materials.asset.is_some());
        let given = json!({ "objects": ["Ground"] });
        call(&mut editor, "delete_objects", given).unwrap();
        assert_eq!(editor.document.objects.len(), count - 2);
        assert_eq!(editor.document.materials.len(), 1);
        call(&mut editor, "play", json!({ "action": "play" })).unwrap();
        assert!(editor.is_scene_seen());
    }
}
