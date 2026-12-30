//! What AI tools can do in the editor. mcp.rs passes their calls on.
//!
//! Everything that a person can do needs a tool too. Two tests see to that: one stops working when
//! there is a new `Command`, the other when an object or the world has a new property.
//! What a tool changes is one step to undo, and is written in the console.

use std::path::{Path, PathBuf};

use glam::{UVec2, Vec3};
use rmcp::model::{JsonObject, Tool as Listed, ToolAnnotations};
use schemars::{JsonSchema, Schema, SchemaGenerator, generate::SchemaSettings, json_schema};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    document::{Object, SHAPES, Shape, World},
    editor::{Command, Editor, Level, Play, View, with_ending},
    mcp::Answer,
    renderer::Frame,
    scene::Scene,
    scenes::SCENES,
    settings::Settings,
};

pub const INSTRUCTIONS: &str = "\
Maximus is a 3D game engine. These tools use its editor, which a person has open and may be using \
at the same time. Start with get_scene, and look at your work with take_picture.

Y is up, and distances are in meters. Rotations are in degrees, around x, y and z. Colors are \
linear red, green and blue from 0 to 1, so the middle gray of a picture is about 0.2. A cube, \
sphere or post with a scale of 1 is about 1 meter large, with its position in the middle. A plane \
faces up. Objects are called by their name.

Every call that changes the scene is one step to undo. Nothing is saved until save_scene. The \
examples can't be changed, only copies of them.";

/// The most objects that one call adds or changes.
const MOST: usize = 2000;
/// How many objects are listed at once.
const PAGE: usize = 200;

/// What a tool does, so that a client can ask before the risky ones.
#[derive(Clone, Copy, PartialEq)]
enum Effect {
    /// Changes nothing.
    Reads,
    /// Changes something that can be undone or chosen again.
    Changes,
    /// Can lose something for good.
    Replaces,
}

struct Tool {
    name: &'static str,
    title: &'static str,
    about: &'static str,
    effect: Effect,
    inputs: fn() -> Schema,
    run: fn(&mut Editor, JsonObject) -> Result<Outcome, String>,
}

/// What a call leads to.
pub enum Outcome {
    /// For the tool only.
    Tell(Value),
    /// For the tool, and as a sentence for the person.
    Done(String, Value),
    /// The picture still has to be drawn.
    Draw(Box<Order>),
}

/// A picture that was asked for.
pub struct Order {
    pub scene: Scene,
    pub frame: Frame,
    pub size: UVec2,
    pub samples: Option<u32>,
}

/// Reads what a tool was given, and passes it on.
macro_rules! tool {
    ($name:literal, $title:literal, $effect:ident, $inputs:ty, $run:expr, $about:literal) => {
        Tool {
            name: $name,
            title: $title,
            about: $about,
            effect: Effect::$effect,
            inputs: schema::<$inputs>,
            run: |editor, given| {
                let given: $inputs = read(given)?;
                let run: fn(&mut Editor, $inputs) -> Result<Outcome, String> = $run;
                run(editor, given)
            },
        }
    };
}

const TOOLS: &[Tool] = &[
    tool!(
        "get_scene",
        "Look at the scene",
        Reads,
        GetScene,
        get_scene,
        "Gives the open scene: its file, the world (sun, sky, fog), the camera, what is selected, \
         how it is drawn, and a list of objects with their shape and position. Long lists come in \
         parts."
    ),
    tool!(
        "get_objects",
        "Look at objects",
        Reads,
        Objects,
        get_objects,
        "Gives every property of some objects, and the size of the box around each."
    ),
    tool!(
        "get_messages",
        "Read the console",
        Reads,
        GetMessages,
        get_messages,
        "Gives the last messages of the editor's console, such as warnings and errors."
    ),
    tool!(
        "take_picture",
        "Take a picture",
        Reads,
        TakePicture,
        take_picture,
        "Draws the scene as a picture, from the editor's camera or from anywhere else, without \
         moving that camera. The editor stands still until it is done."
    ),
    tool!(
        "add_objects",
        "Add objects",
        Changes,
        AddObjects,
        add_objects,
        "Adds objects, with any of their properties. Without a position, an object goes on the \
         floor in the middle of the view, next to what is there. If a name is taken, the object \
         gets a number after it, so use the names in the answer."
    ),
    tool!(
        "change_objects",
        "Change objects",
        Changes,
        ChangeObjects,
        change_objects,
        "Changes properties of objects: moves, turns, scales, colors, renames, hides them and more. \
         What isn't named stays as it is. If anything is wrong, nothing is changed."
    ),
    tool!(
        "duplicate_objects",
        "Duplicate objects",
        Changes,
        DuplicateObjects,
        duplicate_objects,
        "Adds copies of objects, each moved from the one before it. Good for rows, fences and stairs."
    ),
    tool!(
        "delete_objects",
        "Delete objects",
        Changes,
        Objects,
        delete_objects,
        "Deletes objects. This can be undone."
    ),
    tool!(
        "change_world",
        "Change the sun and the sky",
        Changes,
        ChangeWorld,
        change_world,
        "Changes the sun, the sky, the fog and the exposure. What isn't named stays as it is."
    ),
    tool!(
        "select_object",
        "Select an object",
        Changes,
        SelectObject,
        select_object,
        "Selects an object in the editor, so that the person sees it, or selects nothing."
    ),
    tool!(
        "move_camera",
        "Move the camera",
        Changes,
        MoveCamera,
        move_camera,
        "Moves the camera of the editor, which the person looks through. Give one of: a position \
         with a target, a side, or an object to look at. With nothing, it looks at everything."
    ),
    tool!(
        "play",
        "Play the scene",
        Changes,
        PlayScene,
        play,
        "Plays, pauses, steps or stops the scene in the editor. While it plays, objects move and \
         can't be changed. Stopping puts everything back."
    ),
    tool!(
        "change_view_settings",
        "Change how the editor draws",
        Changes,
        ViewSettings,
        change_view_settings,
        "Changes how the editor draws the scene, and its grid and snapping. The person's choices \
         are remembered, so only change them when asked to."
    ),
    tool!(
        "undo",
        "Undo",
        Changes,
        Steps,
        |editor, steps| step_back(editor, steps, true),
        "Undoes the last changes to the scene, no matter if a tool or the person made them."
    ),
    tool!(
        "redo",
        "Redo",
        Changes,
        Steps,
        |editor, steps| step_back(editor, steps, false),
        "Does again what was undone."
    ),
    tool!(
        "list_scenes",
        "List scenes",
        Reads,
        Nothing,
        list_scenes,
        "Gives the folder that scenes are saved in and the scenes there, the last scenes that were \
         used, and the examples."
    ),
    tool!(
        "new_scene",
        "Make a new scene",
        Replaces,
        NewScene,
        new_scene,
        "Closes the open scene and starts a new one, with a floor, a cube and a lamp."
    ),
    tool!(
        "open_scene",
        "Open a scene",
        Replaces,
        OpenScene,
        open_scene,
        "Closes the open scene and opens another: a file, or an example. list_scenes has their names."
    ),
    tool!(
        "save_scene",
        "Save the scene",
        Replaces,
        SaveScene,
        save_scene,
        "Saves the scene in its file, or in another one in the folder that list_scenes gives."
    ),
];

/// All tools, as MCP describes them.
pub fn list() -> Vec<Listed> {
    let tools = TOOLS.iter().map(|tool| {
        let mut inputs = (tool.inputs)();
        inputs.remove("$schema");
        inputs.remove("title");
        let inputs = inputs.as_object().cloned().unwrap_or_default();
        let about = ToolAnnotations::with_title(tool.title)
            .read_only(tool.effect == Effect::Reads)
            .destructive(tool.effect == Effect::Replaces)
            .open_world(false);
        Listed::new(tool.name, tool.about, inputs).with_annotations(about)
    });
    tools.collect()
}

/// Runs a tool. `draw` makes the pictures.
pub fn run(
    editor: &mut Editor,
    name: &str,
    given: JsonObject,
    draw: impl FnOnce(Order) -> Result<Vec<u8>, String>,
) -> Result<Answer, String> {
    let tool = TOOLS.iter().find(|tool| tool.name == name);
    let tool = tool.ok_or_else(|| format!("unknown tool: {name}"))?;
    if editor.waiting.is_some() {
        return Err("The editor is asking the person about unsaved changes. Wait for them.".into());
    }
    // What the person did just before is a step of its own.
    editor.finish_frame(false);
    let outcome = (tool.run)(editor, given)?;
    editor.finish_frame(false);
    let (text, picture) = match outcome {
        Outcome::Tell(value) => (value.to_string(), None),
        Outcome::Done(what, value) => {
            editor.say(Level::Info, format!("AI tool: {what}"));
            let text = if value.is_null() {
                what
            } else {
                value.to_string()
            };
            (text, None)
        }
        Outcome::Draw(order) => {
            let UVec2 { x, y } = order.size;
            (format!("{x} x {y} pixels"), Some(draw(*order)?))
        }
    };
    Ok(Answer { text, picture })
}

fn read<T: DeserializeOwned>(given: JsonObject) -> Result<T, String> {
    serde_json::from_value(Value::Object(given)).map_err(|error| error.to_string())
}

fn schema<T: JsonSchema>() -> Schema {
    let settings = SchemaSettings::draft2020_12().with(|settings| {
        settings.inline_subschemas = true;
    });
    settings.into_generator().into_root_schema_for::<T>()
}

/// What a value looks like in a file. Going there directly would turn 0.6 into 0.6000000238.
fn shown(value: &impl Serialize) -> Value {
    let text = serde_json::to_string(value).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

/// A property of an object or the world.
struct Field {
    name: &'static str,
    kind: Kind,
    about: &'static str,
}

enum Kind {
    Text,
    Flag,
    Shape,
    Color,
    Number(f32, f32),
    /// This many numbers.
    Numbers(usize, f32, f32),
}

const fn field(name: &'static str, kind: Kind, about: &'static str) -> Field {
    Field { name, kind, about }
}

/// Every property of an object, with the limits that the inspector has.
const OBJECT: &[Field] = &[
    field("name", Kind::Text, "What it is called."),
    field("shape", Kind::Shape, "What it is."),
    field(
        "position",
        Kind::Numbers(3, -1e5, 1e5),
        "Where its middle is, in meters.",
    ),
    field(
        "rotation",
        Kind::Numbers(3, -3600.0, 3600.0),
        "Around x, y and z, in degrees.",
    ),
    field(
        "scale",
        Kind::Numbers(3, 0.001, 1e4),
        "How large it is along its own x, y and z.",
    ),
    field("hidden", Kind::Flag, "Isn't drawn, and lights nothing."),
    field(
        "color",
        Kind::Color,
        "Its color, or that of a lamp's light.",
    ),
    field(
        "roughness",
        Kind::Number(0.03, 1.0),
        "From 0.03 for polished to 1 for chalk.",
    ),
    field("metallic", Kind::Flag, "Is made of metal."),
    field(
        "glow",
        Kind::Number(0.0, 50.0),
        "How brightly it glows. Only a lamp lights other things.",
    ),
    field(
        "turning",
        Kind::Number(-360.0, 360.0),
        "While playing, degrees per second around the upright axis.",
    ),
    field(
        "tumbling",
        Kind::Number(-360.0, 360.0),
        "While playing, degrees per second end over end.",
    ),
    field(
        "circling",
        Kind::Number(-360.0, 360.0),
        "While playing, degrees per second along a circle around its position.",
    ),
    field(
        "circle",
        Kind::Numbers(2, 0.0, 50.0),
        "How far that circle reaches along x and z, in meters.",
    ),
    field(
        "circle_start",
        Kind::Number(0.0, 360.0),
        "Where on the circle it starts, in degrees.",
    ),
    field(
        "power",
        Kind::Number(0.0, 1000.0),
        "How strong a lamp is. 8 is usual.",
    ),
    field(
        "reach",
        Kind::Number(0.1, 200.0),
        "How far a lamp's light goes, in meters.",
    ),
];

const WORLD: &[Field] = &[
    field(
        "sun_height",
        Kind::Number(-10.0, 90.0),
        "How high the sun is, in degrees above the horizon.",
    ),
    field(
        "sun_direction",
        Kind::Number(0.0, 360.0),
        "Where the sun is around the horizon, in degrees: 0 is +z, 90 is +x.",
    ),
    field(
        "sun_strength",
        Kind::Number(0.0, 20.0),
        "How bright the sun is.",
    ),
    field("sun_color", Kind::Color, "The color of the sun."),
    field("zenith", Kind::Color, "The sky straight above."),
    field(
        "horizon",
        Kind::Color,
        "The sky at the horizon, and the fog.",
    ),
    field(
        "fog",
        Kind::Number(0.0, 0.5),
        "How thick the fog is. 0.005 is usual.",
    ),
    field(
        "exposure",
        Kind::Number(0.05, 10.0),
        "How bright the whole picture is.",
    ),
];

impl Kind {
    fn schema(&self) -> Value {
        match self {
            Self::Text => json!({ "type": "string" }),
            Self::Flag => json!({ "type": "boolean" }),
            Self::Shape => {
                let names: Vec<_> = SHAPES.iter().map(|(_, shape)| shown(shape)).collect();
                json!({ "type": "string", "enum": names })
            }
            Self::Color => Self::Numbers(3, 0.0, 1.0).schema(),
            Self::Number(low, high) => {
                json!({ "type": "number", "minimum": shown(low), "maximum": shown(high) })
            }
            Self::Numbers(count, low, high) => json!({
                "type": "array",
                "items": Self::Number(*low, *high).schema(),
                "minItems": count,
                "maxItems": count,
            }),
        }
    }

    /// Says what the value should be, if it is something else.
    fn check(&self, value: &Value) -> Result<(), String> {
        let within = |value: &Value, low: f32, high: f32| {
            let number = value.as_f64().map(|number| number as f32);
            number.is_some_and(|number| (low..=high).contains(&number))
        };
        let (fits, wanted) = match self {
            Self::Text => {
                let filled = value.as_str().is_some_and(|text| !text.trim().is_empty());
                (filled, "some text".into())
            }
            Self::Flag => (value.is_boolean(), "true or false".into()),
            Self::Shape => {
                let names = SHAPES.map(|(name, _)| name.to_lowercase());
                let known = value
                    .as_str()
                    .is_some_and(|name| names.iter().any(|n| n == name));
                (known, format!("one of {}", names.join(", ")))
            }
            Self::Color => return Self::Numbers(3, 0.0, 1.0).check(value),
            Self::Number(low, high) => (
                within(value, *low, *high),
                format!("a number from {low} to {high}"),
            ),
            Self::Numbers(count, low, high) => {
                let list = value.as_array().filter(|list| list.len() == *count);
                let fits = list.is_some_and(|list| list.iter().all(|v| within(v, *low, *high)));
                (fits, format!("{count} numbers from {low} to {high}"))
            }
        };
        if fits { Ok(()) } else { Err(wanted) }
    }
}

fn properties(fields: &[Field]) -> Value {
    let properties = fields.iter().map(|field| {
        let mut schema = field.kind.schema();
        schema["description"] = field.about.into();
        (field.name.to_string(), schema)
    });
    Value::Object(properties.collect())
}

fn object_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": "object", "properties": properties(OBJECT), "additionalProperties": false })
}

fn new_object_schema(generator: &mut SchemaGenerator) -> Schema {
    let mut schema = object_schema(generator);
    schema.insert("required".into(), json!(["shape"]));
    schema
}

fn world_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": "object", "properties": properties(WORLD), "additionalProperties": false })
}

/// Returns `old` with some properties changed.
fn changed<T: Serialize + DeserializeOwned>(
    old: &T,
    fields: &[Field],
    changes: &JsonObject,
) -> Result<T, String> {
    let mut value = shown(old);
    for (name, new) in changes {
        let field = fields
            .iter()
            .find(|field| field.name == name)
            .ok_or_else(|| {
                let known: Vec<_> = fields.iter().map(|field| field.name).collect();
                format!("there is no property {name:?}, only {}", known.join(", "))
            })?;
        let wrong = |wanted| format!("{name} should be {wanted}, not {new}");
        field.kind.check(new).map_err(wrong)?;
        value[name] = new.clone();
    }
    serde_json::from_value(value).map_err(|error| error.to_string())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Nothing {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetScene {
    /// Only objects with this in their name.
    search: Option<String>,
    /// How many of them to leave out at the start, to get the next part of a long list.
    #[serde(default)]
    skip: usize,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Objects {
    /// The names of the objects.
    objects: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetMessages {
    /// How many, counted from the last. 30 if left out.
    count: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TakePicture {
    /// In pixels, from 64 to 1920. 960 if left out.
    width: Option<u32>,
    /// In pixels, from 64 to 1080. 540 if left out.
    height: Option<u32>,
    /// Where to look from. Needs a target.
    position: Option<[f32; 3]>,
    /// The point in the middle of the picture. Needs a position.
    target: Option<[f32; 3]>,
    /// How many seconds the scene has played, to see things move. The editor's time if left out.
    time: Option<f32>,
    /// Follows this many paths of light for each pixel, from 1 to 256, which shows light that
    /// bounces. 64 gives a good idea. Slow, and only possible on some graphics cards.
    path_traced_samples: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddObjects {
    #[schemars(schema_with = "new_objects_schema")]
    objects: Vec<JsonObject>,
}

fn new_objects_schema(generator: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": "array", "items": new_object_schema(generator), "maxItems": MOST })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ChangeObjects {
    changes: Vec<ObjectChange>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ObjectChange {
    /// The name of the object.
    object: String,
    /// The properties to change.
    #[schemars(schema_with = "object_schema")]
    set: JsonObject,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DuplicateObjects {
    /// The names of the objects.
    objects: Vec<String>,
    /// How far each copy is moved from the one before, in meters. One meter along x if left out.
    offset: Option<[f32; 3]>,
    /// How many copies of each. One if left out.
    copies: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ChangeWorld {
    #[schemars(schema_with = "world_schema")]
    set: JsonObject,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SelectObject {
    /// Its name. Selects nothing if left out.
    object: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MoveCamera {
    /// Where to look from. Needs a target.
    position: Option<[f32; 3]>,
    /// The point to look at. Needs a position.
    target: Option<[f32; 3]>,
    /// Looks at the same place from this side.
    side: Option<Side>,
    /// The name of an object to look at, from as far away as it needs.
    object: Option<String>,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Side {
    Perspective,
    Front,
    Right,
    Top,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PlayScene {
    action: PlayAction,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum PlayAction {
    /// Starts, or goes on after a pause.
    Play,
    Pause,
    /// Goes on by a sixtieth of a second, then pauses.
    Step,
    Stop,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ViewSettings {
    /// A preset (low, medium, high, ultra), or techniques such as high-sky or none+sun+scale50.
    quality: Option<String>,
    /// Follows light as it bounces, instead of drawing in real time.
    path_traced: Option<bool>,
    /// Lines on the floor.
    grid: Option<bool>,
    /// Whether dragging an object moves it in steps.
    snapping: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Steps {
    /// How many. One if left out.
    steps: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NewScene {
    /// Loses unsaved changes to the open scene for good. Ask the person first.
    #[serde(default)]
    discard_changes: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OpenScene {
    /// The name of a file in the folder of scenes, or the whole path of one that was used before.
    file: Option<String>,
    /// The name of an example, instead of a file.
    example: Option<String>,
    /// Opens a copy of the example, which can be changed.
    #[serde(default)]
    edit_copy: bool,
    /// Loses unsaved changes to the open scene for good. Ask the person first.
    #[serde(default)]
    discard_changes: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SaveScene {
    /// The name of a file in the folder of scenes. Without it, the scene's own file.
    file: Option<String>,
    /// Replaces another scene that has this name already. Ask the person first.
    #[serde(default)]
    replace: bool,
}

/// Why nothing can be changed now.
fn needs_editing(editor: &Editor) -> Result<(), String> {
    needs_scene(editor)?;
    if editor.example.is_some() {
        Err("An example can't be changed. Open a copy: open_scene with edit_copy.".into())
    } else if editor.play != Play::Stopped {
        Err("The scene is playing. Stop it first: play with the action stop.".into())
    } else {
        Ok(())
    }
}

fn needs_scene(editor: &Editor) -> Result<(), String> {
    if editor.show_start {
        return Err("No scene is open. Use new_scene or open_scene.".into());
    }
    Ok(())
}

fn may_close(editor: &Editor, discard: bool) -> Result<(), String> {
    if editor.is_unsaved() && !discard {
        return Err(
            "The open scene has unsaved changes. Save it, or ask the person if they can be \
                    lost and use discard_changes."
                .into(),
        );
    }
    Ok(())
}

/// The place of an object in the list.
fn find(editor: &Editor, name: &str) -> Result<usize, String> {
    let objects = editor.document.objects.iter().enumerate();
    let mut found = objects.filter(|(_, object)| object.name == name);
    match (found.next(), found.next()) {
        (Some((index, _)), None) => Ok(index),
        (Some(_), Some(_)) => Err(format!(
            "Several objects are called {name:?}. The person has to rename one of them."
        )),
        (None, _) => Err(format!("No object is called {name:?}.")),
    }
}

fn find_all(editor: &Editor, names: &[String]) -> Result<Vec<usize>, String> {
    let mut places = Vec::new();
    for name in names {
        let place = find(editor, name)?;
        if !places.contains(&place) {
            places.push(place);
        }
    }
    if places.is_empty() {
        return Err("Name at least one object.".into());
    }
    Ok(places)
}

/// A few names, for a sentence.
fn named(names: &[String]) -> String {
    match names {
        [name] => name.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, ..] => format!("{first} and {} others", names.len() - 1),
        [] => "nothing".into(),
    }
}

fn point(numbers: [f32; 3]) -> Result<Vec3, String> {
    let point = Vec3::from_array(numbers);
    if !point.is_finite() || point.abs().max_element() > 1e5 {
        return Err("A place can be at most 100000 meters away.".into());
    }
    Ok(point)
}

/// Both ends of a view, if there is one.
fn view_from(
    position: Option<[f32; 3]>,
    target: Option<[f32; 3]>,
) -> Result<Option<(Vec3, Vec3)>, String> {
    let (position, target) = match (position, target) {
        (None, None) => return Ok(None),
        (Some(position), Some(target)) => (point(position)?, point(target)?),
        _ => return Err("A position needs a target, and a target needs a position.".into()),
    };
    if position.distance(target) < 0.01 {
        return Err("The position and the target are the same place.".into());
    }
    Ok(Some((position, target)))
}

fn get_scene(editor: &mut Editor, given: GetScene) -> Result<Outcome, String> {
    let play = match editor.play {
        Play::Stopped => "stopped",
        Play::Playing => "playing",
        Play::Paused => "paused",
    };
    let editable = needs_editing(editor);
    if editor.show_start {
        return Ok(Outcome::Tell(
            json!({ "open": false, "note": editable.err() }),
        ));
    }
    let mut answer = json!({
        "name": editor.name(),
        "file": editor.path(),
        "unsaved_changes": editor.is_unsaved(),
        "can_be_changed": editable.is_ok(),
        "play": play,
        "time": shown(&editor.time),
        "camera": {
            "position": shown(&editor.camera.position),
            "target": shown(&editor.looks_at()),
        },
        "drawn": {
            "quality": editor.settings.preset().map_or_else(|| editor.settings.to_string(), String::from),
            "path_traced": editor.is_path_tracing(),
            "can_path_trace": editor.can_path_trace,
            "grid": editor.show_grid,
            "snapping": editor.snapping,
        },
    });
    if let Err(note) = editable {
        answer["note"] = note.into();
    }
    // An example is written in code, and has no such lists.
    if editor.example.is_none() {
        let search = given.search.unwrap_or_default().to_lowercase();
        let objects = editor.document.objects.iter();
        let found: Vec<_> = objects
            .filter(|object| object.name.to_lowercase().contains(&search))
            .collect();
        let listed = found.iter().skip(given.skip).take(PAGE).map(|object| {
            let mut value = json!({
                "name": object.name,
                "shape": object.shape,
                "position": shown(&object.position),
            });
            if object.hidden {
                value["hidden"] = true.into();
            }
            value
        });
        let listed: Vec<_> = listed.collect();
        let end = given.skip + listed.len();
        answer["world"] = shown(&editor.document.world);
        answer["selected"] = json!(editor.selected_object().map(|object| &object.name));
        answer["object_count"] = found.len().into();
        answer["objects"] = listed.into();
        if end < found.len() {
            answer["more"] = format!("Use skip {end} for the next ones.").into();
        }
    }
    Ok(Outcome::Tell(answer))
}

fn get_objects(editor: &mut Editor, given: Objects) -> Result<Outcome, String> {
    needs_scene(editor)?;
    let places = find_all(editor, &given.objects)?;
    let objects = places.into_iter().map(|place| {
        let object = &editor.document.objects[place];
        let mut value = shown(object);
        let [low, high] = box_around(editor, object);
        value["box"] = json!({ "low": shown(&low), "high": shown(&high) });
        value
    });
    Ok(Outcome::Tell(objects.collect()))
}

/// The lowest and highest x, y and z that an object reaches, before it moves.
fn box_around(editor: &Editor, object: &Object) -> [Vec3; 2] {
    let transform = object.transform();
    let points = editor.library.outer_points(object.shape).iter();
    let start = [Vec3::INFINITY, Vec3::NEG_INFINITY];
    points.fold(start, |[low, high], point| {
        let point = transform.transform_point3(*point);
        [low.min(point), high.max(point)]
    })
}

fn get_messages(editor: &mut Editor, given: GetMessages) -> Result<Outcome, String> {
    let count = given.count.unwrap_or(30);
    let first = editor.messages.len().saturating_sub(count);
    let messages = editor.messages[first..].iter().map(|message| {
        let level = match message.level {
            Level::Info => "info",
            Level::Warning => "warning",
            Level::Error => "error",
        };
        json!({ "level": level, "text": message.text, "seconds": message.time })
    });
    Ok(Outcome::Tell(messages.collect()))
}

fn take_picture(editor: &mut Editor, given: TakePicture) -> Result<Outcome, String> {
    needs_scene(editor)?;
    let size = UVec2::new(given.width.unwrap_or(960), given.height.unwrap_or(540));
    if size.cmplt(UVec2::splat(64)).any() || size.x > 1920 || size.y > 1080 {
        return Err("A picture can have from 64 x 64 to 1920 x 1080 pixels.".into());
    }
    let samples = given.path_traced_samples;
    if samples.is_some_and(|samples| !(1..=256).contains(&samples)) {
        return Err("path_traced_samples should be from 1 to 256.".into());
    }
    if samples.is_some() && !editor.can_path_trace {
        return Err(
            "This computer can't trace paths of light. Leave path_traced_samples out.".into(),
        );
    }
    let time = given.time.unwrap_or(editor.time);
    if !(0.0..=1e5).contains(&time) {
        return Err("The time should be from 0 to 100000 seconds.".into());
    }
    let camera = match view_from(given.position, given.target)? {
        Some((position, target)) => crate::camera::Camera::new(position, target),
        None => editor.camera,
    };
    let mut settings = editor.settings;
    settings.scale = 100;
    Ok(Outcome::Draw(Box::new(Order {
        scene: editor.scene(),
        frame: Frame {
            camera,
            time,
            settings,
            grid: false,
        },
        size,
        samples,
    })))
}

fn add_objects(editor: &mut Editor, given: AddObjects) -> Result<Outcome, String> {
    needs_editing(editor)?;
    if given.objects.is_empty() || given.objects.len() > MOST {
        return Err(format!("One call adds from 1 to {MOST} objects."));
    }
    // All of them are read before the first is added, so that a mistake changes nothing.
    let mut objects = Vec::new();
    for (number, properties) in given.objects.iter().enumerate() {
        let object = new_object(properties);
        objects.push(object.map_err(|error| format!("Object {}: {error}", number + 1))?);
    }
    let mut names = Vec::new();
    for (mut object, properties) in objects.into_iter().zip(&given.objects) {
        if !properties.contains_key("position") {
            object.position = editor.free_place(object.shape, None);
            if object.shape != Shape::Lamp {
                let [low, _] = editor.library.corners(object.shape);
                object.position.y = (-low.y * object.scale.y).max(0.0);
            }
        }
        editor.add(object);
        names.extend(editor.selected_object().map(|object| object.name.clone()));
    }
    Ok(Outcome::Done(
        format!("Added {}", named(&names)),
        json!({ "added": names }),
    ))
}

fn new_object(properties: &JsonObject) -> Result<Object, String> {
    let shape = properties.get("shape").ok_or("it needs a shape")?;
    let only_shape = JsonObject::from_iter([("shape".to_string(), shape.clone())]);
    let shape = changed(&Object::default(), OBJECT, &only_shape)?.shape;
    changed(&Object::new(shape), OBJECT, properties)
}

fn change_objects(editor: &mut Editor, given: ChangeObjects) -> Result<Outcome, String> {
    needs_editing(editor)?;
    if given.changes.is_empty() || given.changes.len() > MOST {
        return Err(format!("One call changes from 1 to {MOST} objects."));
    }
    let mut document = editor.document.clone();
    let mut names = Vec::new();
    for change in &given.changes {
        let place = find(editor, &change.object)?;
        let object = changed(&document.objects[place], OBJECT, &change.set)
            .map_err(|error| format!("{}: {error}", change.object))?;
        if change.set.contains_key("name") {
            let mut others = document.objects.iter().enumerate();
            if others.any(|(index, other)| index != place && other.name == object.name) {
                return Err(format!(
                    "Another object is called {:?} already.",
                    object.name
                ));
            }
        }
        if !names.contains(&change.object) {
            names.push(change.object.clone());
        }
        document.objects[place] = object;
    }
    editor.document = document;
    Ok(Outcome::Done(
        format!("Changed {}", named(&names)),
        Value::Null,
    ))
}

fn duplicate_objects(editor: &mut Editor, given: DuplicateObjects) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let places = find_all(editor, &given.objects)?;
    let copies = given.copies.unwrap_or(1);
    let count = places.len().saturating_mul(copies);
    if count == 0 || count > MOST {
        return Err(format!("One call adds from 1 to {MOST} copies."));
    }
    let offset = point(given.offset.unwrap_or([1.0, 0.0, 0.0]))?;
    let mut added = Vec::new();
    for place in places {
        for number in 1..=copies {
            let mut object = editor.document.objects[place].clone();
            object.position += offset * number as f32;
            point(object.position.to_array())?;
            added.push(object);
        }
    }
    let mut names = Vec::new();
    for object in added {
        editor.add(object);
        names.extend(editor.selected_object().map(|object| object.name.clone()));
    }
    Ok(Outcome::Done(
        format!("Added {}", named(&names)),
        json!({ "added": names }),
    ))
}

fn delete_objects(editor: &mut Editor, given: Objects) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let mut places = find_all(editor, &given.objects)?;
    let selected = editor.selected_object().map(|object| object.name.clone());
    let names: Vec<_> = places
        .iter()
        .map(|&place| editor.document.objects[place].name.clone())
        .collect();
    places.sort_unstable();
    for place in places.into_iter().rev() {
        editor.selected = Some(place);
        editor.run_for_tool(Command::Delete);
    }
    // What the person selected may have another place now.
    let mut objects = editor.document.objects.iter();
    editor.selected = selected.and_then(|name| objects.position(|object| object.name == name));
    Ok(Outcome::Done(
        format!("Deleted {}", named(&names)),
        Value::Null,
    ))
}

fn change_world(editor: &mut Editor, given: ChangeWorld) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let world: World = changed(&editor.document.world, WORLD, &given.set)?;
    editor.document.world = world;
    Ok(Outcome::Done("Changed the world".into(), Value::Null))
}

fn select_object(editor: &mut Editor, given: SelectObject) -> Result<Outcome, String> {
    needs_scene(editor)?;
    let place = given.object.map(|name| find(editor, &name)).transpose()?;
    editor.run_for_tool(Command::Select(place));
    Ok(Outcome::Tell("Done".into()))
}

fn move_camera(editor: &mut Editor, given: MoveCamera) -> Result<Outcome, String> {
    needs_scene(editor)?;
    let view = view_from(given.position, given.target)?;
    match (view, given.side, given.object) {
        (Some((position, target)), None, None) => editor.look_from(position, target),
        (None, Some(side), None) => editor.run_for_tool(Command::Look(match side {
            Side::Perspective => View::Perspective,
            Side::Front => View::Front,
            Side::Right => View::Right,
            Side::Top => View::Top,
        })),
        (None, None, object) => {
            let place = object.map(|name| find(editor, &name)).transpose()?;
            let selected = std::mem::replace(&mut editor.selected, place);
            editor.run_for_tool(Command::Focus);
            editor.selected = selected;
        }
        _ => return Err("Give only one of: position with target, side, object.".into()),
    }
    let camera = json!({
        "position": shown(&editor.camera.position),
        "target": shown(&editor.looks_at()),
    });
    Ok(Outcome::Tell(camera))
}

fn play(editor: &mut Editor, given: PlayScene) -> Result<Outcome, String> {
    needs_scene(editor)?;
    let (command, what) = match given.action {
        PlayAction::Play => (Command::Play, "Playing"),
        PlayAction::Stop => (Command::Stop, "Stopped"),
        _ if editor.play == Play::Stopped => return Err("The scene isn't playing.".into()),
        PlayAction::Step => (Command::Step, "Went on by one frame"),
        PlayAction::Pause if editor.play == Play::Paused => {
            return Ok(Outcome::Tell("It is paused already.".into()));
        }
        PlayAction::Pause => (Command::Pause, "Paused"),
    };
    // A person who plays in the full window keeps it.
    if editor.full_window && matches!(command, Command::Play) {
        editor.play = Play::Playing;
    } else {
        editor.run_for_tool(command);
    }
    Ok(Outcome::Done(what.into(), Value::Null))
}

fn change_view_settings(editor: &mut Editor, given: ViewSettings) -> Result<Outcome, String> {
    let settings = given.quality.as_deref().map(Settings::parse).transpose()?;
    if given.path_traced == Some(true) && !editor.can_path_trace {
        return Err("This computer can't trace paths of light.".into());
    }
    editor.settings = settings.unwrap_or(editor.settings);
    editor.path_tracing = given.path_traced.unwrap_or(editor.path_tracing);
    editor.show_grid = given.grid.unwrap_or(editor.show_grid);
    editor.snapping = given.snapping.unwrap_or(editor.snapping);
    Ok(Outcome::Done(
        "Changed how the scene is drawn".into(),
        Value::Null,
    ))
}

fn step_back(editor: &mut Editor, given: Steps, back: bool) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let mut done = 0;
    while done < given.steps.unwrap_or(1) {
        let (possible, command) = match back {
            true => (editor.can_undo(), Command::Undo),
            false => (editor.can_redo(), Command::Redo),
        };
        if !possible {
            break;
        }
        editor.run_for_tool(command);
        done += 1;
    }
    let word = if back { "undo" } else { "redo" };
    if done == 0 {
        return Err(format!("There is nothing to {word}."));
    }
    let steps = if done == 1 { "step" } else { "steps" };
    Ok(Outcome::Done(
        format!("{done} {steps} to {word} done"),
        Value::Null,
    ))
}

/// Where tools can open and save scenes: next to the open one, or else next to the last one.
fn folder(editor: &Editor) -> Result<PathBuf, String> {
    let known = editor
        .path()
        .or(editor.preferences.recent.first().map(PathBuf::as_path));
    if let Some(folder) = known.and_then(Path::parent) {
        // The file can come from the command line, without a folder.
        return std::path::absolute(folder.join(".")).map_err(|error| error.to_string());
    }
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = std::env::var_os(home).filter(|home| !home.is_empty());
    let home =
        home.ok_or("There is no folder to save scenes in. The person has to save it first.")?;
    Ok(PathBuf::from(home).join("Documents").join("Maximus"))
}

/// The file that a tool means, if it may use it.
fn file_in(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let mut parts = Path::new(name).components();
    let only_a_name = matches!(
        (parts.next(), parts.next()),
        (Some(std::path::Component::Normal(_)), None)
    );
    // On Windows, a colon and what follows it would be a hidden part of another file.
    if !only_a_name || name.contains(['/', '\\', ':']) {
        let folder = folder.display();
        return Err(format!(
            "Give only the name of a file, without its folder. It is in {folder}."
        ));
    }
    let path = with_ending(&folder.join(name));
    // Else it could be anywhere.
    if path.is_symlink() {
        return Err(format!(
            "{name} is a link to another place, which tools can't use."
        ));
    }
    Ok(path)
}

fn list_scenes(editor: &mut Editor, _: Nothing) -> Result<Outcome, String> {
    let folder = folder(editor)?;
    let files = std::fs::read_dir(&folder).into_iter().flatten().flatten();
    let mut files: Vec<_> = files
        .map(|file| file.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|end| end.eq_ignore_ascii_case("json"))
        })
        .filter_map(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
        .collect();
    files.sort();
    files.truncate(PAGE);
    let recent = editor
        .preferences
        .recent
        .iter()
        .filter(|path| path.exists());
    let examples = SCENES.map(|(name, about, _)| json!({ "name": name, "about": about }));
    Ok(Outcome::Tell(json!({
        "folder": folder,
        "files": files,
        "recent": recent.collect::<Vec<_>>(),
        "examples": examples,
    })))
}

fn new_scene(editor: &mut Editor, given: NewScene) -> Result<Outcome, String> {
    may_close(editor, given.discard_changes)?;
    editor.run_for_tool(Command::New);
    Ok(Outcome::Done("Made a new scene".into(), Value::Null))
}

fn open_scene(editor: &mut Editor, given: OpenScene) -> Result<Outcome, String> {
    match (given.file, given.example) {
        (Some(file), None) => {
            if given.edit_copy {
                return Err("edit_copy is only for examples.".into());
            }
            let known = editor.preferences.recent.iter();
            let path = match known.into_iter().find(|path| **path == Path::new(&file)) {
                Some(path) => path.clone(),
                None => file_in(&folder(editor)?, &file)?,
            };
            may_close(editor, given.discard_changes)?;
            editor.open_file(&path)?;
        }
        (None, Some(example)) => {
            let mut names = SCENES.iter().map(|(name, ..)| *name);
            let name = names.find(|name| *name == example).ok_or_else(|| {
                let names = SCENES.map(|(name, ..)| name).join(", ");
                format!("There is no example {example:?}, only {names}.")
            })?;
            may_close(editor, given.discard_changes)?;
            editor.run_for_tool(Command::OpenExample(name));
            if given.edit_copy {
                editor.run_for_tool(Command::EditCopy);
            }
        }
        _ => return Err("Give either a file or an example.".into()),
    }
    Ok(Outcome::Done(
        format!("Opened {}", editor.name()),
        Value::Null,
    ))
}

fn save_scene(editor: &mut Editor, given: SaveScene) -> Result<Outcome, String> {
    needs_scene(editor)?;
    if editor.example.is_some() {
        return Err("An example can't be saved. Open a copy: open_scene with edit_copy.".into());
    }
    let path = match given.file {
        Some(name) => {
            let folder = folder(editor)?;
            let path = file_in(&folder, &name)?;
            let own = editor
                .path()
                .is_some_and(|own| std::path::absolute(own).is_ok_and(|own| own == path));
            if path.exists() && !own && !given.replace {
                return Err(format!(
                    "{name} exists already. Choose another name, or ask the person if it can be \
                     replaced and use replace."
                ));
            }
            std::fs::create_dir_all(&folder)
                .map_err(|error| format!("Could not make {}: {error}", folder.display()))?;
            path
        }
        None => {
            let own = editor.path().map(Path::to_owned);
            own.ok_or("The scene has no file yet. Give it a name with file.")?
        }
    };
    editor.save_file(path.clone())?;
    let what = format!("Saved the scene {}", editor.name());
    Ok(Outcome::Done(what, json!({ "saved": path })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(editor: &mut Editor, tool: &str, given: Value) -> Result<Value, String> {
        let given = given.as_object().cloned().unwrap();
        let answer = run(editor, tool, given, |order| Ok(vec![order.size.x as u8]))?;
        Ok(serde_json::from_str(&answer.text).unwrap_or(Value::String(answer.text)))
    }

    fn editor() -> Editor {
        Editor::new(None, None)
    }

    /// Writes down which tool does what a command does. A command without a tool doesn't compile.
    macro_rules! commands {
        ($($pattern:pat => $tool:literal,)*) => {
            fn tool_for(command: &Command) -> &'static str {
                match command { $($pattern => $tool,)* }
            }
            const NAMED: &[&str] = &[$($tool),*];
        };
    }

    // An empty name is for what only makes sense for a person at the window.
    commands! {
        Command::New => "new_scene",
        Command::Open | Command::OpenFile(_) | Command::OpenExample(_) => "open_scene",
        Command::EditCopy => "open_scene",
        Command::Save | Command::SaveAs => "save_scene",
        Command::Undo => "undo",
        Command::Redo => "redo",
        Command::Add(..) => "add_objects",
        Command::Duplicate => "duplicate_objects",
        Command::Delete => "delete_objects",
        Command::Rename | Command::ToggleHidden(_) | Command::ShowAll => "change_objects",
        Command::Select(_) => "select_object",
        Command::Focus | Command::Look(_) => "move_camera",
        Command::Play | Command::Pause | Command::Step | Command::Stop => "play",
        Command::ShowStart | Command::PlayFullWindow | Command::ShowSettings(_) => "",
        Command::Quit | Command::ToggleFullscreen => "",
    }

    #[test]
    fn every_command_has_a_tool() {
        for name in NAMED.iter().filter(|name| !name.is_empty()) {
            assert!(TOOLS.iter().any(|tool| tool.name == *name), "{name}");
        }
        assert_eq!(tool_for(&Command::Undo), "undo");
    }

    #[test]
    fn every_property_is_described() {
        let names = |fields: &[Field]| {
            let mut names: Vec<_> = fields.iter().map(|field| field.name.to_string()).collect();
            names.sort();
            names
        };
        let known = |value: Value| {
            let mut names: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
            names.sort();
            names
        };
        assert_eq!(names(OBJECT), known(shown(&Object::default())));
        assert_eq!(names(WORLD), known(shown(&World::default())));
    }

    #[test]
    fn what_the_editor_makes_is_within_the_limits() {
        let objects = SHAPES.map(|(_, shape)| Object::new(shape));
        for object in objects
            .iter()
            .chain(&Editor::new(None, None).document.objects)
        {
            let all = shown(object).as_object().cloned().unwrap();
            assert_eq!(&changed(object, OBJECT, &all).unwrap(), object);
        }
        let world = World::default();
        let all = shown(&world).as_object().cloned().unwrap();
        assert_eq!(changed(&world, WORLD, &all).unwrap(), world);
    }

    #[test]
    fn tools_are_described_for_mcp() {
        let tools = list();
        for tool in &tools {
            let inputs = Value::Object((*tool.input_schema).clone());
            assert_eq!(inputs["type"], "object", "{}", tool.name);
            assert!(!inputs.to_string().contains("$ref"), "{}", tool.name);
        }
        let mut names: Vec<_> = tools.iter().map(|tool| &tool.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), TOOLS.len());
    }

    #[test]
    fn a_call_is_one_step_to_undo() {
        let mut editor = editor();
        // Something the person just did, in the same frame.
        editor.document.objects[1].position.x = 3.0;
        let before = editor.document.clone();
        let objects = json!({ "objects": [
            { "shape": "tree", "name": "Oak", "position": [1, 0, 2] },
            { "shape": "cube", "scale": [1, 4, 1] },
        ]});
        let added = call(&mut editor, "add_objects", objects).unwrap();
        assert_eq!(added["added"], json!(["Oak", "Cube.001"]));
        let cube = editor.document.objects.last().unwrap();
        assert!(
            (cube.position.y - 2.0).abs() < 1e-3,
            "it stands on the floor"
        );
        call(&mut editor, "undo", json!({})).unwrap();
        assert_eq!(editor.document, before);
        assert!(editor.can_undo());
        call(&mut editor, "redo", json!({})).unwrap();
        assert_eq!(editor.document.objects.len(), before.objects.len() + 2);
        assert!(call(&mut editor, "redo", json!({})).is_err());
    }

    #[test]
    fn a_mistake_changes_nothing() {
        let mut editor = editor();
        let before = editor.document.clone();
        for (tool, given) in [
            (
                "add_objects",
                json!({ "objects": [{ "shape": "cube" }, { "shape": "horse" }] }),
            ),
            (
                "add_objects",
                json!({ "objects": [{ "shape": "cube", "colour": [1, 0, 0] }] }),
            ),
            (
                "add_objects",
                json!({ "objects": [{ "name": "No shape" }] }),
            ),
            (
                "change_objects",
                json!({ "changes": [
                    { "object": "Cube", "set": { "glow": 2 } },
                    { "object": "Cube", "set": { "scale": [1, 0, 1] } },
                ]}),
            ),
            (
                "change_objects",
                json!({ "changes": [{ "object": "Cube", "set": { "name": "Lamp" } }] }),
            ),
            (
                "change_objects",
                json!({ "changes": [{ "object": "Cube", "set": { "position": [1e39, 0, 0] } }] }),
            ),
            ("delete_objects", json!({ "objects": ["Cube", "Nobody"] })),
            (
                "duplicate_objects",
                json!({ "objects": ["Cube"], "copies": 1000000 }),
            ),
            ("change_world", json!({ "set": { "fog": 7 } })),
            ("change_world", json!({ "fog": 0.1 })),
            (
                "move_camera",
                json!({ "position": [1, 1, 1], "target": [1, 1, 1] }),
            ),
            ("move_camera", json!({ "position": [1, 1, 1] })),
        ] {
            assert!(call(&mut editor, tool, given.clone()).is_err(), "{given}");
            assert!(editor.document == before && !editor.can_undo(), "{given}");
        }
    }

    #[test]
    fn deleting_keeps_what_is_selected() {
        let mut editor = editor();
        editor.selected = Some(2);
        call(
            &mut editor,
            "delete_objects",
            json!({ "objects": ["Ground", "Cube"] }),
        )
        .unwrap();
        assert_eq!(editor.selected_object().unwrap().name, "Lamp");
        call(
            &mut editor,
            "delete_objects",
            json!({ "objects": ["Lamp"] }),
        )
        .unwrap();
        assert!(editor.selected.is_none() && editor.document.objects.is_empty());
    }

    #[test]
    fn copies_stand_in_a_row() {
        let mut editor = editor();
        let given = json!({ "objects": ["Cube"], "copies": 3, "offset": [0, 0, 2] });
        call(&mut editor, "duplicate_objects", given).unwrap();
        let places = editor.document.objects.iter().rev().take(3);
        let places: Vec<_> = places.map(|object| object.position.z).collect();
        assert_eq!(places, [6.0, 4.0, 2.0]);
    }

    #[test]
    fn nothing_changes_while_playing_or_in_an_example() {
        let mut editor = editor();
        let add = json!({ "objects": [{ "shape": "cube" }] });
        call(&mut editor, "play", json!({ "action": "play" })).unwrap();
        assert!(call(&mut editor, "add_objects", add.clone()).is_err());
        call(&mut editor, "play", json!({ "action": "stop" })).unwrap();
        assert!(call(&mut editor, "play", json!({ "action": "step" })).is_err());
        call(&mut editor, "open_scene", json!({ "example": "indoor" })).unwrap();
        assert!(call(&mut editor, "add_objects", add.clone()).is_err());
        assert_eq!(
            call(&mut editor, "get_scene", json!({})).unwrap()["can_be_changed"],
            false
        );
        let copy = json!({ "example": "indoor", "edit_copy": true });
        call(&mut editor, "open_scene", copy).unwrap();
        call(&mut editor, "add_objects", add).unwrap();
    }

    #[test]
    fn a_long_list_comes_in_parts() {
        let mut editor = editor();
        let given = json!({ "objects": ["Cube"], "copies": PAGE });
        call(&mut editor, "duplicate_objects", given).unwrap();
        let first = call(&mut editor, "get_scene", json!({})).unwrap();
        assert_eq!(first["objects"].as_array().unwrap().len(), PAGE);
        assert!(first["more"].is_string());
        let rest = call(&mut editor, "get_scene", json!({ "skip": PAGE })).unwrap();
        assert_eq!(rest["objects"].as_array().unwrap().len(), 3);
        assert!(rest["more"].is_null());
    }

    #[test]
    fn unsaved_work_is_only_lost_on_request() {
        let folder = std::env::temp_dir().join(format!("maximus-tools-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut editor = editor();
        editor.save_file(folder.join("first.json")).unwrap();
        call(
            &mut editor,
            "add_objects",
            json!({ "objects": [{ "shape": "rock" }] }),
        )
        .unwrap();
        for tool in ["new_scene", "open_scene"] {
            let given = match tool {
                "new_scene" => json!({}),
                _ => json!({ "example": "demo" }),
            };
            assert!(
                call(&mut editor, tool, given)
                    .unwrap_err()
                    .contains("unsaved")
            );
        }
        std::fs::write(folder.join("other.json"), "keep me").unwrap();
        assert!(call(&mut editor, "save_scene", json!({ "file": "other" })).is_err());
        for name in ["../other", "/etc/other", "a/b", "..", "", "C:other"] {
            assert!(
                call(&mut editor, "save_scene", json!({ "file": name })).is_err(),
                "{name}"
            );
            assert!(
                call(
                    &mut editor,
                    "open_scene",
                    json!({ "file": name, "discard_changes": true })
                )
                .is_err()
            );
        }
        assert_eq!(
            std::fs::read_to_string(folder.join("other.json")).unwrap(),
            "keep me"
        );
        call(&mut editor, "save_scene", json!({ "file": "second" })).unwrap();
        assert!(!editor.is_unsaved() && editor.path() == Some(&folder.join("second.json")));
        call(&mut editor, "open_scene", json!({ "file": "first" })).unwrap();
        assert_eq!(editor.document.objects.len(), 3);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_picture_leaves_the_camera_alone() {
        let mut editor = editor();
        let camera = editor.camera;
        let given = json!({ "position": [0, 9, 0], "target": [0, 0, 0], "width": 100 });
        call(&mut editor, "take_picture", given).unwrap();
        assert!(editor.camera == camera);
        assert!(call(&mut editor, "take_picture", json!({ "width": 9000 })).is_err());
        assert!(
            call(
                &mut editor,
                "take_picture",
                json!({ "path_traced_samples": 4 })
            )
            .is_err()
        );
    }
}
