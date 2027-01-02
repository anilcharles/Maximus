//! What AI tools can do in the editor. mcp.rs passes their calls on.
//!
//! Everything that a person can do needs a tool too. Two tests see to that: one stops working when
//! there is a new `Command`, the other when an object, the world or path tracing has a new property.
//! What a call changes in the scene is one step to undo, and is written in the console.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use glam::{UVec2, Vec3};
use rmcp::model::{JsonObject, Tool as Listed, ToolAnnotations};
use schemars::{JsonSchema, Schema, SchemaGenerator, generate::SchemaSettings, json_schema};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    animation::{Clip, Easing, Key, LONGEST, Moves, Property, snapped_time},
    camera::Camera,
    cameras::{F_STOPS, FILMBACKS, FOCUS, Filmback, LENSES},
    character_tools::{ChangeCharacters, change_characters, shown_attached, shown_character},
    daylight::{CITIES, Daylight, city, clock},
    demos::V8,
    document::{CONE_ANGLES, Document, LightType, Object, SHAPES, Shape},
    editor::{Below, Command, Editor, Level, Mode, Play, View},
    file_assets::{FileAsset, FileKind},
    folders::{FolderAct, Kind as FolderKind},
    game::Game,
    look_tools::{
        CheckSound, FindSurface, GetGame, StandObjects, check_sound, find_surface, get_game,
        list_techniques, measure_speed, stand_objects, studio,
    },
    material_editor::Asset,
    material_tools::*,
    mcp::Answer,
    mesh_tools::{AddMesh, EditMesh, GetMesh, add_mesh, edit_mesh, get_mesh},
    mixer_tools::{ChangeMixer, change_mixer, shown_mixer},
    particle_tools::{ChangeParticles, change_particles, shown_particles},
    path_settings::PathSettings,
    pictures::{Output, WIDTHS},
    procedural_tools::{ChangeGenerator, change_generator, shown_generation},
    project_file::{self, ENDING, OLD_ENDING},
    renderer::Frame,
    reusable_tools::{
        ChangeReusables, change_reusables, reusable_asset, shown_reusables, shown_source,
    },
    scene::Scene,
    scene_tabs::SceneAct,
    scenery_tools::{
        ChangeTerrain, ChangeVolume, SculptTerrain, change_terrain, change_volume, sculpt_terrain,
        shown_scenery,
    },
    scenes::SCENES,
    screen_tools::{ChangeScreens, change_screens, screen_asset, shown_screens},
    script_tools::{
        AddPlayer, ChangeCode, ChangeScripts, GetCode, Hands, Held, HeldStick, MouseMove, TryGame,
        Watch, add_player, change_code, change_scripts, code_asset, get_code, play_ahead,
        shown_scripts, try_game,
    },
    settings::{PRESETS, Settings},
    sky::Lighting,
    sound_tools::find_sound,
    sound_tools::{ChangeSounds, change_sounds, shown_object_sound, shown_sounds, sound_asset},
    sounds::SOUND_FILES,
    sounds::VOLUME,
    subsurface::FURTHEST,
    templates::{TEMPLATES, Template},
    timeline::{Action, set_key, take_key},
};

/// What AI tools are told first. Claude Code only passes on the first 4,096 characters, and older
/// versions 2,048, so the basics come first and the details are in the descriptions of the tools.
pub const INSTRUCTIONS: &str = "\
Maximus is a 3D game engine. Use these tools to build, change, play or look at a 3D scene or game in its \
editor, which a person has open and may be using at the same time. Start with get_scene, and look at your \
work with take_picture. To know what is at a point of a picture, or how high the ground is, use find_surface. \
Every call that changes the scene is one step \
to undo. Nothing is saved until save_scene. Examples \
can't be changed, only copies of them.

Y is up, distances are in meters, and rotations in degrees around x, y and z. Colors are linear red, \
green and blue from 0 to 1, so the middle gray of a picture is about 0.2. Objects are called by their \
name. With a scale of 1, a plane and a cube are 1 wide, a sphere, a lamp and a rock about 2, a torus 2.5, \
with their position in the middle, and a rectangular lamp 1. A post (2 wide, 1 high), a tree (5 high) and grass (0.5 high) stand on \
their position. get_objects gives the real size.

Files: a scene only uses what is in its assets. import_model for glTF, FBX and HDRIs, then place_model. \
import_image for textures, change_sounds for sounds. change_folders sorts objects and assets.

Look: an object has a simple color, or a material made of nodes, as in Unreal: add_material, \
list_material_nodes, change_material_nodes. change_world sets the sun, the sky, fog and the look.

Shapes: add_objects for simple ones, add_mesh from points, edit_mesh to model any of them.

Landscapes and places: change_terrain for an object with the shape terrain, sculpt_terrain for a hill, a road or a level place where you want it, and stand_objects to put things on it. For a forest or a meadow use one with the \
shape generator and change_generator instead of hundreds of objects. \
The shape volume with change_volume gives a place its own fog and look.

Code: scripts in Rust make a game. Read get_code with what_scripts_can_use first, write a file with \
change_code, give it to objects with change_scripts, and see what it does with try_game. add_player adds a \
player, or an enemy, a character, a pickup, a door, a trigger, a spawner or a projectile that is ready to \
play. Write only what is different. Rules of the game, such as points and waves, are a file with game! in \
it, and go on no object. While the person plays, get_game says what goes on.

Movement: simple motions such as turning are properties of an object. Clips have keys (add_clip, set_keys), \
which replace those values. With the body moving, an object falls and collides while the scene plays, \
whatever its motions and keys say. change_characters chooses animations of models with a skeleton, \
puts things in their hands, and lets cloaks, skirts and hair swing. get_scene and get_objects give the places from before playing, so use try_game \
or a picture with a time to see where things went.

Large games: remember, recall and count in scripts keep numbers from scene to scene. Make what comes more than once a reusable object with change_reusables, and a scene for each \
level with change_scenes. A trigger can call next_scene. save_game and load_game keep what is remembered for the next time, me.remember and \
me.remove_for_good what happened to one object, and keep a record for good.

Menus and health bars: change_screens makes what players see over the game.

Sounds: change_sounds and change_mixer. You can't hear them: check_sound measures how long, loud and bright they \
are, and the person says how they sound.

Speed: measure_speed, and list_techniques for what each part of the picture costs.

Cameras are objects with the shape camera. Point them with aim_camera, and save their pictures as files with \
render_cameras. move_camera moves the view of the person instead.";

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
    /// The pictures still have to be drawn.
    Draw(Vec<Order>),
    /// It isn't known yet, so the same call is made again after this time.
    Again(Duration),
}

/// A picture that was asked for.
pub struct Order {
    pub scene: Scene,
    pub frame: Frame,
    pub size: UVec2,
    /// Follows light like this, instead of using the techniques.
    pub paths: Option<PathSettings>,
    /// What to say about it, if there are several.
    pub about: String,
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
        "Gives the open scene: its name, the project with its file and scenes, the world (sun, sky, fog, clouds, wind, look), the camera, what is selected, \
         how it is drawn, and a list of objects with their shape and position. Long lists come in \
         parts, and each folder with the first 200 things in it."
    ),
    tool!(
        "get_objects",
        "Look at objects",
        Reads,
        Objects,
        get_objects,
        "Gives the properties and keys of some objects, and the size of the box around each. Models \
         have no color of their own here."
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
         moving that camera. With `times`, several pictures show how things move, and with `asset` it shows a \
         material, a model or a reusable object of the assets on its own. The editor stands still until it is done."
    ),
    tool!(
        "find_surface",
        "Find what is at a point",
        Reads,
        FindSurface,
        find_surface,
        "Says which object is at points of a picture, straight below places, or along lines, with the exact \
         position and the way that the surface faces. Use it to find out what something in a picture is, how high \
         the ground is, where a wall begins, or if one thing can be seen from another. An answer is null where \
         nothing is. Glows, smoke, decals and the sky don't count. Works while the scene is stopped. \
         get_game says where things are in a scene that plays."
    ),
    tool!(
        "stand_objects",
        "Put objects on the ground",
        Changes,
        StandObjects,
        stand_objects,
        "Moves objects up or down until they stand on what is below them, such as houses and rocks on a terrain or \
         a cup on a table, each on its own or all together as one building. Give them their x and z first, and a y above the floor that they belong to."
    ),
    tool!(
        "render_cameras",
        "Render from cameras",
        Changes,
        RenderCameras,
        render_cameras,
        "Saves a picture from each camera as a PNG file, in the folder that list_scenes gives. Never \
         replaces a file. It starts now and goes on in the editor, where the person sees it. \
         get_scene says how far it is, and get_messages where the files are. Until it is done, the \
         scene can't be changed."
    ),
    tool!(
        "stop_rendering",
        "Stop rendering",
        Changes,
        Nothing,
        stop_rendering,
        "Stops render_cameras. The pictures that are finished stay."
    ),
    tool!(
        "aim_camera",
        "Aim a camera",
        Changes,
        AimCamera,
        aim_camera,
        "Turns a camera of the scene to a point or an object, and moves it if there is a position."
    ),
    tool!(
        "add_objects",
        "Add objects",
        Changes,
        AddObjects,
        add_objects,
        "Adds objects, with any of their properties. Without a position, an object goes on the \
         floor in the middle of the view, next to what is there, and a camera where the view is \
         from. If a name is taken, the object \
         gets a number after it, so use the names in the answer."
    ),
    tool!(
        "import_model",
        "Import a 3D model or an HDRI",
        Changes,
        ImportModel,
        import_model,
        "Puts a 3D model from a glTF or FBX file, with its textures, or an HDRI for the sky into the assets of \
         the scene, where the person sees it. Nothing uses it yet: place_model puts a model into the scene, \
         change_characters gives its animations to a character, and change_world shows an HDRI. The scene \
         only remembers where the file is, so it has to stay there."
    ),
    tool!(
        "place_model",
        "Place a 3D model",
        Changes,
        PlaceModel,
        place_model,
        "Adds a 3D model that is in the assets to the scene. One with several things in it, such \
         as a set of plants, becomes several objects. A model with a skeleton can play its animations: see \
         change_characters."
    ),
    tool!(
        "change_objects",
        "Change objects",
        Changes,
        ChangeObjects,
        change_objects,
        "Changes properties of objects: moves, turns, scales, colors, renames, hides them and more. \
         What isn't named stays as it is. Imported models, terrain, volumes, sounds and generators keep their shape. If anything \
         is wrong, nothing is changed."
    ),
    tool!(
        "change_generator",
        "Change procedural generation",
        Changes,
        ChangeGenerator,
        change_generator,
        "Changes the rules of an object with the shape generator, a box in which many things are placed on the \
         surfaces inside it, such as a forest on a hill. Its position is the middle of the box and its scale \
         the size in meters. It can place objects of the scene and pieces of imported models. Sets the surface \
         that things stand on, the seed, and its layers. Answers with the rules and how many things each layer placed. Can \
         also turn them into objects of their own. If anything is wrong, nothing is changed."
    ),
    tool!(
        "change_terrain",
        "Change a terrain",
        Changes,
        ChangeTerrain,
        change_terrain,
        "Changes an object with the shape terrain: hills with a valley and a river bed, made from a few \
         numbers. Water just below 0 fills the river. What isn't named stays as it is. What generators place on it follows. Answers with \
         all its numbers. If anything is wrong, nothing is changed."
    ),
    tool!(
        "sculpt_terrain",
        "Shape a terrain",
        Changes,
        SculptTerrain,
        sculpt_terrain,
        "Shapes an object with the shape terrain by one stroke of a brush: raise, lower, smooth, flatten, ramp, noise \
         or erode. What is shaped stays when change_terrain changes the hills below. Answers with the new \
         height at each point, in the scene."
    ),
    tool!(
        "change_volume",
        "Change a post process volume",
        Changes,
        ChangeVolume,
        change_volume,
        "Changes an object with the shape volume: a box with its own fog, exposure, look and echo while the \
         camera is in it. Its place and size are changed with change_objects. What isn't named stays as \
         it is. If anything is wrong, nothing is changed."
    ),
    tool!(
        "change_particles",
        "Change particles",
        Changes,
        ChangeParticles,
        change_particles,
        "Changes how the particles of an object with the shape smoke, fire, sparks, dust, rain or snow behave: when they \
         come, where they go, what they do where they hit something, their trails and their light. Their color, power \
         (how many), reach (how far), sway (wind), place and size are changed with change_objects. An explosion is fire, smoke \
         and sparks at one place, each with the timing once and a spread of 1. What isn't named stays as it is. Answers with all \
         of it. If anything is wrong, nothing is changed."
    ),
    tool!(
        "change_sounds",
        "Change sounds",
        Changes,
        ChangeSounds,
        change_sounds,
        "Imports sounds, makes Sound Cues, which play others by rules, synths, which compute a sound, and music that changes on the beat, changes them and how they get quieter with the distance, lets objects play them, \
         and deletes them, in this order. An object with the shape sound is only a place that a sound comes \
         from, such as a stream. With around, a sound plays again and again around the camera, such as birds. \
         Scripts play sounds by their name. What isn't named stays as it is. Answers with all sounds and \
         attenuations of the project. If anything is wrong, nothing is changed."
    ),
    tool!(
        "change_screens",
        "Change menus and what is over the game",
        Changes,
        ChangeScreens,
        change_screens,
        "Makes, changes and deletes screens: main menus, pause menus, health bars and everything else that players see \
         over the game. A screen has parts (panels, texts, pictures, bars, buttons, sliders and switches), which are placed for every \
         size of window. Texts and bars show what scripts remember, and buttons work with the mouse, the \
         keys and a controller. Answers with the changed screens, and where each part is drawn in a window of 1920 x 1080. If \
         anything is wrong, nothing is changed."
    ),
    tool!(
        "check_sound",
        "Check a sound",
        Reads,
        CheckSound,
        check_sound,
        "Measures a sound of the assets, as you can't hear it: its length, how loud it is over time, whether it is \
         silent or distorts, and how low or bright it is. Computes a synth with the values that you give. It \
         can't say if a sound is good, so still ask the person."
    ),
    tool!(
        "change_mixer",
        "Change the Mixer",
        Changes,
        ChangeMixer,
        change_mixer,
        "Makes, changes and deletes groups of sounds, such as Music or Voices: their volume, how many play \
         at once, effects, and for which other group they get quieter. change_sounds puts sounds into \
         them. Not while the scene plays. What isn't named stays as it is. Answers with all groups. If anything is wrong, nothing \
         is changed."
    ),
    tool!(
        "change_characters",
        "Change what characters play and hold",
        Changes,
        ChangeCharacters,
        change_characters,
        "Changes which animation models with a skeleton play, adds animations from other files, \
         previews them in the viewport, lets parts such as a cloak or hair swing, chooses whether animations move the object, feet stand on \
         the ground and a body falls when it dies, and attaches objects to a character's bones, such as a sword to \
         its hand. get_objects says which animations, parts and bones an object has. What isn't named \
         stays as it is. If anything is wrong, nothing is changed."
    ),
    tool!(
        "get_mesh",
        "Look at a mesh",
        Reads,
        GetMesh,
        get_mesh,
        "Gives the points and faces of an object, with their numbers for edit_mesh, and the way that \
         each face looks. Places are in the world, so moving the object changes them. Not for trees, grass, lamps, decals, water, smoke, dust, sparks, fire, rain, snow, cameras, terrain, volumes, sounds, generators and imported models."
    ),
    tool!(
        "add_mesh",
        "Add a mesh",
        Changes,
        AddMesh,
        add_mesh,
        "Adds an object with any shape, from points and the faces between them. For something close \
         to a cube, sphere, torus, post or rock, add that and use edit_mesh."
    ),
    tool!(
        "edit_mesh",
        "Model an object",
        Changes,
        EditMesh,
        edit_mesh,
        "Models an object: extrudes, insets, bevels, cuts, moves parts of it and more, in steps. Giving it \
         another shape later throws this away. A \
         step can go on with what the step before it made. The numbers of points and faces change, so \
         look at get_mesh again before you use them in another call. If anything is wrong, nothing is \
         changed."
    ),
    tool!(
        "change_folders",
        "Change folders",
        Changes,
        ChangeFolders,
        change_folders,
        "Sorts the hierarchy, or the assets, into folders: adds folders, also with things in them, renames \
         and deletes them, and moves things into or out of them. Folders only sort. Deleting one keeps what \
         is in it."
    ),
    tool!(
        "change_reusables",
        "Change reusable objects",
        Changes,
        ChangeReusables,
        change_reusables,
        "A reusable object is made once and used many times, in every scene of the project, as prefabs in \
         Unity. What is changed about one of them stays only there, until update gives it to all. Variants \
         follow another one in what they don't change. Scripts make more of them with spawn. This saves, \
         places, updates, resets, unlinks, renames and deletes them. get_scene lists them."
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
        "get_material",
        "Look at a material",
        Reads,
        GetMaterial,
        get_material,
        "Gives the nodes of a material and the wires between them, its parameters, the objects that \
         have it, and the materials that use it as a function. For a Material Instance, it gives the parent and the values."
    ),
    tool!(
        "list_material_nodes",
        "List the kinds of nodes",
        Reads,
        Nothing,
        list_material_nodes,
        "Gives every kind of node that a material can be made of, with its inputs, outputs and settings, \
         and the choices of settings that are words. \
         They work like those of Unreal's material editor."
    ),
    tool!(
        "add_material",
        "Add a material",
        Changes,
        AddMaterial,
        add_material,
        "Adds a material, for change_material_nodes to give it nodes, or a function that other \
         materials use as a node, or an instance or a copy of another one. It can also show an image, and go on objects at once."
    ),
    tool!(
        "change_material",
        "Change a material",
        Changes,
        ChangeMaterial,
        change_material,
        "Renames a material, gives it holes, says how light acts on it and how far Displacement moves \
         it, or changes the parent and the values of a Material Instance. What isn't named stays as \
         it is."
    ),
    tool!(
        "change_material_nodes",
        "Change the nodes of a material",
        Changes,
        ChangeNodes,
        change_material_nodes,
        "Adds, connects, changes and removes nodes of a material, in one or many steps. \
         list_material_nodes has the kinds. Answers with the ids of new nodes."
    ),
    tool!(
        "delete_materials",
        "Delete materials, images and models",
        Changes,
        DeleteMaterials,
        delete_materials,
        "Deletes materials that no object, instance or other material uses, and images that no material uses, and models and HDRIs that no object uses. This \
         can be undone, and files stay where they are."
    ),
    tool!(
        "import_image",
        "Import an image",
        Changes,
        ImportImage,
        import_image,
        "Adds a .png or .jpg image for materials to use. The scene only remembers where the file is, so \
         it has to stay there."
    ),
    tool!(
        "rename_image",
        "Rename an image, a model or an HDRI",
        Changes,
        RenameImage,
        rename_image,
        "Changes the name of an image, a model or an HDRI in the assets. Its file keeps its own."
    ),
    tool!(
        "show_material",
        "Show a material",
        Changes,
        ShowMaterial,
        show_material,
        "Opens a material in the Material Editor, so that the person sees its nodes, or goes back to the \
         scene."
    ),
    tool!(
        "change_world",
        "Change the sun and the sky",
        Changes,
        ChangeWorld,
        change_world,
        "Changes the sun, the sky, the fog, the clouds, the wind, the exposure and the look of the picture. What isn't named stays as it is."
    ),
    tool!(
        "add_clip",
        "Add an animation clip",
        Changes,
        AddClip,
        add_clip,
        "Adds an animation clip, such as a door that opens, with keys if you have them already."
    ),
    tool!(
        "change_clip",
        "Change an animation clip",
        Changes,
        ChangeClip,
        change_clip,
        "Changes the name or the length of an animation clip, and how it plays. What isn't named \
         stays as it is."
    ),
    tool!(
        "delete_clip",
        "Delete an animation clip",
        Changes,
        DeleteClip,
        delete_clip,
        "Deletes an animation clip with all its keys. This can be undone."
    ),
    tool!(
        "set_keys",
        "Set animation keys",
        Changes,
        SetKeys,
        set_keys,
        "Adds keys to an animation clip, or changes those that are at the same time already. \
         get_objects has the keys of an object."
    ),
    tool!(
        "delete_keys",
        "Delete animation keys",
        Changes,
        DeleteKeys,
        delete_keys,
        "Deletes keys from an animation clip. To move a key, delete it and set it at another time."
    ),
    tool!(
        "show_animation",
        "Show an animation",
        Changes,
        ShowAnimation,
        show_animation,
        "Opens the Animation tab with a clip, so that the person sees it in the viewport, at a \
         time or playing. take_picture can show a clip without this."
    ),
    tool!(
        "select_objects",
        "Select objects",
        Changes,
        SelectObjects,
        select_objects,
        "Selects objects in the editor, so that the person sees them, or selects nothing."
    ),
    tool!(
        "move_camera",
        "Move the camera",
        Changes,
        MoveCamera,
        move_camera,
        "Moves the camera of the editor, which the person looks through. Give one of: a position \
         with a target, a side, an object to look at, or a camera of the scene to look through. With \
         nothing, it looks at everything."
    ),
    tool!(
        "get_code",
        "Read scripts",
        Reads,
        GetCode,
        get_code,
        "Gives the Rust scripts of the project: the settings of each script, the objects that have \
         it, whether everything compiles, and the code of the files that are named. \
         what_scripts_can_use gives all that code can call."
    ),
    tool!(
        "change_code",
        "Write a script",
        Changes,
        ChangeCode,
        change_code,
        "Writes a Rust script, renames it or deletes it, and compiles. The answer has the \
         problems with their lines. Give the script to objects with change_scripts. Rules of the game need none."
    ),
    tool!(
        "change_scripts",
        "Give objects a script",
        Changes,
        ChangeScripts,
        change_scripts,
        "Gives a script to objects, with values for its settings, or takes it \
         from them."
    ),
    tool!(
        "add_player",
        "Add a player, an enemy or a door",
        Changes,
        AddPlayer,
        add_player,
        "Adds a figure that walks with W, A, S and D, runs with Shift and jumps with Space, with a \
         camera that follows it, or makes an imported character that player. Its code is a file of the \
         project, player.rs, that can be changed. With a kind, adds something else that is ready to play: \
         an enemy, a character, something to pick up, a door, a trigger, a spawner or a projectile."
    ),
    tool!(
        "try_game",
        "Try the game",
        Reads,
        TryGame,
        try_game,
        "Plays the scene from its start without showing it, with keys that are pressed and a mouse that moves at certain \
         times. If a script goes on to another scene, so does this. Gives what scripts wrote to the console, what went wrong, which sounds they \
         played, where objects are at the end, and which games and \
         values were saved. It starts as if nobody had played before, and leaves the person's saved games alone. take_picture takes the same keys, mouse and sticks."
    ),
    tool!(
        "get_game",
        "Look at the game that plays",
        Reads,
        GetGame,
        get_game,
        "Says where objects are right now while the editor plays the scene, how fast they fall or move, which ones \
         scripts made, what the game shows on the screen and which sounds play. try_game plays without the person \
         and can press keys."
    ),
    tool!(
        "play",
        "Play the scene",
        Changes,
        PlayScene,
        play,
        "Plays, pauses, steps or stops the scene in the editor, or plays the whole game from its first \
         scene. While it plays, objects move and \
         fall, and can't be changed. Stopping puts everything back, except what the person changed in the Mixer."
    ),
    tool!(
        "export_game",
        "Export the game",
        Changes,
        ExportGame,
        export_game,
        "Makes a game of its own from the project, which people play without Maximus: a folder, or an app on \
         a Mac. It is for the system that Maximus runs on, and goes into the folder Exported Games next to the \
         project. Its files and code are encrypted. Only a game that was exported there before is replaced. What \
         is given here is kept in the project. Save the project too."
    ),
    tool!(
        "delete_saved_games",
        "Delete saved games",
        Changes,
        Nothing,
        delete_saved_games,
        "Deletes the games that were saved while playing this project in the editor, and what scripts kept there with \
         keep. It can't be undone, so ask the person first. Games saved by players of an exported game stay."
    ),
    tool!(
        "change_view_settings",
        "Change how the editor draws",
        Changes,
        ViewSettings,
        change_view_settings,
        "Changes how the editor draws the scene, and its grid, snapping, frame rate, VSync and HDR. The person's choices \
         are remembered, so only change them when asked to."
    ),
    tool!(
        "list_techniques",
        "List the rendering techniques",
        Reads,
        Nothing,
        list_techniques,
        "Gives every technique that the scene can be drawn with, for the quality of change_view_settings: what it \
         does, whether it is on, what it costs or saves, what it needs, and why it does nothing in this scene. more_ms_in_this_scene is there once \
         the person measured it, and below 0 if it saves time."
    ),
    tool!(
        "measure_speed",
        "Measure how fast the scene is drawn",
        Reads,
        Nothing,
        measure_speed,
        "Measures how long the processor and the graphics card work on a frame of what the person \
         sees now, with the time of each technique, and the memory. It waits three seconds, until the picture has settled. move_camera and play choose what that is. \
         To see what a change is worth, measure before and after it."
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
        "Gives the folder of the open project, the projects in it and beside it, the 3D models, HDRIs, images and sounds there, the last scenes \
         that were used, the examples, and work that was not saved before Maximus stopped."
    ),
    tool!(
        "new_scene",
        "Start a new project",
        Replaces,
        NewScene,
        new_scene,
        "Closes the open project and starts a new one. Without a template, it has one scene with a floor, a cube, a lamp, the sun and the sky. \
         Without a name, it is in no file until save_scene gives it one. \
         change_scenes adds a scene to the project that is open."
    ),
    tool!(
        "open_scene",
        "Open a project",
        Replaces,
        OpenScene,
        open_scene,
        "Closes the open project and opens another: a file, or an example. list_scenes has their names. \
         For another scene of the open project, use change_scenes."
    ),
    tool!(
        "change_scenes",
        "Add, open, rename, move or delete scenes",
        Replaces,
        ChangeScenes,
        change_scenes,
        "A project has one or more scenes, each with its own objects, and a tab for each. They are \
         the levels of a game: scripts go on with next_scene or load_scene, in the order of the tabs. Code, sounds, the Mixer, screens and \
         reusable objects belong to all scenes, and so do the materials that those need or that \
         change_material shares. Other materials, and imported models, images and HDRIs, belong to one scene: import them \
         again in another, or save a reusable object, which takes its model along. \
         This opens another one, or adds, duplicates, moves, renames or deletes one. A new or duplicated scene is \
         opened. The other tools work on the open scene. Deleting a scene can't be undone, so ask the \
         person first. get_scene lists the scenes."
    ),
    tool!(
        "save_scene",
        "Save the project",
        Replaces,
        SaveScene,
        save_scene,
        "Saves all scenes of the project in its file, or as another project in a folder of its own beside that. If the \
         format of the file gets newer, the original is kept next to it, as kept_original."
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
    mut draw: impl FnMut(Order) -> Result<Vec<u8>, String>,
) -> Result<Answer, String> {
    let tool = TOOLS.iter().find(|tool| tool.name == name);
    let tool = tool.ok_or_else(|| format!("unknown tool: {name}"))?;
    if editor.waiting.is_some() {
        return Err("The editor is asking the person about unsaved changes. Wait for them.".into());
    }
    if editor.file_window.is_some() {
        return Err("The person is choosing a file in the editor. Wait for them.".into());
    }
    if editor.new_project.is_some() {
        return Err("The person is naming a new project in the editor. Wait for them.".into());
    }
    // What the person did just before is a step of its own.
    editor.keep_steering();
    editor.finish_frame(false);
    let outcome = (tool.run)(editor, given)?;
    editor.finish_frame(false);
    let (text, pictures) = match outcome {
        Outcome::Tell(value) => (value.to_string(), Vec::new()),
        Outcome::Again(wait) => {
            return Ok(Answer {
                text: String::new(),
                pictures: Vec::new(),
                again: Some(wait),
            });
        }
        Outcome::Done(what, value) => {
            editor.say(Level::Info, format!("AI tool: {what}"));
            let text = if value.is_null() {
                what
            } else {
                value.to_string()
            };
            (text, Vec::new())
        }
        Outcome::Draw(orders) => {
            let (mut texts, mut pictures) = (Vec::new(), Vec::new());
            for order in orders {
                let UVec2 { x, y } = order.size;
                texts.push(format!("{}{x} x {y} pixels", order.about));
                pictures.push(draw(order)?);
            }
            (texts.join("\n"), pictures)
        }
    };
    Ok(Answer {
        text,
        pictures,
        again: None,
    })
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
pub fn shown(value: &impl Serialize) -> Value {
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
    /// One of these names.
    Choice(&'static [&'static str]),
    /// A file, or nothing.
    Path,
    Shape,
    /// The name of one, or null.
    Material,
    Body,
    Filmback,
    Color,
    Number(f32, f32),
    /// A number without a fraction.
    Whole(u32, u32),
    /// This many numbers.
    Numbers(usize, f32, f32),
}

const fn field(name: &'static str, kind: Kind, about: &'static str) -> Field {
    Field { name, kind, about }
}

/// As `Body` is saved.
const BODIES: [&str; 3] = ["none", "fixed", "moving"];

/// Every property of an object, with the limits that the inspector has.
const OBJECT: &[Field] = &[
    field("name", Kind::Text, "What it is called."),
    field(
        "shape",
        Kind::Shape,
        "What it is. A decal puts its material on every surface inside its box that faces its own \
         y axis, such as dirt, cracks or a sign. Where its color image is transparent, nothing \
         changes. Without an image it is a round stain. Terrain is hills with a valley, changed with \
         change_terrain, and a volume changes the fog, exposure and look around the camera: see change_volume. A sound is a place that a sound comes from: see change_sounds. Water is a level surface with waves. Smoke, fire and \
         sparks come out of the object's box, and dust, rain and snow fill it: see change_particles. Path tracing shows no water and no decals.",
    ),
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
        "material",
        Kind::Material,
        "The name of its material, or null to use its own color, roughness, metallic and glow, which \
         do nothing while it has one. Lamps, water, particles, cameras, generators, volumes and sounds can't have one.",
    ),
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
        "translucent",
        Kind::Number(0.0, 1.0),
        "How much light shines through to the other side. 0.4 is usual for leaves. What glows has neither \
         this nor subsurface.",
    ),
    field(
        "subsurface",
        Kind::Number(0.0, FURTHEST),
        "How far light gets inside, in millimeters, as in skin, which has about 4. Then nothing shines \
         through. Seen path traced, and in realtime with the technique subsurface.",
    ),
    field(
        "glow",
        Kind::Number(0.0, 50.0),
        "How brightly it glows. This lights nothing else: that takes a lamp, or a material with an \
         emissive color.",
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
        "soft",
        Kind::Number(0.0, 0.15),
        "How many meters deep feet, balls and crates are pressed into it in the game, as into snow, sand or mud. 0 is \
         hard. 0.04 suits wet sand, and 0.1 snow. Anything but a Terrain needs the body fixed.",
    ),
    field(
        "sway",
        Kind::Number(0.0, 5.0),
        "How much it gives way to the wind of the world, while playing. 1 is usual for plants. Only seen \
         with the technique wind. For water, how high its waves are, which the wind of the world makes, \
         also without that technique. For smoke, dust, sparks, fire, rain and snow, how much the wind takes them along.",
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
        "body",
        Kind::Body,
        "While playing, moving lets it fall and collide instead of its other motions, fixed holds \
         others up, and none lets them through. What is attached to a character does neither. Others only hit the trunk of a tree, and go through \
         grass. A model or an edited mesh that falls has no dents or \
         holes.",
    ),
    field(
        "mass",
        Kind::Number(0.01, 1000.0),
        "How heavy it is if its body is moving, in kilograms.",
    ),
    field(
        "bounce",
        Kind::Number(0.0, 1.0),
        "How much it bounces off others, from 0 to 1.",
    ),
    field(
        "sounds_like",
        Kind::Choice(&[
            "automatic",
            "ordinary",
            "concrete",
            "brick",
            "rock",
            "tiles",
            "glass",
            "metal",
            "wood",
            "plaster",
            "carpet",
            "ground",
        ]),
        "What sounds that come back from it sound like, for attenuations with reflections. automatic goes by \
         the names of its material and the object.",
    ),
    field(
        "power",
        Kind::Number(0.0, 1000.0),
        "How strong a lamp is, where 8 is usual, or how many particles there are, where 1 is.",
    ),
    field(
        "reach",
        Kind::Number(0.1, 200.0),
        "How far a lamp's light goes, how high smoke, sparks and fire get (dust, rain and snow don't use it), or how far one can see into water, in \
         meters.",
    ),
    field(
        "light_size",
        Kind::Number(0.0, 5.0),
        "The radius of what shines in a lamp, in meters, unless it is a rectangle. Shadows get softer with it, with the technique \
         manylights and in path-traced pictures. 0 gives sharp ones.",
    ),
    field(
        "light_type",
        Kind::Choice(&["point", "spot", "rectangle"]),
        "Where a lamp's light goes. point: everywhere. spot: in a cone. rectangle: from the front of a flat \
         rectangle, such as a window or a screen, which is as wide as the scale's x and as high as its y, in meters. \
         The last two shine along -z, which rotation turns: [0, 0, 0] is toward -z, [-90, 0, 0] down, which is usual for new ones, \
         [0, 90, 0] toward -x and [0, -90, 0] toward x.",
    ),
    field(
        "cone_angle",
        Kind::Number(*CONE_ANGLES.start(), *CONE_ANGLES.end()),
        "How wide the cone of a lamp with the light_type spot is, from side to side, in degrees.",
    ),
    field(
        "cone_softness",
        Kind::Number(0.0, 1.0),
        "Which part of that cone gets darker toward the edge. 0 is a sharp edge.",
    ),
    field(
        "lamp_visible",
        Kind::Flag,
        "Whether the lamp itself is seen, as a glowing ball or panel. Without it, there is only its light.",
    ),
    field(
        "filmback",
        Kind::Filmback,
        "The sensor of a camera. It decides the shape of the picture.",
    ),
    field(
        "focal_length",
        Kind::Number(*LENSES.start(), *LENSES.end()),
        "The lens of a camera, in millimeters. A small number shows more, and 35 is usual.",
    ),
    field(
        "f_stop",
        Kind::Number(*F_STOPS.start(), *F_STOPS.end()),
        "How wide the lens of a camera is open. A small number blurs more of what is out of focus, and \
         2.8 is usual. Only seen with the technique depthoffield.",
    ),
    field(
        "focus",
        Kind::Number(*FOCUS.start(), *FOCUS.end()),
        "How far from a camera things are sharp, in meters. 0 is as far as what is in the middle of \
         the picture.",
    ),
    field(
        "straight",
        Kind::Flag,
        "Keeps upright lines upright in the picture of a camera that looks up or down, as in \
         architectural photos. Up to 45 degrees.",
    ),
    field(
        "panorama",
        Kind::Flag,
        "Makes a camera take 360° pictures of everything around it, always path traced. Only its \
         position and the direction it faces count then, not how far it looks up or down. Seen in what render_cameras saves.",
    ),
];

/// What does nothing for an imported model.
const NOT_FOR_MODELS: [&str; 14] = [
    "translucent",
    "subsurface",
    "shape",
    "color",
    "roughness",
    "metallic",
    "glow",
    "power",
    "reach",
    "light_size",
    "light_type",
    "cone_angle",
    "cone_softness",
    "lamp_visible",
];

/// How far a picture of the game can be from its start, in seconds, because physics has to go
/// through all of it.
pub const LONGEST_FALL: f32 = 60.0;

/// What the sun and the sky have, besides their shape. The sky's look is changed with
/// `change_world`.
const FOR_SUNS: [&str; 6] = ["name", "position", "rotation", "color", "power", "hidden"];
const FOR_SKIES: [&str; 2] = ["name", "hidden"];

const NOT_FOR_SUNS: [&str; 16] = [
    "soft",
    "translucent",
    "subsurface",
    "sway",
    "scale",
    "material",
    "roughness",
    "metallic",
    "glow",
    "reach",
    "light_size",
    "light_type",
    "cone_angle",
    "cone_softness",
    "lamp_visible",
    "body",
];
const FOR_GENERATORS: [&str; 6] = ["name", "position", "rotation", "scale", "hidden", "scripts"];
const NOT_FOR_SKIES: [&str; 19] = [
    "soft",
    "light_size",
    "light_type",
    "cone_angle",
    "cone_softness",
    "lamp_visible",
    "translucent",
    "subsurface",
    "sway",
    "position",
    "rotation",
    "scale",
    "material",
    "color",
    "roughness",
    "metallic",
    "glow",
    "power",
    "body",
];

/// Refuses what does nothing for the sun, the sky or a generator.
fn only_for_far(shape: Shape, set: &JsonObject) -> Result<(), String> {
    let allowed: &[&str] = match shape {
        Shape::Sun => &FOR_SUNS,
        Shape::Sky => &FOR_SKIES,
        Shape::Generator | Shape::Volume | Shape::Sound => &FOR_GENERATORS,
        _ => return Ok(()),
    };
    let mut names = set.keys().map(String::as_str);
    match names.find(|name| *name != "shape" && !allowed.contains(name)) {
        None => Ok(()),
        Some(name) => Err(format!(
            "{name} does nothing for {}",
            match shape {
                Shape::Generator => "a generator".into(),
                Shape::Volume => "a volume".into(),
                Shape::Sound => "a sound".into(),
                _ => format!("the {}", shape.name().to_lowercase()),
            }
        )),
    }
}

/// What does nothing for a decal.
const NOT_FOR_DECALS: [&str; 15] = [
    "soft",
    "light_size",
    "light_type",
    "cone_angle",
    "cone_softness",
    "lamp_visible",
    "translucent",
    "subsurface",
    "metallic",
    "glow",
    "sway",
    "body",
    "mass",
    "bounce",
    "sounds_like",
];

/// What does nothing for water.
const NOT_FOR_WATER: [&str; 15] = [
    "soft",
    "light_size",
    "light_type",
    "cone_angle",
    "cone_softness",
    "lamp_visible",
    "translucent",
    "subsurface",
    "material",
    "metallic",
    "glow",
    "body",
    "mass",
    "bounce",
    "sounds_like",
];

/// What does nothing for particles.
const NOT_FOR_PARTICLES: [&str; 16] = [
    "soft",
    "light_size",
    "light_type",
    "cone_angle",
    "cone_softness",
    "lamp_visible",
    "translucent",
    "subsurface",
    "material",
    "roughness",
    "metallic",
    "glow",
    "body",
    "mass",
    "bounce",
    "sounds_like",
];

/// What does nothing for a terrain, which only moves with keys and scripts.
const NOT_FOR_TERRAIN: [&str; 18] = [
    "turning",
    "tumbling",
    "sway",
    "circling",
    "circle",
    "circle_start",
    "body",
    "mass",
    "bounce",
    "sounds_like",
    "power",
    "reach",
    "light_size",
    "light_type",
    "cone_angle",
    "cone_softness",
    "lamp_visible",
    "subsurface",
];

/// Refuses what does nothing for a decal, water, particles or a terrain.
fn only_for_decals(shape: Shape, set: &JsonObject) -> Result<(), String> {
    let useless: &[&str] = match shape {
        Shape::Decal => &NOT_FOR_DECALS,
        Shape::Water => &NOT_FOR_WATER,
        Shape::Terrain => &NOT_FOR_TERRAIN,
        _ if shape.is_particles() => &NOT_FOR_PARTICLES,
        _ => return Ok(()),
    };
    match useless.iter().find(|name| set.contains_key(**name)) {
        None => Ok(()),
        Some(name) => Err(format!(
            "{name} does nothing for this kind of object: {}",
            shape.name().to_lowercase()
        )),
    }
}

/// What does nothing for a camera.
const NOT_FOR_CAMERAS: [&str; 27] = [
    "soft",
    "light_size",
    "light_type",
    "cone_angle",
    "cone_softness",
    "lamp_visible",
    "translucent",
    "subsurface",
    "shape",
    "material",
    "scale",
    "color",
    "roughness",
    "metallic",
    "glow",
    "turning",
    "tumbling",
    "sway",
    "circling",
    "circle",
    "circle_start",
    "body",
    "mass",
    "bounce",
    "sounds_like",
    "power",
    "reach",
];

/// The endings of files that can be imported.
const MODELS: [&str; 3] = ["gltf", "glb", "fbx"];
const SKIES: [&str; 2] = ["hdr", "exr"];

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
    field(
        "sky_source",
        Kind::Text,
        "color: from zenith and horizon. physical: the light of a clear day, from sun_height alone, \
         so that sun_strength, sun_color, zenith, horizon and haze do nothing. hdri: the picture in \
         hdri.",
    ),
    field(
        "hdri",
        Kind::Path,
        "The .hdr or .exr panorama of the sky, or null. Naming one shows it. It has to be imported first, with import_model.",
    ),
    field(
        "sky_turn",
        Kind::Number(0.0, 360.0),
        "How far the HDRI is turned, in degrees.",
    ),
    field(
        "sky_strength",
        Kind::Number(0.0, 20.0),
        "How bright the sky is. 1 is usual.",
    ),
    field(
        "sky_background",
        Kind::Flag,
        "Whether the HDRI is seen behind the scene, or only lights it.",
    ),
    field("zenith", Kind::Color, "The sky straight above."),
    field(
        "horizon",
        Kind::Color,
        "The sky at the horizon, and the fog.",
    ),
    field(
        "haze",
        Kind::Number(0.0, 1.0),
        "How much the sky and the fog glow around the sun. 0 is usual, and 0.1 is a misty morning.",
    ),
    field(
        "fog",
        Kind::Number(0.0, 0.5),
        "How thick the fog is. 0.005 is usual.",
    ),
    field(
        "fog_height",
        Kind::Number(0.0, 1000.0),
        "How many meters up it takes fog to get about a third as thick, for fog that lies low. 0 is the \
         same everywhere. Only seen with the technique volumetrics.",
    ),
    field(
        "clouds",
        Kind::Number(0.0, 1.0),
        "How much of the sky is covered by clouds. Only seen with the technique volumetrics.",
    ),
    field(
        "cloud_height",
        Kind::Number(200.0, 5000.0),
        "How high the clouds start, in meters.",
    ),
    field(
        "wind",
        Kind::Number(0.0, 40.0),
        "How fast the wind blows, in meters a second. It moves the clouds, takes smoke, rain and other particles along, makes the waves of water, \
         moves cloaks and hair, and moves plants with the technique wind.",
    ),
    field(
        "wind_direction",
        Kind::Number(0.0, 360.0),
        "Where the wind blows to, in degrees: 0 is +z, 90 is +x.",
    ),
    field(
        "wet",
        Kind::Number(0.0, 1.0),
        "How wet all surfaces are that have nothing above them: darker, shining, and with puddles on level \
         ground from about 0.5. Rain with settles does it by itself.",
    ),
    field(
        "snow",
        Kind::Number(0.0, 1.0),
        "How much snow lies on all that faces up and has nothing above it. Snow with settles does it by \
         itself.",
    ),
    field(
        "exposure",
        Kind::Number(0.05, 10.0),
        "How bright the whole picture is.",
    ),
    field(
        "film_tone",
        Kind::Flag,
        "Bright light turns pale slowly, as on film. This and everything below is only seen with the \
         technique film. A film look: film_tone on, bloom 0.35, contrast 1.2, \
         saturation 1.3, vignette 0.3, grain 0.1.",
    ),
    field(
        "bloom",
        Kind::Number(0.0, 1.0),
        "How much bright things glow. 0 is off.",
    ),
    field(
        "contrast",
        Kind::Number(0.5, 2.0),
        "How far dark and bright are apart. 1 is as it is.",
    ),
    field(
        "saturation",
        Kind::Number(0.0, 2.0),
        "How strong colors are. 0 is black and white, and 1 is as it is.",
    ),
    field(
        "temperature",
        Kind::Number(-1.0, 1.0),
        "From -1 for cold and blue to 1 for warm and orange.",
    ),
    field(
        "tint",
        Kind::Number(-1.0, 1.0),
        "From -1 for green to 1 for pink.",
    ),
    field(
        "vignette",
        Kind::Number(0.0, 1.0),
        "How much darker the corners of the picture are.",
    ),
    field(
        "grain",
        Kind::Number(0.0, 1.0),
        "How much grain the picture has, as film does.",
    ),
];

/// Has to match `OPTIONS` in path_settings.rs.
const PATHS: &[Field] = &[
    field(
        "device",
        Kind::Choice(&["gpu", "cpu"]),
        "What follows the light: gpu is the graphics card, and cpu the processor, which is slower but \
         draws the same. devices in get_scene has their names. One that is missing there can't be used, \
         and the other does the work.",
    ),
    field(
        "method",
        Kind::Choice(&["brute_force", "restir", "light_cache"]),
        "How light is followed. brute_force follows every path on its own, like Cycles, and is exact. restir lets pixels share \
         bounced light, which is calmer with few samples. \
         light_cache stops paths where light is known, which is faster but less exact.",
    ),
    field(
        "samples",
        Kind::Whole(1, 16384),
        "Paths of light for each pixel in the editor. More give less noise. take_picture has its \
         own number.",
    ),
    field(
        "noise_threshold",
        Kind::Number(0.0, 1.0),
        "A pixel that is less noisy than this gets no more samples, so the time goes to the noisy \
         ones. Lower is cleaner and slower. 0.01 is a good start, and 0 gives every pixel all of \
         them. Does nothing with the method restir.",
    ),
    field(
        "denoise",
        Kind::Flag,
        "Hides noise in the mode path_traced. Pictures of take_picture never use it.",
    ),
    field(
        "denoise_static",
        Kind::Flag,
        "Removes noise in the mode path_traced while nothing plays or moves, with Open Image Denoise \
         if that is installed. Pictures of take_picture never use it.",
    ),
    field(
        "denoise_history",
        Kind::Whole(1, 32),
        "How many frames denoise mixes while something moves. More are calmer, but leave trails.",
    ),
    field(
        "denoise_start",
        Kind::Whole(1, 1024),
        "After how many samples denoise_static starts.",
    ),
    field(
        "denoise_quality",
        Kind::Choice(&["high", "balanced", "fast"]),
        "How carefully denoise_static works.",
    ),
    field(
        "denoise_guides",
        Kind::Choice(&["none", "albedo", "albedo_and_normal"]),
        "What denoise_static knows besides the light. It keeps textures and edges sharp.",
    ),
    field(
        "denoise_prefilter",
        Kind::Choice(&["none", "fast", "accurate"]),
        "How denoise_static treats noise in the guides: takes them as they are, cleans them with the \
         light, or cleans them first.",
    ),
    field(
        "denoise_strength",
        Kind::Number(0.0, 1.0),
        "How much of the picture of denoise_static is shown. 0 is the exact picture.",
    ),
    field(
        "denoise_on_gpu",
        Kind::Flag,
        "Whether denoise_static uses the graphics card, if it can, instead of the processor.",
    ),
    field(
        "seed",
        Kind::Whole(0, 9999),
        "Chooses another pattern of noise.",
    ),
    field(
        "bounces",
        Kind::Whole(0, 32),
        "How often light may bounce, in all. 0 is only direct light.",
    ),
    field(
        "diffuse",
        Kind::Whole(0, 32),
        "How often light may bounce off matte surfaces.",
    ),
    field(
        "glossy",
        Kind::Whole(0, 32),
        "How often light may be reflected by shiny surfaces.",
    ),
    field(
        "caustics",
        Kind::Flag,
        "Bright patterns where shiny things reflect light onto matte ones. They cause noise.",
    ),
    field(
        "filter",
        Kind::Number(0.0, 10.0),
        "Blurs reflections that are only seen by way of a matte surface, for less noise. 0 is off.",
    ),
    field(
        "direct_limit",
        Kind::Number(0.0, 100.0),
        "The most direct light that one sample may add. 0 is no limit.",
    ),
    field(
        "indirect_limit",
        Kind::Number(0.0, 100.0),
        "The most light that one sample may add after a bounce, against bright dots. 0 is no limit.",
    ),
];

impl Kind {
    fn schema(&self) -> Value {
        match self {
            Self::Text => json!({ "type": "string" }),
            Self::Flag => json!({ "type": "boolean" }),
            Self::Choice(names) => json!({ "type": "string", "enum": names }),
            Self::Path => json!({ "type": ["string", "null"] }),
            Self::Shape => {
                let names: Vec<_> = SHAPES.iter().map(|(_, shape)| shown(shape)).collect();
                json!({ "type": "string", "enum": names })
            }
            Self::Material => json!({ "type": ["string", "null"] }),
            Self::Body => json!({ "type": "string", "enum": BODIES }),
            Self::Filmback => {
                let names = FILMBACKS.map(|(filmback, ..)| shown(&filmback));
                json!({ "type": "string", "enum": names })
            }
            Self::Color => Self::Numbers(3, 0.0, 1.0).schema(),
            Self::Number(low, high) => {
                json!({ "type": "number", "minimum": shown(low), "maximum": shown(high) })
            }
            Self::Whole(low, high) => {
                json!({ "type": "integer", "minimum": low, "maximum": high })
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
            Self::Choice(names) => {
                let known = value.as_str().is_some_and(|name| names.contains(&name));
                (known, format!("one of {}", names.join(", ")))
            }
            Self::Path => (
                value.is_string() || value.is_null(),
                "a file or null".into(),
            ),
            Self::Shape => {
                let names = SHAPES.map(|(_, shape)| shown(&shape));
                let texts: Vec<_> = names.iter().filter_map(Value::as_str).collect();
                (
                    names.contains(value),
                    format!("one of {}", texts.join(", ")),
                )
            }
            // `with_ids` looked up the name.
            Self::Material => (value.is_u64() || value.is_null(), "a name or null".into()),
            Self::Body => {
                let known = value.as_str().is_some_and(|name| BODIES.contains(&name));
                (known, format!("one of {}", BODIES.join(", ")))
            }
            Self::Filmback => {
                let known = serde_json::from_value::<Filmback>(value.clone()).is_ok();
                let names = FILMBACKS.map(|(filmback, ..)| shown(&filmback).to_string());
                (known, format!("one of {}", names.join(", ")))
            }
            Self::Color => return Self::Numbers(3, 0.0, 1.0).check(value),
            Self::Number(low, high) => (
                within(value, *low, *high),
                format!("a number from {low} to {high}"),
            ),
            Self::Whole(low, high) => {
                let number = value.as_u64();
                let fits =
                    number.is_some_and(|n| (u64::from(*low)..=u64::from(*high)).contains(&n));
                (fits, format!("a whole number from {low} to {high}"))
            }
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

fn paths_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": "object", "properties": properties(PATHS), "additionalProperties": false })
}

fn world_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": "object", "properties": properties(WORLD), "additionalProperties": false })
}

/// The properties that can have keys, by their names in `OBJECT`.
const ANIMATED: [(&str, Property); 9] = [
    ("position", Property::Location),
    ("rotation", Property::Rotation),
    ("scale", Property::Scale),
    ("color", Property::Color),
    ("roughness", Property::Rough),
    ("glow", Property::Glow),
    ("power", Property::Power),
    ("reach", Property::Reach),
    ("sound", Property::Sound),
];

fn shape_schema(_: &mut SchemaGenerator) -> Schema {
    let shapes = SHAPES.iter().map(|(_, shape)| *shape);
    let shapes: Vec<_> = shapes.chain([Shape::Model]).collect();
    json_schema!({ "type": "string", "enum": shapes })
}

fn animated_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": "string", "enum": ANIMATED.map(|(name, _)| name) })
}

/// The property with this name, and what it can be.
fn animated(name: &str) -> Result<(Property, &'static Kind), String> {
    if name == "sound" {
        // Its keys have names instead of values.
        return Ok((Property::Sound, &Kind::Text));
    }
    let known = ANIMATED.iter().find(|(known, _)| *known == name);
    let field = OBJECT.iter().find(|field| field.name == name);
    known
        .zip(field)
        .map(|((_, property), field)| (*property, &field.kind))
        .ok_or_else(|| {
            let names = ANIMATED.map(|(name, _)| name).join(", ");
            format!("{name:?} can't have keys, only {names}")
        })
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

/// The properties of an object as they are in the document, where materials have numbers.
fn with_ids(document: &Document, changes: &JsonObject) -> Result<JsonObject, String> {
    let mut changes = changes.clone();
    if let Some(material) = changes.get_mut("material") {
        *material = match material {
            Value::Null => Value::Null,
            Value::String(name) => find_material(document, name)?.into(),
            other => return Err(format!("material should be a name or null, not {other}")),
        };
    }
    Ok(changes)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Nothing {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetScene {
    /// Only objects with this in their name.
    search: Option<String>,
    /// Only objects with this shape.
    #[schemars(schema_with = "shape_schema")]
    #[serde(default)]
    shape: Option<Shape>,
    /// Only objects whose position is at most `within` meters from here.
    near: Option<[f32; 3]>,
    /// In meters. 10 if left out.
    within: Option<f32>,
    /// How many of them to leave out at the start, to get the next part of a long list.
    #[serde(default)]
    skip: usize,
    /// Only these parts of the answer, such as objects, world, materials, sounds or selected, which saves a lot
    /// of reading in a large project. Everything if left out.
    #[serde(default)]
    parts: Vec<String>,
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
    /// In pixels, from 64 to 1920. 960 if left out, or 540 for an `asset`.
    width: Option<u32>,
    /// In pixels, from 64 to 1080. 540 if left out, or what fits the camera, which can make the
    /// picture narrower too.
    height: Option<u32>,
    /// The name of a camera in the scene to look through.
    camera: Option<String>,
    /// Where to look from. Needs a target.
    position: Option<[f32; 3]>,
    /// The point in the middle of the picture. Needs a position.
    target: Option<[f32; 3]>,
    /// In seconds, to see things move: how long the game has played, or the time in the clip. What
    /// the editor shows now if left out. Up to 60 for the game if something falls or has a script.
    time: Option<f32>,
    /// Takes a picture at each of these times instead, up to 8, to see how something moves: a jump, an explosion or
    /// an animation.
    #[serde(default)]
    times: Vec<f32>,
    /// The name of a material, a model or a reusable object of the assets, to see only that: a material on a ball,
    /// and the others from the front, or from `position`.
    asset: Option<String>,
    /// Keys that are held while the game plays until that time, for its scripts. Needs a time.
    #[serde(default)]
    keys: Vec<Held>,
    /// The same for the sticks of a controller.
    #[serde(default)]
    sticks: Vec<HeldStick>,
    /// How the mouse moves until then, to look around and aim. Needs a time.
    #[serde(default)]
    mouse: Vec<MouseMove>,
    /// The name of an animation clip to show. Without it, a time shows the game.
    clip: Option<String>,
    /// Follows this many paths of light for each pixel, from 1 to 256, which shows light that
    /// bounces. 64 gives a good idea. Slow. Needs a graphics card that can trace
    /// rays, or the device `cpu`.
    path_traced_samples: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RenderCameras {
    /// The names of the cameras. All of them if left out.
    #[serde(default)]
    cameras: Vec<String>,
    /// In pixels, from 16 to 8192. 1920 if left out. The height follows from the
    /// filmback, and is half the width for a camera with `panorama`.
    width: Option<u32>,
    /// Follows this many paths of light for each pixel, from 1 to 16384. 1024 looks clean. Drawn
    /// like in the game if left out, which is much faster. Cameras with `panorama` are always path
    /// traced, with 1024 if left out.
    path_traced_samples: Option<u32>,
    /// What the files are called, without an ending, with {scene}, {camera}, {width} and {height} for these. A name that is
    /// taken gets a number. {scene}_{camera} if left out.
    file_names: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AimCamera {
    /// The name of the camera.
    camera: String,
    /// Where to put it. It stays where it is if left out.
    position: Option<[f32; 3]>,
    /// The point to look at.
    target: Option<[f32; 3]>,
    /// The name of an object to look at, instead of a target.
    object: Option<String>,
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

/// Which list the folders sort.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum FolderList {
    Objects,
    /// Materials, images, models, HDRIs, scripts, reusable objects, sounds, attenuations and screens.
    Assets,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum FolderChange {
    Add,
    Rename,
    Delete,
    Move,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ChangeFolders {
    list: FolderList,
    action: FolderChange,
    /// The folder to add, rename or delete, or to move into. Without it, move takes the items out
    /// of their folder.
    folder: Option<String>,
    /// For rename.
    new_name: Option<String>,
    /// For move, and for add to put them in right away: names of objects, or of materials, images, models, HDRIs, reusable objects, sounds, attenuations and scripts such as door.rs.
    #[serde(default)]
    items: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ImportModel {
    /// A .gltf, .glb, .fbx, .hdr or .exr file on this computer: its full path, or only its name if it is
    /// in the folder that list_scenes gives.
    file: Option<PathBuf>,
    /// Several files at once, instead of `file`.
    #[serde(default)]
    files: Vec<PathBuf>,
    /// What it is called in the assets, for a single file. Made from the name of the file if left out.
    name: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PlaceModel {
    /// The name that import_model gave it, as in the files of get_scene.
    model: String,
    /// Where the first of its objects goes. The others stay as far from it as in the file. On the
    /// floor in the middle of the view if left out.
    position: Option<[f32; 3]>,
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
    set: Option<JsonObject>,
    /// Turns the sun to the brightest place of the sky's HDRI, after `set`.
    match_sun: Option<bool>,
    /// Turns the sun to where it really is at a place and a time, after `set`. What is left out stays as it
    /// was. Use it with the physical sky, so that the light fits. The sun keeps the place and the time
    /// until sun_height or sun_direction is set.
    sun_at: Option<SunAt>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SunAt {
    /// A large city, such as Berlin. Instead of latitude, longitude and utc_offset.
    city: Option<String>,
    /// In degrees north of the equator.
    latitude: Option<f32>,
    /// In degrees east of Greenwich.
    longitude: Option<f32>,
    /// How many hours the clocks are ahead of UTC, with summer time.
    utc_offset: Option<f32>,
    /// Year, month and day.
    date: Option<[i16; 3]>,
    /// What the clocks show, in hours: 15.5 is half past three in the afternoon.
    hour: Option<f32>,
    /// Where north is in the scene, in degrees clockwise from -z as seen from above.
    north: Option<f32>,
}

/// Takes over what is given, or says what is wrong with it.
fn daylight_with(known: Option<&Daylight>, given: SunAt) -> Result<Daylight, String> {
    let mut daylight = known.cloned().unwrap_or_default();
    if let Some([year, month, day]) = given.date {
        let small = |number: i16| i8::try_from(number).unwrap_or(0);
        (daylight.year, daylight.month, daylight.day) = (year, small(month), small(day));
    }
    daylight.hour = given.hour.unwrap_or(daylight.hour);
    daylight.north = given.north.unwrap_or(daylight.north);
    let place = [given.latitude, given.longitude, given.utc_offset];
    if let Some(name) = given.city {
        if place.iter().any(Option::is_some) {
            return Err("Give either a city or latitude, longitude and utc_offset.".into());
        }
        if city(&name).is_none() {
            let names = CITIES.map(|(name, ..)| name).join(", ");
            return Err(format!(
                "Give its latitude, longitude and utc_offset, or one of {names}."
            ));
        }
        daylight.go_to(&name);
    } else if place.iter().any(Option::is_some) {
        daylight.leave_city();
        let [latitude, longitude, offset] = place;
        daylight.latitude = latitude.unwrap_or(daylight.latitude);
        daylight.longitude = longitude.unwrap_or(daylight.longitude);
        daylight.utc_offset = offset.unwrap_or(daylight.utc_offset);
    }
    daylight.check().map_err(|error| format!("This {error}."))?;
    Ok(daylight)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddClip {
    /// What it is called.
    name: String,
    /// In seconds, up to an hour. 2 if left out.
    length: Option<f32>,
    /// Starts again at its end. True if left out.
    repeats: Option<bool>,
    /// Starts when the game does. True if left out.
    in_game: Option<bool>,
    #[serde(default)]
    keys: Vec<NewKey>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ChangeClip {
    /// The name of the clip.
    clip: String,
    /// What it should be called.
    name: Option<String>,
    /// In seconds. No key can be after the end.
    length: Option<f32>,
    /// Starts again at its end.
    repeats: Option<bool>,
    /// Starts when the game does.
    in_game: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteClip {
    /// The name of the clip.
    clip: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetKeys {
    /// The name of the clip.
    clip: String,
    keys: Vec<NewKey>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NewKey {
    /// The name of the object.
    object: String,
    #[schemars(schema_with = "animated_schema")]
    property: String,
    /// In seconds from the start of the clip, in steps of 0.05.
    time: f32,
    /// What the property is then: a number, or a list of three. An object turns the way that its
    /// angles say, so 0 to 360 is a full turn.
    /// For sound, it is the name of a sound of the assets that plays at this time.
    #[schemars(schema_with = "value_schema")]
    value: Value,
    /// How loud a sound is, from 0 to 4. 1 if left out.
    volume: Option<f32>,
    /// How it goes on to the next key: smooth slows down at each end, linear is always as fast, and
    /// hold stays and then jumps. Smooth if left out.
    #[schemars(schema_with = "easing_schema")]
    #[serde(default)]
    easing: Easing,
}

fn value_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": ["number", "array", "string"],
        "items": { "type": "number" },
        "minItems": 3,
        "maxItems": 3,
    })
}

fn easing_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": "string", "enum": Easing::ALL })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteKeys {
    /// The name of the clip.
    clip: String,
    keys: Vec<OldKey>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OldKey {
    /// The name of the object.
    object: String,
    #[schemars(schema_with = "animated_schema")]
    property: String,
    /// In seconds. All keys of the property in this clip if left out.
    time: Option<f32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ShowAnimation {
    /// The name of the clip.
    clip: String,
    /// In seconds. The start if left out.
    #[serde(default)]
    time: f32,
    /// Plays it from there in the viewport, instead of showing one moment.
    #[serde(default)]
    play: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SelectObjects {
    /// Their names. The Inspector shows the last one. Selects nothing if left out.
    #[serde(default)]
    objects: Vec<String>,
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
    /// The name of a camera to look through. The person then moves that camera with the view,
    /// until move_camera is used in another way.
    pilot: Option<String>,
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
    /// Starts, or goes on after a pause. Ends a static picture.
    Play,
    /// Starts the whole game, from the first scene. Stop comes back to the scene that is open now.
    #[serde(rename = "play_from_first")]
    PlayFromFirst,
    Pause,
    /// Goes on by a sixtieth of a second, then pauses.
    Step,
    Stop,
}

/// `Mode`, as tools call it.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Drawing {
    Realtime,
    PathTraced,
    Static,
}

impl Drawing {
    fn of(mode: Mode) -> Self {
        match mode {
            Mode::Realtime => Self::Realtime,
            Mode::PathTraced => Self::PathTraced,
            Mode::Static => Self::Static,
        }
    }

    fn mode(self) -> Mode {
        match self {
            Self::Realtime => Mode::Realtime,
            Self::PathTraced => Mode::PathTraced,
            Self::Static => Mode::Static,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ViewSettings {
    /// A preset (low, medium, high, ultra, cinematic), or techniques such as high-sky or none+sun+scale50.
    /// A wrong name is answered with all of them, and get_scene has the current choice. dlss, dlssauto
    /// and frames2 to frames6 only do something in programs built with NVIDIA DLSS, on graphics cards that have it. A
    /// preset alone leaves them as they are. With `vsync`, fewer frames are made up where the screen
    /// shows too few for them: 60 Hz allow 2, and 120 Hz allow 4.
    quality: Option<String>,
    /// realtime and static use the techniques. path_traced follows light as it bounces, also while the scene
    /// moves. static pauses the game, and only draws the scene again when something changes.
    mode: Option<Drawing>,
    /// How path-traced pictures are made, also those of take_picture. But for the method, it works
    /// like Cycles in Blender.
    #[serde(default)]
    #[schemars(schema_with = "paths_schema")]
    path_tracing: JsonObject,
    /// Lines on the floor.
    grid: Option<bool>,
    /// Whether dragging an object moves it in steps.
    snapping: Option<bool>,
    /// Whether the frame rate is shown over the scene, with the times that the processor (CPU, its
    /// main thread without waiting) and the graphics card (GPU) work on a picture, and the memory that
    /// is used. Only these times tell what a setting costs while `vsync` is on. With frames2 or more, the
    /// frame rate counts made-up pictures, "drawn" those without, and GPU leaves out making them up. Path Traced always
    /// shows the samples of the picture instead of the frame rate.
    show_frame_rate: Option<bool>,
    /// How fast W A S D move the person's view, in meters per second. 4 is usual, and a landscape of
    /// many kilometers needs more.
    camera_speed: Option<f32>,
    /// How much the mouse wheel, two fingers on a trackpad and pinching move the person's view, from
    /// 0.1 to 10. 1 is usual, and 2 twice as much.
    scroll_speed: Option<f32>,
    /// Whether every picture waits for the screen, which limits the frame rate. On by default.
    vsync: Option<bool>,
    /// Whether lamps, the sun and fire are brighter than white on the person's screen. Only does something
    /// where `hdr_possible` in get_scene is true, and pictures of the scene don't change. Not with
    /// frames2 or more in realtime. Off by default.
    hdr: Option<bool>,
    /// How many times as bright as white they get at most, from 1 to 8. 0 lets the screen decide.
    hdr_limit: Option<f32>,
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
    /// What it starts from: Empty, Architecture (a furnished house with cameras, to render and walk
    /// through), Third Person Game or First Person Game (levels that can be played, with their scripts). All
    /// but Empty need `name` too. Empty if left out.
    template: Option<String>,
    /// Saves the project under this name, in a new folder with this name beside that of the open project. It
    /// never replaces one that is there.
    name: Option<String>,
    /// Loses unsaved changes to all scenes of the open project for good. Ask the person first.
    #[serde(default)]
    discard_changes: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OpenScene {
    /// The name of a project from `files` in list_scenes, or the whole path of one that was used before.
    /// Also a file from `unsaved_work` in list_scenes: that goes on with it, and it has to be saved.
    file: Option<String>,
    /// The name of an example, instead of a file.
    example: Option<String>,
    /// Opens a copy of the example, which can be changed.
    #[serde(default)]
    edit_copy: bool,
    /// Loses unsaved changes to all scenes of the open project for good. Ask the person first.
    #[serde(default)]
    discard_changes: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum SceneChange {
    Add,
    Open,
    Duplicate,
    Rename,
    Delete,
    /// Gives it another place in the row, which is the order that next_scene in scripts follows.
    Move,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ChangeScenes {
    action: SceneChange,
    /// For move: where it goes. 1 is the first.
    place: Option<usize>,
    /// The scene, for everything except add. Without it, the open one.
    scene: Option<String>,
    /// For rename, and if you like for add and duplicate. A name that is taken gets a number.
    new_name: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SaveScene {
    /// Saves it as another project with this name, in a new folder beside that of the open one. Without
    /// it, the project's own file.
    file: Option<String>,
    /// Replaces another scene that has this name already. Ask the person first.
    #[serde(default)]
    replace: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExportGame {
    /// What the game is called. An empty text calls it like the project.
    name: Option<String>,
    /// A PNG or JPEG picture in the folder of the project, for the program. An empty text takes the logo of
    /// Maximus again.
    icon: Option<String>,
    /// Who makes the game. Together with the name, it says where players' settings are kept.
    developer: Option<String>,
    /// Up to three numbers, such as 1.0 or 1.2.5.
    version: Option<String>,
    /// The quality that it starts with: low, medium, high, ultra or cinematic, or an empty text for what the
    /// editor shows now, which is usual. Players can change it.
    quality: Option<String>,
    /// It starts in full screen, which is usual, or in a window.
    full_screen: Option<bool>,
}

/// Why nothing can be changed now.
pub fn needs_editing(editor: &Editor) -> Result<(), String> {
    needs_scene(editor)?;
    if editor.example.is_some() {
        Err("An example can't be changed. Open a copy: open_scene with edit_copy.".into())
    } else if editor.play != Play::Stopped {
        Err("The scene is playing. Stop it first: play with the action stop.".into())
    } else {
        needs_no_rendering(editor)
    }
}

/// The pictures would show something else from one moment to the next.
fn needs_no_rendering(editor: &Editor) -> Result<(), String> {
    if editor.pictures.is_drawing() {
        return Err("Pictures are being rendered. Wait for them, or use stop_rendering.".into());
    }
    Ok(())
}

fn needs_scene(editor: &Editor) -> Result<(), String> {
    if editor.show_start {
        return Err("No scene is open. Use new_scene or open_scene.".into());
    }
    Ok(())
}

/// An example has no names, and the scene from before it is still there.
pub fn needs_list(editor: &Editor) -> Result<(), String> {
    needs_scene(editor)?;
    if editor.example.is_some() {
        return Err(
            "The objects of an example have no names. Open a copy: open_scene with \
                    edit_copy."
                .into(),
        );
    }
    Ok(())
}

/// Adds objects and returns their names. The person's selection stays as it is.
pub fn add(editor: &mut Editor, objects: Vec<Object>) -> Vec<String> {
    let first = editor.document.objects.len();
    editor.document.add(objects);
    let added = editor.document.objects[first..].iter();
    added.map(|object| object.name.clone()).collect()
}

fn may_close(editor: &Editor, discard: bool) -> Result<(), String> {
    needs_no_rendering(editor)?;
    if editor.is_unsaved() && !discard {
        return Err(
            "The open project has unsaved changes in one or more of its scenes. Save it, or ask the person if they can be \
                    lost and use discard_changes."
                .into(),
        );
    }
    Ok(())
}

/// The place of an object in the list.
pub fn find(editor: &Editor, name: &str) -> Result<usize, String> {
    needs_list(editor)?;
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

pub fn find_all(editor: &Editor, names: &[String]) -> Result<Vec<usize>, String> {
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

/// A camera of the scene, by its name.
fn find_camera(editor: &Editor, name: &str) -> Result<usize, String> {
    let place = find(editor, name)?;
    match editor.document.objects[place].shape {
        Shape::Camera => Ok(place),
        _ => Err(format!("{name:?} is not a camera.")),
    }
}

/// A few names, for a sentence.
pub fn named(names: &[String]) -> String {
    match names {
        [name] => name.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, ..] => format!("{first} and {} others", names.len() - 1),
        [] => "nothing".into(),
    }
}

pub fn point(numbers: [f32; 3]) -> Result<Vec3, String> {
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
    let idle: BTreeMap<_, _> = (editor.idle.iter().map(|(name, _)| *name))
        .filter_map(|name| Some((name, editor.why_idle(name)?)))
        .collect();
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
            "quality": editor.settings.to_string(),
            "mode": Drawing::of(editor.mode()),
            "can_path_trace": editor.can_path_trace,
            "path_tracing": shown(&editor.path_settings),
            // Techniques that can't change the picture of this scene, and why.
            "idle_techniques": idle,
            "devices": { "gpu": editor.devices.gpu, "cpu": editor.devices.cpu },
            "grid": editor.show_grid,
            "snapping": editor.snapping,
            "frame_rate": editor.frame_rate.text().filter(|_| !editor.is_path_tracing()),
            "path_traced_samples": editor
                .path_samples
                .filter(|_| editor.is_path_tracing())
                .map(|(samples, enough)| json!({ "samples": samples, "samples_needed": enough })),
            "memory": editor.memory.text().filter(|_| editor.show_frame_rate),
            "shows_frame_rate": editor.show_frame_rate,
            "vsync": editor.vsync,
            "hdr": editor.hdr,
            "hdr_limit": editor.hdr_limit.unwrap_or(0.0),
            "hdr_possible": editor.can_hdr,
            "camera_speed": shown(&editor.walk.speed),
            "scroll_speed": shown(&editor.walk.scrolling),
        },
    });
    if let Err(note) = editable {
        answer["note"] = note.into();
    }
    if let Some(camera) = editor.piloted().and_then(|place| editor.camera_at(place)) {
        answer["camera"]["pilots"] = camera.name.into();
    }
    if editor.pictures.is_drawing() {
        let (samples, enough) = editor.pictures.progress;
        answer["rendering"] = json!({
            "pictures": editor.pictures.names.len(),
            "finished": editor.pictures.shots.len(),
            "samples": samples,
            "samples_needed": enough,
        });
    }
    // An example is written in code, and has no such lists.
    if editor.example.is_none() {
        answer["scene"] = json!(editor.document.name);
        answer["scenes"] = json!(scene_names(editor));
        let search = given.search.unwrap_or_default().to_lowercase();
        let near = given.near.map(point).transpose()?;
        let within = given.within.unwrap_or(10.0);
        let objects = editor.document.objects.iter();
        let found: Vec<_> = objects
            .filter(|object| object.name.to_lowercase().contains(&search))
            .filter(|object| given.shape.is_none_or(|shape| object.shape == shape))
            .filter(|object| near.is_none_or(|near| object.position.distance(near) <= within))
            .collect();
        let listed = found.iter().skip(given.skip).take(PAGE).map(|object| {
            let mut value = json!({
                "name": object.name,
                "shape": object.shape,
                "position": shown(&object.position),
            });
            if object.mesh.is_some() {
                value["mesh"] = true.into();
            }
            if object.hidden {
                value["hidden"] = true.into();
            }
            value
        });
        let listed: Vec<_> = listed.collect();
        let end = given.skip + listed.len();
        answer["world"] = shown(&editor.document.lighting());
        let clips = editor.document.clips.iter().map(|clip| {
            json!({
                "name": clip.name,
                "length": shown(&clip.length),
                "repeats": clip.repeats,
                "in_game": clip.in_game,
            })
        });
        answer["clips"] = clips.collect();
        [answer["materials"], answer["images"]] = overview(&editor.document);
        answer["files"] = files_of(&editor.document);
        let mut sounds = shown_sounds(&editor.document);
        answer["sounds"] = sounds["sounds"].take();
        answer["attenuations"] = sounds["attenuations"].take();
        answer["screens"] = shown_screens(editor);
        answer["mixer"] = shown_mixer(&editor.document.mixer);
        answer["folders"] = folders_of(&editor.document);
        answer["reusable_objects"] = shown_reusables(&editor.document);
        let selected = editor.selected_objects().take(PAGE);
        answer["selected"] = selected.map(|object| object.name.clone()).collect();
        answer["selected_count"] = editor.selected.len().into();
        answer["object_count"] = found.len().into();
        answer["objects"] = listed.into();
        if end < found.len() {
            answer["more"] = format!("Use skip {end} for the next ones.").into();
        }
        if let Some(measured) = editor.measured {
            // What the person pointed at with the Measure tool.
            answer["measured_by_person"] = json!({
                "from": shown(&measured.from),
                "to": measured.to.map(|to| shown(&to)),
                "meters": measured.to.map(|to| shown(&measured.from.distance(to))),
            });
        }
    }
    if !given.parts.is_empty() {
        let all = answer.as_object_mut().ok_or("There is no answer.")?;
        if let Some(wrong) = given.parts.iter().find(|part| !all.contains_key(*part)) {
            // These are only there at times.
            if !["more", "rendering", "measured_by_person", "note"].contains(&wrong.as_str()) {
                let names: Vec<_> = all.keys().map(String::as_str).collect();
                return Err(format!(
                    "There is no part {wrong:?}, only {}.",
                    names.join(", ")
                ));
            }
        }
        all.retain(|name, _| {
            given.parts.contains(name)
                || name == "more" && given.parts.iter().any(|part| part == "objects")
        });
    }
    Ok(Outcome::Tell(answer))
}

/// What is in each folder, or the first of it.
fn folders_of(document: &Document) -> Value {
    let objects = document.object_folders.iter().map(|folder| {
        let inside = (document.objects.iter())
            .filter(|object| object.folder.as_ref() == Some(folder))
            .map(|object| object.name.as_str());
        (folder.clone(), json!(inside.take(PAGE).collect::<Vec<_>>()))
    });
    let assets = document.asset_folders.iter().map(|folder| {
        let named = |own: &Option<String>, name: &str| {
            (own.as_ref() == Some(folder)).then(|| name.to_string())
        };
        let materials = document.materials.iter();
        let materials = materials.filter_map(|known| named(&known.folder, &known.name));
        let images = document.images.iter();
        let images = images.filter_map(|known| named(&known.folder, &known.name));
        let files = document.files.iter();
        let files = files.filter_map(|known| named(&known.folder, &known.name));
        let reusables = document.reusables.iter();
        let reusables = reusables.filter_map(|known| named(&known.folder, &known.name));
        let sounds = document.sounds.iter();
        let sounds = sounds.filter_map(|known| named(&known.folder, &known.name));
        let attenuations = document.attenuations.iter();
        let attenuations = attenuations.filter_map(|known| named(&known.folder, &known.name));
        let code = document.scripts.iter();
        let code = code.filter_map(|known| named(&known.folder, &known.file()));
        let inside = materials.chain(images).chain(files).chain(reusables);
        let screens = document.screens.iter();
        let screens = screens.filter_map(|known| named(&known.folder, &known.name));
        let inside = inside
            .chain(sounds)
            .chain(attenuations)
            .chain(code)
            .chain(screens);
        (folder.clone(), json!(inside.take(PAGE).collect::<Vec<_>>()))
    });
    json!({
        "objects": objects.collect::<JsonObject>(),
        "assets": assets.collect::<JsonObject>(),
    })
}

fn change_folders(editor: &mut Editor, given: ChangeFolders) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let kind = match given.list {
        FolderList::Objects => FolderKind::Objects,
        FolderList::Assets => FolderKind::Assets,
    };
    if !given.items.is_empty()
        && matches!(given.action, FolderChange::Rename | FolderChange::Delete)
    {
        return Err("Only add and move take items. Nothing was changed.".into());
    }
    let mut folder = given.folder;
    let named = || folder.clone().ok_or("This needs a folder.");
    let mut document = editor.document.clone();
    match given.action {
        FolderChange::Add => {
            // It gets another name if this one is taken.
            folder = document.change_folders(&FolderAct::Add(kind, named()?))?;
        }
        FolderChange::Rename => {
            let new = given.new_name.ok_or("This needs a new_name.")?;
            document.change_folders(&FolderAct::Rename(kind, named()?, new))?;
        }
        FolderChange::Delete => {
            document.change_folders(&FolderAct::Delete(kind, named()?))?;
        }
        FolderChange::Move => {}
    }
    match given.action {
        FolderChange::Rename | FolderChange::Delete => {}
        FolderChange::Add | FolderChange::Move => {
            for name in &given.items {
                let act = match kind {
                    FolderKind::Objects => {
                        FolderAct::MoveObjects(vec![find(editor, name)?], folder.clone())
                    }
                    FolderKind::Assets => {
                        let asset = find_material(&document, name).map(Asset::Material);
                        let asset = asset.or_else(|error| {
                            let mut images = document.images.iter();
                            let image = images.find(|image| image.name == *name);
                            let image = image.map(|image| Asset::Image(image.id));
                            let file = || find_file(&document, name).ok().map(Asset::File);
                            let code = || code_asset(&document, name);
                            let reusable = || reusable_asset(&document, name);
                            let sound = || sound_asset(&document, name);
                            let screen = || screen_asset(&document, name);
                            let asset = image.or_else(file).or_else(code).or_else(sound);
                            let asset = asset.or_else(screen);
                            asset.or_else(reusable).ok_or(error)
                        })?;
                        FolderAct::MoveAsset(asset, folder.clone())
                    }
                };
                document.change_folders(&act)?;
            }
        }
    }
    editor.document = document;
    let answer = folders_of(&editor.document);
    Ok(Outcome::Done("Changed folders".into(), answer))
}

fn get_objects(editor: &mut Editor, given: Objects) -> Result<Outcome, String> {
    needs_scene(editor)?;
    let places = find_all(editor, &given.objects)?;
    let objects = places.into_iter().map(|place| {
        let object = &editor.document.objects[place];
        let mut value = shown(&Object {
            mesh: None,
            ..object.clone()
        });
        // All of its points would be far too much to read.
        if let Some(mesh) = &object.mesh {
            value["mesh"] = json!({ "points": mesh.points.len(), "faces": mesh.faces.len() });
        }
        value["keys"] = keys_of(editor, object);
        value["scripts"] = shown_scripts(editor, place);
        value["reusable"] = shown_source(&editor.document, object).unwrap_or(Value::Null);
        let material = object.material;
        value["material"] = material.map_or(Value::Null, |id| material_name(&editor.document, id));
        if let Some(value) = value.as_object_mut() {
            value.remove("tracks");
            value.remove("sky");
            value.remove("animator");
            value.remove("sound");
            value.remove("attached");
            if let Some(attached) = shown_attached(object) {
                value.insert("attached".into(), attached);
            }
            if let Some(sound) = shown_object_sound(&editor.document, object) {
                value.insert("sound".into(), sound);
            }
            if let Some(character) = shown_character(editor, object) {
                value.insert("character".into(), character);
            }
            for name in ["terrain", "volume"] {
                value.remove(name);
            }
            if let Some(particles) = shown_particles(object) {
                value.insert("particles".into(), particles);
            }
            if let Some(scenery) = shown_scenery(object) {
                let is_volume = object.shape == Shape::Volume;
                let name = if is_volume { "volume" } else { "terrain" };
                value.insert(name.into(), scenery);
                value.retain(|name, _| {
                    let name = name.as_str();
                    !is_volume
                        || ["shape", "volume"].contains(&name)
                        || FOR_GENERATORS.contains(&name)
                });
            }
            if object.shape == Shape::Sound {
                value.retain(|name, _| {
                    let name = name.as_str();
                    ["shape", "sound", "keys"].contains(&name) || FOR_GENERATORS.contains(&name)
                });
            }
            if let Some(generation) = shown_generation(editor, object) {
                value.insert("generation".into(), generation);
                value.retain(|name, _| {
                    let name = name.as_str();
                    ["shape", "generation", "keys"].contains(&name)
                        || FOR_GENERATORS.contains(&name)
                });
            }
            let useless: &[&str] = match object.shape {
                Shape::Model => &NOT_FOR_MODELS,
                Shape::Camera => &NOT_FOR_CAMERAS,
                Shape::Decal => &NOT_FOR_DECALS,
                Shape::Water => &NOT_FOR_WATER,
                Shape::Terrain => &NOT_FOR_TERRAIN,
                shape if shape.is_particles() => &NOT_FOR_PARTICLES,
                Shape::Sun => &NOT_FOR_SUNS,
                Shape::Sky => &NOT_FOR_SKIES,
                _ => &[],
            };
            value.retain(|name, _| name == "shape" || !useless.contains(&name.as_str()));
            if object.shape != Shape::Camera {
                let lens = [
                    "filmback",
                    "focal_length",
                    "f_stop",
                    "focus",
                    "straight",
                    "panorama",
                ];
                value.retain(|name, _| !lens.contains(&name.as_str()));
            }
        }
        let [low, high] = box_around(editor, object);
        value["box"] = json!({ "low": shown(&low), "high": shown(&high) });
        value
    });
    Ok(Outcome::Tell(objects.collect()))
}

/// The animation of an object, with names instead of numbers.
fn keys_of(editor: &Editor, object: &Object) -> Value {
    let tracks = object.tracks.iter().filter_map(|track| {
        let clip = editor.document.clip(track.clip)?;
        let (name, _) = ANIMATED
            .iter()
            .find(|(_, known)| *known == track.property)?;
        let (_, kind) = animated(name).ok()?;
        let keys = track.keys.iter().map(|key| {
            if track.property == Property::Sound {
                let sound = editor.document.sound(key.value.x as u32);
                let name = sound.map_or("", |sound| &sound.name);
                let volume = shown(&key.value.y);
                return json!({ "time": shown(&key.time), "value": name, "volume": volume });
            }
            let value = match kind {
                Kind::Number(..) => shown(&key.value.x),
                _ => shown(&key.value),
            };
            json!({ "time": shown(&key.time), "value": value, "easing": key.easing })
        });
        Some(json!({ "clip": clip.name, "property": name, "keys": keys.collect::<Vec<_>>() }))
    });
    tracks.collect()
}

/// The lowest and highest x, y and z that an object reaches, before it moves.
pub fn box_around(editor: &Editor, object: &Object) -> [Vec3; 2] {
    let transform = object.transform();
    let points = editor.library.outer_points(object).iter();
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

/// The size of a picture, and the camera that it is seen from, if that isn't the one of the editor.
pub fn seen_from(
    editor: &Editor,
    [width, height]: [Option<u32>; 2],
    camera: Option<&str>,
    (position, target): (Option<[f32; 3]>, Option<[f32; 3]>),
    moves: Moves,
    time: f32,
) -> Result<(UVec2, Option<Camera>), String> {
    let camera = camera.map(|name| find_camera(editor, name)).transpose()?;
    let mut size = UVec2::new(width.unwrap_or(960), height.unwrap_or(540));
    if let (Some(place), None) = (camera, height) {
        let camera = &editor.document.objects[place];
        size.y = camera.picture_height(size.x).max(64);
        if size.y > 1080 && size.x <= 1920 {
            size = UVec2::new((1080.0 * camera.aspect()).round() as u32, 1080);
        }
    }
    if size.cmplt(UVec2::splat(64)).any() || size.x > 1920 || size.y > 1080 {
        return Err("A picture can have from 64 x 64 to 1920 x 1080 pixels.".into());
    }
    let camera = match (view_from(position, target)?, camera) {
        (Some(_), Some(_)) => return Err("Give either a camera or a position.".into()),
        (Some((position, target)), None) => Some(Camera::new(position, target)),
        (None, Some(place)) => {
            let document = &editor.document;
            // It can move like everything else.
            let camera = document.posed(&document.objects[place], moves, time);
            Some(camera.as_camera())
        }
        (None, None) => None,
    };
    Ok((size, camera))
}

/// The most pictures that one call takes.
const MOST_TIMES: usize = 8;

fn take_picture(editor: &mut Editor, given: TakePicture) -> Result<Outcome, String> {
    needs_scene(editor)?;
    let samples = given.path_traced_samples;
    if samples.is_some_and(|samples| !(1..=256).contains(&samples)) {
        return Err("path_traced_samples should be from 1 to 256.".into());
    }
    if samples.is_some() && !editor.can_path_trace {
        return Err(
            "This computer can't trace paths of light. Leave path_traced_samples out.".into(),
        );
    }
    if let Some(asset) = &given.asset {
        return picture_of_asset(editor, asset, &given);
    }
    if given.times.is_empty() {
        let order = one_picture(editor, &given, given.time)?;
        return Ok(Outcome::Draw(vec![order]));
    }
    if given.time.is_some() {
        return Err("Give either a time or times.".into());
    }
    if given.times.len() > MOST_TIMES {
        return Err(format!("One call takes up to {MOST_TIMES} pictures."));
    }
    let orders = given.times.iter().map(|&time| {
        let mut order = one_picture(editor, &given, Some(time))?;
        order.about = format!("{time} s: ");
        Ok::<_, String>(order)
    });
    Ok(Outcome::Draw(orders.collect::<Result<_, _>>()?))
}

/// A picture of something in the assets, without the scene around it.
fn picture_of_asset(
    editor: &mut Editor,
    asset: &str,
    given: &TakePicture,
) -> Result<Outcome, String> {
    needs_list(editor)?;
    let of_scene = given.camera.is_some() || given.clip.is_some() || given.time.is_some();
    if of_scene
        || !given.times.is_empty()
        || !given.keys.is_empty()
        || !given.mouse.is_empty()
        || !given.sticks.is_empty()
    {
        return Err("`asset` goes only with a size, a position with a target, and samples.".into());
    }
    let size = [given.width.or(Some(540)), given.height];
    let view = (given.position, given.target);
    let (size, seen) = seen_from(editor, size, None, view, Moves::Game, 0.0)?;
    let (document, camera) = studio(editor, asset, size.x as f32 / size.y as f32)?;
    let scene = editor.library.scene(&document, Moves::Game);
    // In the same light whatever the scene is drawn with, like the pictures in the Material Editor.
    let settings = Settings::parse("none+sun+sky+culling+shadows+upscaling+subsurface+scale100")?;
    Ok(Outcome::Draw(vec![Order {
        scene,
        frame: Frame {
            camera: seen.unwrap_or(camera),
            time: 0.0,
            settings,
            grid: false,
        },
        size,
        paths: given.path_traced_samples.map(|samples| PathSettings {
            samples,
            ..editor.path_settings
        }),
        about: String::new(),
    }]))
}

fn one_picture(
    editor: &mut Editor,
    given: &TakePicture,
    wanted: Option<f32>,
) -> Result<Order, String> {
    let time = wanted.unwrap_or(match given.clip {
        Some(_) => 0.0,
        None => editor.shown_time(),
    });
    if !(0.0..=1e5).contains(&time) {
        return Err("The time should be from 0 to 100000 seconds.".into());
    }
    let hands = Hands {
        keys: &given.keys,
        mouse: &given.mouse,
        sticks: &given.sticks,
        presses: &[],
    };
    if hands.do_something() && (wanted.is_none() || given.clip.is_some()) {
        return Err(
            "Keys, sticks and the mouse are for the game: give a time, and no clip.".into(),
        );
    }
    let clip = given.clip.as_ref().map(|clip| find_clip(editor, clip));
    let moves = match (clip.transpose()?, wanted) {
        (Some(clip), _) => Some(Moves::Clip(clip)),
        (None, Some(_)) => Some(Moves::Game),
        (None, None) => None,
    };
    let view = (given.position, given.target);
    let (size, camera) = seen_from(
        editor,
        [given.width, given.height],
        given.camera.as_deref(),
        view,
        moves.unwrap_or(editor.moves()),
        time,
    )?;
    let mut ahead = None;
    if wanted.is_some() && given.clip.is_none() && editor.example.is_none() {
        ahead = Some(play_ahead(editor, time, hands, &Watch::default())?);
    }
    let document = &editor.document;
    let mut seen = editor.camera;
    let scene = match (moves, &mut ahead) {
        // Something else than the editor shows, which an example doesn't have.
        (Some(clip @ Moves::Clip(_)), _) => editor.library.scene(document, clip),
        (Some(_), Some(ahead)) => {
            if let Some(error) = ahead.game.as_mut().and_then(Game::take_error) {
                return Err(format!("The game stopped.\n{error}"));
            }
            let physics = ahead.physics.as_ref();
            let library = ahead.library(editor);
            let played = ahead.document(editor);
            let time = ahead.time;
            let characters = ahead.game.as_ref().map(Game::characters);
            let mut scene = library.scene_in_play(played, Moves::Game, physics, characters);
            if let Some(physics) = physics {
                physics.place(&mut scene, time);
                let game = ahead.game.as_ref().filter(|game| game.moves_camera());
                seen = game.map_or(seen, |game| game.camera(physics, time));
            }
            scene
        }
        _ => editor.scene(),
    };
    let mut settings = editor.settings;
    settings.scale = 100;
    Ok(Order {
        scene,
        frame: Frame {
            camera: camera.unwrap_or(seen),
            time,
            settings,
            grid: false,
        },
        size,
        paths: given.path_traced_samples.map(|samples| PathSettings {
            samples,
            ..editor.path_settings
        }),
        about: String::new(),
    })
}

fn render_cameras(editor: &mut Editor, given: RenderCameras) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let mut places = Vec::new();
    for name in &given.cameras {
        let place = find_camera(editor, name)?;
        if !places.contains(&place) {
            places.push(place);
        }
    }
    if given.cameras.is_empty() {
        places = editor.cameras().map(|(place, _)| place).collect();
    }
    if places.is_empty() {
        return Err("The scene has no camera. Add one with add_objects.".into());
    }
    let width = given.width.unwrap_or(1920);
    if !WIDTHS.contains(&width) {
        let (low, high) = (WIDTHS.start(), WIDTHS.end());
        return Err(format!("The width should be from {low} to {high}."));
    }
    let samples = given.path_traced_samples;
    if samples.is_some_and(|samples| !(1..=16384).contains(&samples)) {
        return Err("path_traced_samples should be from 1 to 16384.".into());
    }
    if samples.is_some() && !editor.can_path_trace {
        return Err(
            "This computer can't trace paths of light. Leave path_traced_samples out.".into(),
        );
    }
    let around = |place: &usize| (editor.camera_at(*place)).is_some_and(|camera| camera.panorama);
    if !editor.can_path_trace && places.iter().any(around) {
        return Err(
            "This computer can't trace paths of light, which cameras with panorama need.".into(),
        );
    }
    let folder = folder(editor)?;
    let output = Output {
        folder: folder.to_string_lossy().into_owned(),
        width,
        path_traced: samples.is_some(),
        samples: samples.unwrap_or(Output::default().samples),
        format: match given.file_names {
            Some(names) if names.trim().is_empty() => {
                return Err("`file_names` can't be empty.".into());
            }
            Some(names) => names,
            None => Output::default().format,
        },
        ..Output::default()
    };
    editor.render_like(&places, &output);
    let names: Vec<_> = editor.pictures.names.clone();
    Ok(Outcome::Done(
        format!("Renders from {}", named(&names)),
        json!({ "started": names, "folder": folder }),
    ))
}

fn stop_rendering(editor: &mut Editor, _: Nothing) -> Result<Outcome, String> {
    if !editor.pictures.is_drawing() {
        return Err("Nothing is being rendered.".into());
    }
    editor.run_for_tool(Command::StopRendering);
    Ok(Outcome::Done("Stopped rendering".into(), Value::Null))
}

fn aim_camera(editor: &mut Editor, given: AimCamera) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let place = find_camera(editor, &given.camera)?;
    let target = match (given.target, given.object) {
        (Some(target), None) => point(target)?,
        (None, Some(name)) => {
            let object = &editor.document.objects[find(editor, &name)?];
            let [low, high] = box_around(editor, object);
            (low + high) / 2.0
        }
        _ => return Err("Give either a target or an object to look at.".into()),
    };
    let mut camera = editor.document.objects[place].clone();
    let position = given.position.map(point).transpose()?;
    let position = position.unwrap_or(camera.position);
    if position.distance(target) < 0.01 {
        return Err("The camera is where it should look.".into());
    }
    camera.place_like(&Camera::new(position, target));
    let mut answer = json!({
        "position": shown(&camera.position),
        "rotation": shown(&camera.rotation),
    });
    if !camera.tracks.is_empty() {
        answer["note"] = "It has keys, which it follows instead while their clip plays.".into();
    }
    editor.document.objects[place] = camera;
    Ok(Outcome::Done(format!("Aimed {}", given.camera), answer))
}

fn add_objects(editor: &mut Editor, given: AddObjects) -> Result<Outcome, String> {
    needs_editing(editor)?;
    if given.objects.is_empty() || given.objects.len() > MOST {
        return Err(format!("One call adds from 1 to {MOST} objects."));
    }
    // All of them are read before the first is added, so that a mistake changes nothing.
    let mut objects = Vec::new();
    for (number, properties) in given.objects.iter().enumerate() {
        let object = with_ids(&editor.document, properties);
        let object = object.and_then(|properties| new_object(&properties));
        objects.push(object.map_err(|error| format!("Object {}: {error}", number + 1))?);
    }
    for shape in [Shape::Sun, Shape::Sky] {
        let known = editor.far_object(shape).is_some();
        let new = objects
            .iter()
            .filter(|object| object.shape == shape)
            .count();
        if new > 0 && new + usize::from(known) > 1 {
            let name = shape.name().to_lowercase();
            return Err(format!("A scene has only one {name}."));
        }
    }
    let mut names = Vec::new();
    // Added together, because each call looks at the names of all objects.
    let mut ready = Vec::new();
    for (mut object, properties) in objects.into_iter().zip(&given.objects) {
        if object.shape == Shape::Terrain && !properties.contains_key("material") {
            object.material = Some(editor.landscape_material());
        }
        if !properties.contains_key("position") && !object.shape.is_far() {
            // The place depends on what is there.
            names.extend(add(editor, std::mem::take(&mut ready)));
            if object.shape == Shape::Camera {
                let turn = object.rotation;
                object.place_like(&editor.camera.upright());
                if properties.contains_key("rotation") {
                    object.rotation = turn;
                }
                ready.push(object);
                continue;
            }
            object.position = editor.free_place(&object, None);
            if !matches!(
                object.shape,
                Shape::Lamp | Shape::Decal | Shape::Water | Shape::Generator | Shape::Terrain
            ) {
                let [low, _] = editor.library.corners(&object);
                object.position.y = (-low.y * object.scale.y).max(0.0);
            }
        }
        ready.push(object);
    }
    names.extend(add(editor, ready));
    Ok(Outcome::Done(
        format!("Added {}", named(&names)),
        json!({ "added": names }),
    ))
}

fn new_object(properties: &JsonObject) -> Result<Object, String> {
    let shape = properties.get("shape").ok_or("it needs a shape")?;
    let only_shape = JsonObject::from_iter([("shape".to_string(), shape.clone())]);
    let shape = changed(&Object::default(), OBJECT, &only_shape)?.shape;
    let useless = |name: &&&str| **name != "shape" && properties.contains_key(**name);
    if shape == Shape::Camera
        && let Some(name) = NOT_FOR_CAMERAS.iter().find(useless)
    {
        return Err(format!("{name} does nothing for a camera"));
    }
    only_for_far(shape, properties)?;
    only_for_decals(shape, properties)?;
    let mut object = changed(&Object::new(shape), OBJECT, properties)?;
    fit_light_type(&mut object, LightType::Point, properties);
    can_have_its_material(&object)?;
    Ok(object)
}

/// A lamp that gets another type gets its usual size and direction too, unless it was given them.
fn fit_light_type(object: &mut Object, old: LightType, set: &JsonObject) {
    let given = (object.scale, object.rotation);
    let new = std::mem::replace(&mut object.light_type, old);
    object.set_light_type(new);
    if set.contains_key("scale") {
        object.scale = given.0;
    }
    if set.contains_key("rotation") {
        object.rotation = given.1;
    }
}

fn can_have_its_material(object: &Object) -> Result<(), String> {
    if !object.shape.has_material() && object.material.is_some() {
        return Err(
            "lamps, water, particles, cameras, generators, volumes and sounds have no material"
                .into(),
        );
    }
    Ok(())
}

/// Whether a file has one of these endings.
fn ends_with(path: &Path, endings: &[&str]) -> bool {
    let end = path.extension().unwrap_or_default();
    endings.iter().any(|known| end.eq_ignore_ascii_case(known))
}

/// The models and HDRIs of the scene, for get_scene.
fn files_of(document: &Document) -> Value {
    let files = document.files.iter().map(|known| {
        json!({
            "name": known.name,
            "kind": known.kind,
            "file": known.file,
            "used_by": document.file_users(known.id).len(),
        })
    });
    files.collect()
}

/// A model or an HDRI by its name, or by its path if an image has the same name.
pub fn find_file(document: &Document, name: &str) -> Result<u32, String> {
    let is_it = |known: &&Arc<FileAsset>| known.name == name || known.file == Path::new(name);
    let known = document.files.iter().find(is_it);
    let known = known.map(|known| known.id);
    known.ok_or_else(|| format!("No model or HDRI is called {name:?}. import_model adds one."))
}

/// The file of something in the assets, which is named like there or by its path.
pub fn asset_file(editor: &Editor, kind: FileKind, named: &Path) -> Result<PathBuf, String> {
    let path = match named.is_absolute() {
        true => named.into(),
        false => folder(editor)?.join(named),
    };
    let path = std::path::absolute(path).map_err(|error| error.to_string())?;
    let mut known = editor.document.files_of_kind(kind);
    let known = known.find(|known| known.file == path || Path::new(&known.name) == named);
    let known = known.map(|known| known.file.clone());
    known.ok_or_else(|| {
        format!(
            "{} is not in the assets of the scene. Import it first, with import_model.",
            named.display()
        )
    })
}

fn import_model(editor: &mut Editor, given: ImportModel) -> Result<Outcome, String> {
    needs_editing(editor)?;
    import_each(
        editor,
        given.file,
        given.files,
        given.name,
        import_one_model,
    )
}

/// Imports one file, or several: then those that work are there, and the answer says what is wrong with the
/// others.
pub fn import_each(
    editor: &mut Editor,
    file: Option<PathBuf>,
    files: Vec<PathBuf>,
    name: Option<String>,
    import: fn(&mut Editor, PathBuf, Option<String>) -> Result<Outcome, String>,
) -> Result<Outcome, String> {
    let files = match (file, files.is_empty()) {
        (Some(file), true) => return import(editor, file, name),
        (None, false) if name.is_none() => files,
        (None, false) => return Err("`name` is for a single `file`.".into()),
        _ => return Err("Give either `file` or `files`.".into()),
    };
    let (mut added, mut failed) = (Vec::new(), Vec::new());
    for file in files {
        let text = file.to_string_lossy().into_owned();
        match import(editor, file, None) {
            Ok(Outcome::Done(_, answer)) => added.push(answer),
            Ok(_) => {}
            Err(error) => failed.push(json!({ "file": text, "problem": error })),
        }
    }
    if let ([], Some(first)) = (&added[..], failed.first()) {
        return Err(format!(
            "None could be imported. The first: {}",
            first["problem"]
        ));
    }
    Ok(Outcome::Done(
        format!("Imported {} files", added.len()),
        json!({ "imported": added, "failed": failed }),
    ))
}

fn import_one_model(
    editor: &mut Editor,
    file: PathBuf,
    name: Option<String>,
) -> Result<Outcome, String> {
    if !ends_with(&file, &MODELS) && !ends_with(&file, &SKIES) {
        return Err("Only .gltf, .glb, .fbx, .hdr and .exr files can be imported.".into());
    }
    let path = match file.is_absolute() {
        true => file,
        false => folder(editor)?.join(file),
    };
    let id = editor.import_file(&path)?;
    if let Some(name) = name {
        editor.document.rename_file(id, &name)?;
    }
    let file = editor.document.file(id).ok_or("It is gone.")?;
    let mut answer = json!({ "added": file.name, "kind": file.kind });
    if let Some(read) = editor.library.asset(&file.file) {
        let pieces = editor.pieces_of(file);
        answer["pieces"] = pieces.iter().map(|piece| piece.name.clone()).collect();
        let animations = read.animations.iter();
        answer["animations"] = animations.map(|known| known.name.clone()).collect();
        answer["not_shown"] = json!(read.notes);
    }
    let what = format!("Added {} to the assets", file.name);
    Ok(Outcome::Done(what, answer))
}

fn place_model(editor: &mut Editor, given: PlaceModel) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let file = asset_file(editor, FileKind::Model, Path::new(&given.model))?;
    let place = given.position.map(point).transpose()?;
    let (objects, notes) = editor.placed_model(&file, place, None)?;
    let names = add(editor, objects);
    let objects = editor.document.objects.iter().rev().take(names.len());
    let characters = objects.filter_map(|object| {
        let character = shown_character(editor, object)?;
        Some((object.name.clone(), character["animations"].clone()))
    });
    let characters: JsonObject = characters.collect();
    Ok(Outcome::Done(
        format!("Added {}", named(&names)),
        json!({ "added": names, "not_shown": notes, "characters": characters }),
    ))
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
        let old = &document.objects[place];
        if old.shape == Shape::Model
            && let Some(name) = NOT_FOR_MODELS
                .iter()
                .find(|name| change.set.contains_key(**name))
        {
            return Err(format!(
                "{}: a model has its own shape and colors, so {name} can't be changed. It can get a \
                 material.",
                change.object
            ));
        }
        let useless = |name: &&&str| change.set.contains_key(**name);
        if old.shape == Shape::Camera
            && let Some(name) = NOT_FOR_CAMERAS.iter().find(useless)
        {
            return Err(format!(
                "{}: {name} can't be changed for a camera.",
                change.object
            ));
        }
        if change
            .set
            .get("shape")
            .is_some_and(|shape| shape == "camera")
        {
            return Err(format!(
                "{}: only a new object can be a camera. Use add_objects.",
                change.object
            ));
        }
        only_for_far(old.shape, &change.set)
            .and_then(|()| only_for_decals(old.shape, &change.set))
            .map_err(|error| format!("{}: {error}", change.object))?;
        if change
            .set
            .get("shape")
            .and_then(Value::as_str)
            .is_some_and(|shape| {
                ["sun", "sky", "generator", "terrain", "volume", "sound"].contains(&shape)
            })
            || (old.shape.is_far()
                || matches!(
                    old.shape,
                    Shape::Generator | Shape::Terrain | Shape::Volume | Shape::Sound
                ))
                && change.set.contains_key("shape")
        {
            return Err(format!(
                "{}: the sun, the sky, generators, terrain, volumes and sounds keep their shape, and nothing else becomes one.",
                change.object
            ));
        }
        let set = with_ids(&document, &change.set);
        let object = set
            .and_then(|set| changed(old, OBJECT, &set))
            .and_then(|object| can_have_its_material(&object).map(|()| object));
        let mut object = object.map_err(|error| format!("{}: {error}", change.object))?;
        fit_light_type(&mut object, old.light_type, &change.set);
        if object.shape != old.shape {
            // What is usual for the new shape, such as waves for water.
            let usual = Object::new(object.shape);
            if !change.set.contains_key("translucent") {
                object.translucent = usual.translucent;
            }
            if !change.set.contains_key("sway") {
                object.sway = usual.sway;
            }
            if !change.set.contains_key("power") {
                object.power = usual.power;
            }
            if !change.set.contains_key("reach") {
                object.reach = usual.reach;
            }
            if !change.set.contains_key("light_size") {
                object.light_size = usual.light_size;
            }
        }
        // An edited mesh stays the same one, until another shape takes its place.
        object.mesh = match change.set.contains_key("shape") {
            true => None,
            false => old.mesh.clone(),
        };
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
    let far = |&place: &usize| editor.document.objects[place].shape.is_far();
    if places.iter().any(far) {
        return Err("A scene has only one sun and one sky.".into());
    }
    let mut added = Vec::new();
    for place in places {
        for number in 1..=copies {
            let object = &editor.document.objects[place];
            let copy = Editor::moved_aside(object, offset * number as f32);
            point(copy.position.to_array())?;
            added.push(copy);
        }
    }
    let names = add(editor, added);
    Ok(Outcome::Done(
        format!("Added {}", named(&names)),
        json!({ "added": names }),
    ))
}

fn delete_objects(editor: &mut Editor, given: Objects) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let places = find_all(editor, &given.objects)?;
    let names: Vec<_> = places
        .iter()
        .map(|&place| editor.document.objects[place].name.clone())
        .collect();
    // What the person selected may have another place then.
    let selected = editor
        .selected
        .iter()
        .filter(|place| !places.contains(place));
    let gone_before = |place: usize| places.iter().filter(|gone| **gone < place).count();
    let selected = selected.map(|place| place - gone_before(*place));
    let selected = selected.collect();
    // Else it would delete a part of the mesh that the person models.
    let mut editing = editor.editing.take();
    if let (Some(editing), [modelled]) = (&mut editing, &editor.selected[..]) {
        editing.move_up(gone_before(*modelled));
    }
    editor.selected = places;
    // Else it would delete the keys that the person selected.
    editor.timeline.select_nothing();
    editor.run_for_tool(Command::Delete);
    editor.selected = selected;
    editor.editing = editing;
    editor.check_editing();
    Ok(Outcome::Done(
        format!("Deleted {}", named(&names)),
        Value::Null,
    ))
}

fn change_world(editor: &mut Editor, given: ChangeWorld) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let mut set = given.set.unwrap_or_default();
    // A file next to the scene can be named without its folder.
    if let Some(file) = set.get("hdri").and_then(Value::as_str) {
        let file = asset_file(editor, FileKind::Hdri, Path::new(file))?;
        editor.library.load_environment(&file)?;
        set.insert("hdri".into(), json!(file));
    }
    let sun = editor.far_object(Shape::Sun);
    let known = sun.and_then(|index| editor.document.objects[index].daylight.as_ref());
    // Before anything is changed, as it can be wrong.
    let daylight = given.sun_at.map(|given| daylight_with(known, given));
    let daylight = daylight.transpose()?;
    let lighting: Lighting = changed(&editor.document.lighting(), WORLD, &set)?;
    editor
        .document
        .set_lighting(&lighting, |name| set.contains_key(name));
    if given.match_sun == Some(true) {
        editor.run_for_tool(Command::MatchSun);
    }
    let mut answer = Value::Null;
    if let Some(daylight) = daylight {
        let index = editor.far_object(Shape::Sun);
        let day = daylight.rise_and_set();
        if index.is_none() {
            add(editor, vec![Object::new(Shape::Sun)]);
        }
        let index = editor.far_object(Shape::Sun).ok_or("There is no sun.")?;
        let sun = &mut editor.document.objects[index];
        sun.daylight = Some(daylight);
        sun.follow_daylight();
        let (height, around) = sun.sun();
        answer = json!({
            "sun_height": shown(&height),
            "sun_direction": shown(&around),
            "sunrise_and_sunset": day.map(|times| times.map(clock)),
        });
    }
    Ok(Outcome::Done("Changed the world".into(), answer))
}

fn find_clip(editor: &Editor, name: &str) -> Result<u32, String> {
    needs_list(editor)?;
    let mut found = editor
        .document
        .clips
        .iter()
        .filter(|clip| clip.name == name);
    match (found.next(), found.next()) {
        (Some(clip), None) => Ok(clip.id),
        (Some(_), Some(_)) => Err(format!(
            "Several clips are called {name:?}. The person has to rename one of them."
        )),
        (None, _) => Err(format!("No clip is called {name:?}.")),
    }
}

/// Changes a clip as far as something is given.
fn change(
    editor: &mut Editor,
    id: u32,
    name: Option<String>,
    length: Option<f32>,
    repeats: Option<bool>,
    in_game: Option<bool>,
) -> Result<(), String> {
    let clips = &editor.document.clips;
    let place = clips
        .iter()
        .position(|clip| clip.id == id)
        .ok_or("The clip is gone.")?;
    let known = &clips[place];
    let name = name.unwrap_or_else(|| known.name.clone());
    if name.trim().is_empty() {
        return Err("A clip needs a name.".into());
    }
    if clips.iter().any(|clip| clip.id != id && clip.name == name) {
        return Err(format!("Another clip is called {name:?} already."));
    }
    let length = length.map_or(known.length, snapped_time);
    let tracks = editor
        .document
        .objects
        .iter()
        .flat_map(|object| &object.tracks);
    let keys = tracks
        .filter(|track| track.clip == id)
        .flat_map(|track| &track.keys);
    let last = keys.map(|key| key.time).fold(0.0, f32::max);
    if !(0.05..=LONGEST).contains(&length) || length < last {
        return Err(format!(
            "The length should be from 0.05 to {LONGEST} seconds, and the last key is at {last}."
        ));
    }
    editor.document.clips[place] = Clip {
        id,
        name,
        length,
        repeats: repeats.unwrap_or(known.repeats),
        in_game: in_game.unwrap_or(known.in_game),
    };
    Ok(())
}

fn put_keys(editor: &mut Editor, clip: u32, keys: &[NewKey]) -> Result<(), String> {
    if keys.len() > MOST {
        return Err(format!("One call sets up to {MOST} keys."));
    }
    let length = editor.document.clip(clip).map_or(0.0, |clip| clip.length);
    for key in keys {
        let place = find(editor, &key.object)?;
        let wrong = |error: String| format!("{}, {}: {error}", key.object, key.property);
        let (property, kind) = animated(&key.property).map_err(wrong)?;
        if key.volume.is_some() && property != Property::Sound {
            return Err(wrong("only a sound has a volume".into()));
        }
        let volume = key.volume.unwrap_or(1.0);
        if !(VOLUME[0]..=VOLUME[1]).contains(&volume) {
            return Err(wrong("the volume should be from 0 to 4".into()));
        }
        let sound = match (property, &key.value) {
            (Property::Sound, Value::String(name)) => Some(find_sound(&editor.document, name)?),
            _ => None,
        };
        let object = &mut editor.document.objects[place];
        if property != Property::Sound && !property.fits(object.shape) {
            let shape = object.shape.name().to_lowercase();
            return Err(wrong(format!("this does nothing for a {shape}")));
        }
        kind.check(&key.value)
            .map_err(|wanted| wrong(format!("the value should be {wanted}, not {}", key.value)))?;
        let time = snapped_time(key.time);
        if !(0.0..=length).contains(&time) {
            return Err(wrong(format!(
                "the time should be from 0 to {length} seconds"
            )));
        }
        let value = match kind {
            Kind::Text => Vec3::new(sound.unwrap_or(0) as f32, volume, 0.0),
            Kind::Number(..) => Vec3::splat(key.value.as_f64().unwrap_or_default() as f32),
            _ => serde_json::from_value(key.value.clone())
                .map_err(|error| wrong(error.to_string()))?,
        };
        let easing = key.easing;
        set_key(
            &mut object.tracks,
            clip,
            property,
            Key {
                time,
                value,
                easing,
            },
        );
    }
    Ok(())
}

/// Does all of it, or nothing if there is a mistake.
pub fn all_or_nothing<T>(
    editor: &mut Editor,
    change: impl FnOnce(&mut Editor) -> Result<T, String>,
) -> Result<T, String> {
    let before = editor.document.clone();
    let result = change(editor);
    if result.is_err() {
        editor.document = before;
    }
    // The keys that the person selected may be gone.
    editor.check_selected_keys();
    result
}

fn add_clip(editor: &mut Editor, given: AddClip) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let what = format!("Added the clip {}", given.name);
    all_or_nothing(editor, |editor| {
        let id = editor.document.add_clip();
        change(
            editor,
            id,
            Some(given.name),
            given.length,
            given.repeats,
            given.in_game,
        )?;
        put_keys(editor, id, &given.keys)
    })?;
    Ok(Outcome::Done(what, Value::Null))
}

fn change_clip(editor: &mut Editor, given: ChangeClip) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let id = find_clip(editor, &given.clip)?;
    change(
        editor,
        id,
        given.name,
        given.length,
        given.repeats,
        given.in_game,
    )?;
    Ok(Outcome::Done(
        format!("Changed the clip {}", given.clip),
        Value::Null,
    ))
}

fn delete_clip(editor: &mut Editor, given: DeleteClip) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let id = find_clip(editor, &given.clip)?;
    all_or_nothing(editor, |editor| {
        editor.document.remove_clip(id);
        Ok(())
    })?;
    Ok(Outcome::Done(
        format!("Deleted the clip {}", given.clip),
        Value::Null,
    ))
}

fn set_keys(editor: &mut Editor, given: SetKeys) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let id = find_clip(editor, &given.clip)?;
    all_or_nothing(editor, |editor| put_keys(editor, id, &given.keys))?;
    Ok(Outcome::Done(
        format!("Set keys in the clip {}", given.clip),
        Value::Null,
    ))
}

fn delete_keys(editor: &mut Editor, given: DeleteKeys) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let id = find_clip(editor, &given.clip)?;
    all_or_nothing(editor, |editor| {
        for key in &given.keys {
            let place = find(editor, &key.object)?;
            let (property, _) = animated(&key.property)?;
            let tracks = &mut editor.document.objects[place].tracks;
            let before = tracks.len();
            let found = match key.time {
                Some(time) => take_key(tracks, id, property, snapped_time(time)).is_some(),
                None => {
                    tracks.retain(|track| track.clip != id || track.property != property);
                    tracks.len() < before
                }
            };
            if !found {
                return Err(format!(
                    "{} has no such key for {}.",
                    key.object, key.property
                ));
            }
        }
        Ok(())
    })?;
    Ok(Outcome::Done(
        format!("Deleted keys in the clip {}", given.clip),
        Value::Null,
    ))
}

fn show_animation(editor: &mut Editor, given: ShowAnimation) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let id = find_clip(editor, &given.clip)?;
    let length = editor.document.clip(id).map_or(0.0, |clip| clip.length);
    if !(0.0..=length).contains(&given.time) {
        return Err(format!("The time should be from 0 to {length} seconds."));
    }
    editor.open_below(Below::Animation);
    editor.run_for_tool(Command::Animate(Action::Choose(id)));
    editor.go_to_time(given.time);
    if given.play {
        editor.run_for_tool(Command::Animate(Action::Preview));
    }
    Ok(Outcome::Done(
        format!("Showed the clip {}", given.clip),
        Value::Null,
    ))
}

fn select_objects(editor: &mut Editor, given: SelectObjects) -> Result<Outcome, String> {
    needs_scene(editor)?;
    let places = match given.objects.is_empty() {
        true => Vec::new(),
        false => find_all(editor, &given.objects)?,
    };
    editor.run_for_tool(Command::Select(None));
    editor.run_for_tool(Command::AddSelected(places));
    Ok(Outcome::Tell("Done".into()))
}

fn move_camera(editor: &mut Editor, given: MoveCamera) -> Result<Outcome, String> {
    needs_scene(editor)?;
    let view = view_from(given.position, given.target)?;
    if let Some(name) = given.pilot {
        if view.is_some() || given.side.is_some() || given.object.is_some() {
            return Err("Give pilot without anything else.".into());
        }
        needs_editing(editor)?;
        let place = find_camera(editor, &name)?;
        editor.run_for_tool(Command::Pilot(Some(place)));
        return Ok(Outcome::Done(format!("Looks through {name}"), Value::Null));
    }
    // Else the camera of the scene would move too.
    editor.run_for_tool(Command::Pilot(None));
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
            let place = place.into_iter().collect();
            let selected = std::mem::replace(&mut editor.selected, place);
            // Else it would look at the points that the person selected.
            let editing = editor.editing.take();
            editor.run_for_tool(Command::Focus);
            editor.selected = selected;
            editor.editing = editing;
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
    needs_no_rendering(editor)?;
    let starts = matches!(given.action, PlayAction::Play | PlayAction::PlayFromFirst);
    if matches!(given.action, PlayAction::PlayFromFirst) {
        needs_list(editor)?;
    }
    if starts && editor.play == Play::Stopped && !editor.document.scripts.is_empty() {
        let build = editor.builds.wait(&editor.document.scripts);
        if let Some(error) = build.error(&editor.document.scripts) {
            return Err(error);
        }
    }
    let (command, what) = match given.action {
        PlayAction::Play => (Command::Play, "Playing"),
        PlayAction::PlayFromFirst => (Command::PlayFromFirst, "Playing from the first scene"),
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
        editor.still = false;
        editor.play = Play::Playing;
    } else {
        editor.run_for_tool(command);
    }
    if starts && editor.play == Play::Stopped {
        let why = editor.alert.take();
        return Err(why.unwrap_or_else(|| "The scene can't play now.".into()));
    }
    Ok(Outcome::Done(what.into(), Value::Null))
}

fn delete_saved_games(editor: &mut Editor, _: Nothing) -> Result<Outcome, String> {
    if editor.play != Play::Stopped {
        return Err("Stop the game first, with play.".into());
    }
    let count = editor.saves().get().delete_all()?;
    let what = match count {
        1 => "Deleted 1 saved game".to_owned(),
        _ => format!("Deleted {count} saved games"),
    };
    Ok(Outcome::Done(what, Value::Null))
}

fn export_game(editor: &mut Editor, given: ExportGame) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let folder = folder(editor)?;
    let mut export = (*editor.document.export).clone();
    if let Some(name) = given.name {
        export.name = name;
    }
    if let Some(developer) = given.developer {
        export.developer = developer;
    }
    if let Some(version) = given.version {
        export.version = version;
    }
    match given.icon.as_deref() {
        Some("") => export.icon = None,
        Some(name) => export.icon = Some(file_in(&folder, name)?),
        None => {}
    }
    if given.quality.as_deref() == Some("") {
        export.quality = None;
    } else if let Some(quality) = given.quality {
        if !crate::settings::PRESETS
            .iter()
            .any(|(name, _)| *name == quality)
        {
            let known: Vec<_> = crate::settings::PRESETS
                .iter()
                .map(|(name, _)| *name)
                .collect();
            return Err(format!("`quality` has to be one of {}.", known.join(", ")));
        }
        export.quality = Some(quality);
    }
    if let Some(full_screen) = given.full_screen {
        export.windowed = !full_screen;
    }
    let before = std::mem::replace(&mut editor.document.export, Arc::new(export));
    match editor.export_now(&folder.join("Exported Games")) {
        Ok(place) => {
            let what = format!("Exported {}", editor.game_name());
            Ok(Outcome::Done(what, json!({ "exported": place })))
        }
        Err(error) => {
            editor.document.export = before;
            Err(error)
        }
    }
}

fn change_view_settings(editor: &mut Editor, given: ViewSettings) -> Result<Outcome, String> {
    let settings = given.quality.as_deref().map(Settings::parse).transpose()?;
    let mode = given.mode.map(Drawing::mode);
    if mode == Some(Mode::PathTraced) && !editor.can_path_trace {
        return Err("This computer can't trace paths of light.".into());
    }
    let paths = changed(&editor.path_settings, PATHS, &given.path_tracing)?;
    if (given.camera_speed).is_some_and(|speed| !(speed.is_finite() && speed > 0.0)) {
        return Err("`camera_speed` has to be more than 0.".into());
    }
    if (given.scroll_speed).is_some_and(|speed| !(speed.is_finite() && speed > 0.0)) {
        return Err("`scroll_speed` has to be more than 0.".into());
    }
    match given.quality.as_deref() {
        Some(name) if PRESETS.iter().any(|(known, _)| *known == name) => {
            editor.settings.choose(name)
        }
        _ => editor.settings = settings.unwrap_or(editor.settings),
    }
    editor.path_settings = paths;
    if let Some(mode) = mode {
        let was_static = editor.mode() == Mode::Static;
        editor.set_mode(mode);
        // The person has no button to go on in the full window.
        if editor.full_window && was_static && mode != Mode::Static {
            editor.play = Play::Playing;
        }
    }
    editor.show_grid = given.grid.unwrap_or(editor.show_grid);
    editor.snapping = given.snapping.unwrap_or(editor.snapping);
    editor.show_frame_rate = given.show_frame_rate.unwrap_or(editor.show_frame_rate);
    if let Some(speed) = given.camera_speed {
        editor.walk.set_speed(speed);
    }
    if let Some(speed) = given.scroll_speed {
        editor.walk.set_scrolling(speed);
    }
    editor.vsync = given.vsync.unwrap_or(editor.vsync);
    editor.hdr = given.hdr.unwrap_or(editor.hdr);
    if let Some(limit) = given.hdr_limit {
        editor.hdr_limit = (limit > 0.0).then(|| limit.clamp(1.0, 8.0));
    }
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
    let did = if back { "Undid" } else { "Did" };
    let end = if back { "" } else { " again" };
    Ok(Outcome::Done(
        format!("{did} {done} {steps}{end}"),
        Value::Null,
    ))
}

/// The folder of the open project, or else of the last one. What belongs to it is there.
pub fn folder(editor: &Editor) -> Result<PathBuf, String> {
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

/// Where new projects get their folders: beside the one of the open project.
pub fn location(editor: &Editor) -> Result<PathBuf, String> {
    let folder = folder(editor)?;
    let known = editor
        .path()
        .or(editor.preferences.recent.first().map(PathBuf::as_path));
    let file = known
        .and_then(Path::file_name)
        .map(|name| folder.join(name));
    let location = file.as_deref().and_then(project_file::location_of);
    Ok(location.map_or(folder.clone(), Into::into))
}

/// The project that a tool means: in the folder of the open one, or beside that, with or without a folder
/// of its own. `None` if there is none with this name.
fn known_project(editor: &Editor, name: &str) -> Result<Option<PathBuf>, String> {
    let location = location(editor)?;
    let own = project_file::in_own_folder(&location, name);
    let own = own.parent().unwrap_or(&location);
    for folder in [&*folder(editor)?, &*location, own] {
        let file = file_in(folder, name)?;
        // A link could lead anywhere, but the first two are where the person works.
        if file.exists() && (folder != own || !own.is_symlink()) {
            return Ok(Some(file));
        }
    }
    Ok(None)
}

/// Where a tool saves a new project.
fn new_file(editor: &Editor, name: &str) -> Result<PathBuf, String> {
    let file = project_file::in_own_folder(&location(editor)?, name);
    match file.parent().is_some_and(project_file::is_free) {
        true => Ok(file),
        false => Err(format!("A folder for {name:?} exists already.")),
    }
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
    // A name without an ending can be that of a project from before they had one of their own.
    let path = folder.join(name);
    let old = project_file::existing(&path).filter(|_| !project_file::is_project(&path));
    let path = old.unwrap_or_else(|| project_file::with_ending(&path));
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
    let files: Vec<_> = files.map(|file| file.path()).collect();
    let named = |endings: &[&str]| {
        let files = files.iter().filter(|path| ends_with(path, endings));
        let names = files.filter_map(|path| Some(path.file_name()?.to_string_lossy().into_owned()));
        let mut names: Vec<_> = names.collect();
        names.sort();
        names.truncate(PAGE);
        names
    };
    // The projects beside it, each in a folder of its own.
    let mut projects = named(&[ENDING, OLD_ENDING]);
    let location = location(editor)?;
    for beside in std::fs::read_dir(&location).into_iter().flatten().flatten() {
        if projects.len() >= PAGE {
            break;
        }
        let name = beside.file_name().to_string_lossy().into_owned();
        let Some(own) = project_file::existing(&beside.path().join(&name)) else {
            continue;
        };
        let file = own.file_name().unwrap_or_default().to_string_lossy();
        if !beside.path().is_symlink() && !projects.contains(&file.as_ref().into()) {
            projects.push(file.into_owned());
        }
    }
    projects.sort();
    let recent = editor
        .preferences
        .recent
        .iter()
        .filter(|path| path.exists());
    // From before Maximus stopped.
    let unsaved = editor.recovery.found.iter();
    let unsaved = unsaved.map(|found| json!({ "file": found.scene, "name": found.name() }));
    let mut examples = SCENES
        .map(|(name, about, _)| json!({ "name": name, "about": about }))
        .to_vec();
    let is_here = editor.demos.scene().is_some();
    examples.push(json!({ "name": V8.id, "about": V8.about, "downloaded": is_here }));
    Ok(Outcome::Tell(json!({
        "folder": folder,
        "files": projects,
        "models": named(&MODELS),
        "skies": named(&SKIES),
        "images": named(&["png", "jpg", "jpeg"]),
        "sounds": named(SOUND_FILES.1),
        "recent": recent.collect::<Vec<_>>(),
        "unsaved_work": unsaved.collect::<Vec<_>>(),
        "examples": examples,
    })))
}

fn new_scene(editor: &mut Editor, given: NewScene) -> Result<Outcome, String> {
    let template = match &given.template {
        Some(name) => Template::find(name).ok_or_else(|| {
            let names: Vec<_> = Template::names().collect();
            format!(
                "There is no template {name:?}. There are: {}.",
                names.join(", ")
            )
        })?,
        None => &TEMPLATES[0],
    };
    let Some(name) = &given.name else {
        if template.has_files() {
            return Err("Give the project a name, because this template comes with files.".into());
        }
        may_close(editor, given.discard_changes)?;
        editor.run_for_tool(Command::New);
        let objects = editor.document.objects.iter();
        let names: Vec<_> = objects.map(|object| object.name.as_str()).collect();
        let answer = json!({ "made": "a new project, which isn't saved yet", "objects": names });
        return Ok(Outcome::Done("Made a new project".into(), answer));
    };
    if known_project(editor, name)?.is_some() {
        return Err(format!("A project called {name:?} exists already."));
    }
    let file = new_file(editor, name)?;
    may_close(editor, given.discard_changes)?;
    template.create(&file)?;
    let missing = editor.open_file(&file)?;
    Ok(Outcome::Done(
        format!("Made {} from the template {}", editor.name(), template.name),
        json!({ "file": file, "problems": missing }),
    ))
}

fn open_scene(editor: &mut Editor, given: OpenScene) -> Result<Outcome, String> {
    let mut missing = Vec::new();
    match (given.file, given.example) {
        (Some(file), None) => {
            if given.edit_copy {
                return Err("edit_copy is only for examples.".into());
            }
            let recovered = PathBuf::from(&file);
            if editor.recovery.leftover(&recovered).is_some() {
                may_close(editor, given.discard_changes)?;
                missing = editor.recover(&recovered)?;
                for problem in &missing {
                    editor.say(Level::Warning, problem.clone());
                }
                return Ok(Outcome::Done(
                    format!("Recovered {}", editor.name()),
                    json!({ "opened": editor.name(), "problems": missing }),
                ));
            }
            let known = editor.preferences.recent.iter();
            let path = match known.into_iter().find(|path| **path == Path::new(&file)) {
                Some(path) => path.clone(),
                None => match known_project(editor, &file)? {
                    Some(path) => path,
                    None => file_in(&folder(editor)?, &file)?,
                },
            };
            may_close(editor, given.discard_changes)?;
            missing = editor.open_file(&path)?;
            for problem in &missing {
                editor.say(Level::Warning, problem.clone());
            }
        }
        (None, Some(example)) if example == V8.id => {
            if editor.demos.scene().is_none() {
                return Err(
                    "This example has to be downloaded first. The person can do that: a \
                            click on V8 in Assets, under Examples."
                        .into(),
                );
            }
            may_close(editor, given.discard_changes)?;
            // It always opens as a copy.
            editor.run_for_tool(Command::OpenDemo);
        }
        (None, Some(example)) => {
            let mut names = SCENES.iter().map(|(name, ..)| *name);
            let name = names.find(|name| *name == example).ok_or_else(|| {
                let names = SCENES.map(|(name, ..)| name).join(", ");
                format!("There is no example {example:?}, only {}, {names}.", V8.id)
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
        json!({ "opened": editor.name(), "problems": missing }),
    ))
}

/// The names of the scenes in the order of their tabs.
pub fn scene_names(editor: &Editor) -> Vec<&str> {
    let places = 0..editor.scenes.count();
    places
        .filter_map(|place| editor.scene_name(place))
        .collect()
}

fn change_scenes(editor: &mut Editor, given: ChangeScenes) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let new = given.new_name.as_deref().map(str::trim);
    if new == Some("") {
        return Err("A scene needs a name.".into());
    }
    let place = match &given.scene {
        Some(_) if matches!(given.action, SceneChange::Add) => {
            return Err("A new scene gets its name from new_name.".into());
        }
        None => editor.scenes.place(),
        Some(name) => {
            let names = scene_names(editor);
            // Undo can bring back a name that another one has got since.
            if names.iter().filter(|known| *known == name).count() > 1 {
                return Err(format!(
                    "Several scenes are called {name:?}. The person has to rename one of them."
                ));
            }
            let place = names.iter().position(|known| known == name);
            place.ok_or_else(|| {
                let names = names.join(", ");
                format!("No scene is called {name:?}. There is: {names}.")
            })?
        }
    };
    let act = match given.action {
        SceneChange::Add => SceneAct::Add,
        SceneChange::Open => SceneAct::Open(place),
        SceneChange::Duplicate => SceneAct::Duplicate(place),
        SceneChange::Rename => SceneAct::Rename(place, new.ok_or("This needs a new_name.")?.into()),
        SceneChange::Delete if editor.scenes.count() == 1 => {
            return Err("This is the only scene, and a project needs one.".into());
        }
        SceneChange::Delete => SceneAct::Delete(place),
        SceneChange::Move => {
            let to = given.place.ok_or("This needs a place.")?;
            if !(1..=editor.scenes.count()).contains(&to) {
                let count = editor.scenes.count();
                return Err(format!("The place should be from 1 to {count}."));
            }
            SceneAct::Move(place, to - 1)
        }
    };
    editor.run_for_tool(Command::Scene(act));
    if let Some(name) = new
        && matches!(given.action, SceneChange::Add | SceneChange::Duplicate)
    {
        let act = SceneAct::Rename(editor.scenes.place(), name.into());
        editor.run_for_tool(Command::Scene(act));
    }
    let answer = json!({ "scenes": scene_names(editor), "open": editor.document.name });
    Ok(Outcome::Done(
        "Changed the scenes of the project".into(),
        answer,
    ))
}

fn save_scene(editor: &mut Editor, given: SaveScene) -> Result<Outcome, String> {
    needs_scene(editor)?;
    if editor.example.is_some() {
        return Err("An example can't be saved. Open a copy: open_scene with edit_copy.".into());
    }
    let path = match given.file {
        Some(name) => {
            let path = match known_project(editor, &name)? {
                Some(path) => path,
                // The same project with the other ending.
                None if project_file::with_ending(Path::new(&name)).file_stem()
                    == editor.path().and_then(Path::file_stem) =>
                {
                    file_in(&folder(editor)?, &name)?
                }
                None => new_file(editor, &name)?,
            };
            let own = editor
                .path()
                .is_some_and(|own| std::path::absolute(own).is_ok_and(|own| own == path));
            if path.exists() && !own && !given.replace {
                return Err(format!(
                    "{name} exists already. Choose another name, or ask the person if it can be \
                     replaced and use replace."
                ));
            }
            let folder = path.parent().unwrap_or(&path);
            std::fs::create_dir_all(folder)
                .map_err(|error| format!("Could not make {}: {error}", folder.display()))?;
            path
        }
        None => {
            let own = editor.path().map(Path::to_owned);
            own.ok_or("The project has no file yet. Give it a name with file.")?
        }
    };
    let kept = editor.save_file(path.clone())?;
    let what = format!("Saved the project {}", editor.name());
    let mut answer = json!({ "saved": path });
    if let Some(kept) = kept {
        answer["kept_original"] = json!(kept);
    }
    Ok(Outcome::Done(what, answer))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::file_assets::FileAct;
    use crate::screen_ui::ScreenAct;
    use crate::sound_editor::SoundAct;
    use crate::{
        code_editor::CodeAct,
        document::Body,
        material_editor::Act,
        mesh_edit::MeshCommand,
        mixer_ui::MixerAct,
        path_settings::{self, OPTIONS},
    };

    pub fn call(editor: &mut Editor, tool: &str, given: Value) -> Result<Value, String> {
        let given = given.as_object().cloned().unwrap();
        let answer = run(editor, tool, given, |order| Ok(vec![order.size.x as u8]))?;
        Ok(serde_json::from_str(&answer.text).unwrap_or(Value::String(answer.text)))
    }

    pub fn editor() -> Editor {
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
        Command::New | Command::NewProject | Command::CreateProject(..) => "new_scene",
        Command::Scene(SceneAct::AskName(_) | SceneAct::AskDelete(_)) => "",
        Command::Scene(_) => "change_scenes",
        Command::Open | Command::OpenFile(_) | Command::OpenExample(_) => "open_scene",
        Command::OpenDemo | Command::Recover(_) => "open_scene",
        // Only a person gives up unsaved work.
        Command::DropRecovered(_) => "",
        // Only a person decides about a download.
        Command::StopDemo => "",
        Command::EditCopy => "open_scene",
        Command::Save | Command::SaveAs => "save_scene",
        Command::Undo => "undo",
        Command::Redo => "redo",
        Command::Add(..) | Command::AddLamp(_) => "add_objects",
        Command::ImportFile(_) | Command::File(FileAct::Import(_)) => "import_model",
        Command::File(FileAct::Place(..)) => "place_model",
        Command::File(FileAct::Rename(..)) => "rename_image",
        Command::File(FileAct::Delete(_)) => "delete_materials",
        Command::ChooseAnimations | Command::AddAnimations(_) => "change_characters",
        Command::PreviewCharacters => "change_characters",
        Command::ChooseHdri | Command::SetHdri(_) | Command::MatchSun => "change_world",
        Command::Mesh(MeshCommand::Toggle) => "",
        Command::Mesh(MeshCommand::Choose(_) | MeshCommand::SelectAll) => "edit_mesh",
        Command::Mesh(MeshCommand::SelectLoop(_) | MeshCommand::Start(..)) => "edit_mesh",
        Command::Mesh(MeshCommand::ToggleCut | MeshCommand::Cut(..)) => "edit_mesh",
        Command::Mesh(MeshCommand::Subdivide | MeshCommand::Connect) => "edit_mesh",
        Command::Mesh(MeshCommand::Merge | MeshCommand::Fill) => "edit_mesh",
        Command::Mesh(MeshCommand::Dissolve | MeshCommand::Flip) => "edit_mesh",
        Command::Mesh(MeshCommand::Delete) => "edit_mesh",
        Command::Folder(_) => "change_folders",
        Command::Duplicate => "duplicate_objects",
        Command::Delete => "delete_objects",
        Command::Rename | Command::ToggleHidden(_) | Command::ShowAll => "change_objects",
        Command::Sculpt => "sculpt_terrain",
        Command::HideSelected => "change_objects",
        Command::Select(_) | Command::ToggleSelected(_) => "select_objects",
        Command::AddSelected(_) | Command::SelectAll => "select_objects",
        Command::Focus | Command::Look(_) => "move_camera",
        Command::Code(CodeAct::New(..) | CodeAct::Import | CodeAct::ImportFile(_)) => "change_code",
        Command::Code(CodeAct::Rename(..) | CodeAct::Duplicate(_) | CodeAct::Delete(_)) => "change_code",
        Command::Code(CodeAct::Attach(..)) => "change_scripts",
        Command::Code(CodeAct::AddPlayer | CodeAct::Add(_)) => "add_player",
        Command::Code(CodeAct::MakePlayer(_)) => "add_player",
        // What the person looks at, and what is put on the computer.
        Command::Code(CodeAct::Open(_) | CodeAct::Close(_) | CodeAct::GoTo(..)) => "",
        Command::Code(CodeAct::SetUp | CodeAct::TryAgain) => "",
        Command::Reuse(_) => "change_reusables",
        // What the person hears in the assets.
        Command::Sound(SoundAct::Listen(_) | SoundAct::OpenCue(_) | SoundAct::CloseCue(_)) => "",
        Command::Sound(_) => "change_sounds",
        // What the person looks at.
        Command::Screen(ScreenAct::Open(_) | ScreenAct::Close(_)) => "",
        Command::Screen(_) => "change_screens",
        // What the person looks at.
        Command::Mixer(MixerAct::Show(_)) => "",
        Command::Mixer(_) => "change_mixer",
        Command::PlayFromFirst | Command::Play | Command::Pause | Command::Step | Command::Stop => "play",
        Command::ExportGame => "export_game",
        Command::DeleteSavedGames => "delete_saved_games",
        Command::ShowStart | Command::PlayFullWindow | Command::ShowSettings(_) => "",
        Command::Quit | Command::ToggleFullscreen => "",
        Command::Find | Command::FoldBelow => "",
        // An agent must not start another one, or get a terminal.
        Command::ShowAgents => "",
        // What runs on the computer is up to the person.
        Command::InstallUpdate | Command::GoBack => "",
        Command::Material(Act::New(_) | Act::NewFunction | Act::FromImage(..) | Act::Instance(..)) => "add_material",
        Command::Material(Act::Duplicate(_)) => "add_material",
        Command::Material(Act::Share(..)) => "change_material",
        Command::Material(Act::Rename(..) | Act::SetParent(..) | Act::SetValue(..)) => "change_material",
        Command::Material(Act::Edit(..) | Act::Collapse(..) | Act::Apply(_) | Act::Discard(_)) => "change_material_nodes",
        Command::Material(Act::Delete(_) | Act::DeleteImage(_)) => "delete_materials",
        Command::Material(Act::Assign(..)) => "change_objects",
        Command::Material(Act::Import(_) | Act::ImportFile(_) | Act::ImportChosen(..)) => "import_image",
        Command::Material(Act::RenameImage(..)) => "rename_image",
        Command::Material(Act::Open(_) | Act::ShowScene) => "show_material",
        Command::Material(Act::Close(_)) | Command::CopyNodes => "",
        Command::Pilot(_) | Command::TogglePilot | Command::CameraToObject => "move_camera",
        Command::ObjectToCamera => "change_objects",
        Command::TurnIntoObjects(_) => "change_generator",
        Command::Screenshot(_) => "take_picture",
        Command::Render(_) => "render_cameras",
        Command::StopRendering => "stop_rendering",
        // What the person sees of cameras, and the windows for pictures.
        Command::ExactView | Command::Thirds | Command::PreviewCameras | Command::Pin(_) => "",
        Command::ShowScreenshot | Command::ShowQueue(_) => "",
        Command::Animate(Action::NewClip) => "add_clip",
        Command::Animate(Action::RemoveClip) => "delete_clip",
        Command::Animate(Action::Preview | Action::Choose(_)) => "show_animation",
        Command::Animate(Action::AddKeys | Action::DuplicateKeys | Action::Ease(_)) => "set_keys",
        Command::Animate(Action::ToggleKey(_)) => "set_keys",
        Command::Animate(Action::AddSound(_) | Action::SetSound(_)) => "set_keys",
        Command::Animate(Action::SoundVolume(_)) => "set_keys",
        Command::Animate(Action::DeleteKeys) => "delete_keys",
        // Going from key to key, and recording what a person drags.
        Command::Animate(Action::NextKey | Action::PreviousKey) => "",
        Command::Animate(Action::Forward | Action::Back | Action::Record) => "",
    }

    #[test]
    fn a_preset_leaves_dlss_as_it_is() {
        let mut editor = Editor::new(None, None);
        for (wanted, expected) in [
            ("high+dlss", "high+dlss"),
            ("low", "low+dlss"),
            ("high+dlssauto", "high+dlssauto"),
            ("low-dlss", "low"),
        ] {
            let given = json!({ "quality": wanted });
            call(&mut editor, "change_view_settings", given).unwrap();
            assert_eq!(editor.settings.to_string(), expected);
        }
    }

    #[test]
    fn a_tool_works_with_the_scenes_of_a_project() {
        let mut editor = editor();
        editor.run_for_tool(Command::New);
        let add = json!({ "action": "add", "new_name": "Cellar" });
        let answer = call(&mut editor, "change_scenes", add).unwrap();
        assert_eq!(answer["scenes"], json!(["Scene", "Cellar"]));
        assert_eq!(answer["open"], "Cellar");
        let back = json!({ "action": "open", "scene": "Scene" });
        call(&mut editor, "change_scenes", back).unwrap();
        let rename = json!({ "action": "rename", "scene": "Cellar", "new_name": "Attic" });
        call(&mut editor, "change_scenes", rename).unwrap();
        let scene = call(&mut editor, "get_scene", json!({})).unwrap();
        assert_eq!(scene["scenes"], json!(["Scene", "Attic"]));
        assert_eq!(scene["scene"], "Scene");
        let delete = json!({ "action": "delete", "scene": "Attic" });
        call(&mut editor, "change_scenes", delete.clone()).unwrap();
        assert!(call(&mut editor, "change_scenes", delete).is_err());
        assert!(call(&mut editor, "change_scenes", json!({ "action": "delete" })).is_err());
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
        let mut object = shown(&Object::default());
        // The keys have tools of their own.
        object.as_object_mut().unwrap().remove("tracks");
        // Only in the file if there is one.
        object["material"] = Value::Null;
        object["sounds_like"] = json!("automatic");
        object["straight"] = json!(false);
        object["panorama"] = json!(false);
        object["soft"] = json!(0.0);
        assert_eq!(names(OBJECT), known(object));
        // One that isn't always in the file would be missed above. Here it doesn't compile.
        let Object {
            name: _,
            shape: _,
            // Only place_model says what these are.
            model: _,
            piece: _,
            // For the tools in mesh_tools.rs.
            mesh: _,
            // change_folders puts objects into them.
            folder: _,
            // For change_reusables, and only in files.
            reusable: _,
            own: _,
            position: _,
            rotation: _,
            scale: _,
            hidden: _,
            material: _,
            color: _,
            roughness: _,
            metallic: _,
            glow: _,
            turning: _,
            tumbling: _,
            sway: _,
            soft: _,
            translucent: _,
            subsurface: _,
            circling: _,
            circle: _,
            circle_start: _,
            body: _,
            mass: _,
            bounce: _,
            sounds_like: _,
            power: _,
            reach: _,
            light_size: _,
            light_type: _,
            cone_angle: _,
            cone_softness: _,
            lamp_visible: _,
            filmback: _,
            focal_length: _,
            f_stop: _,
            focus: _,
            straight: _,
            panorama: _,
            // For the sun_at of change_world.
            daylight: _,
            tracks: _,
            sky: _,
            // For change_generator.
            generation: _,
            // For change_terrain and change_volume.
            terrain: _,
            volume: _,
            // For change_particles.
            particles: _,
            // For the tools in script_tools.rs.
            scripts: _,
            // For change_characters.
            animator: _,
            attached: _,
            // For change_sounds.
            sound: _,
        } = Object::default();
        assert_eq!(names(WORLD), known(shown(&Lighting::default())));
        assert_eq!(names(PATHS), known(shown(&PathSettings::default())));
        let clip = known(shown(&Clip::default()));
        assert_eq!(clip, ["id", "in_game", "length", "name", "repeats"]);
        for property in Property::ALL {
            assert!(ANIMATED.iter().any(|(_, known)| *known == property));
        }
    }

    #[test]
    fn what_the_editor_makes_is_within_the_limits() {
        let objects = SHAPES.map(|(_, shape)| Object::new(shape));
        for object in objects
            .iter()
            .chain(&Editor::new(None, None).document.objects)
        {
            let mut all = shown(object).as_object().cloned().unwrap();
            all.remove("tracks");
            // Changed with `change_world`.
            all.remove("sky");
            // Changed with `change_generator`.
            all.remove("generation");
            all.remove("terrain");
            all.remove("volume");
            all.remove("particles");
            // Changed with `change_sounds`.
            all.remove("sound");
            assert_eq!(&changed(object, OBJECT, &all).unwrap(), object);
        }
        let world = Lighting::default();
        let all = shown(&world).as_object().cloned().unwrap();
        assert_eq!(changed(&world, WORLD, &all).unwrap(), world);
    }

    #[test]
    fn the_sun_can_stand_where_it_does_in_a_city() {
        let mut editor = editor();
        let given = json!({ "sun_at": { "city": "Berlin", "date": [2027, 6, 21], "hour": 15 } });
        call(&mut editor, "change_world", given).unwrap();
        let height = |editor: &Editor| editor.document.lighting().sun_height;
        assert!((height(&editor) - 53.98).abs() < 0.1);
        // The rest stays.
        let later = json!({ "sun_at": { "hour": 21 } });
        call(&mut editor, "change_world", later).unwrap();
        assert!((0.0..8.0).contains(&height(&editor)));
        for wrong in [
            json!({ "city": "Atlantis" }),
            json!({ "city": "Berlin", "latitude": 3 }),
            json!({ "date": [2027, 2, 30] }),
        ] {
            let before = editor.document.objects.clone();
            assert!(call(&mut editor, "change_world", json!({ "sun_at": wrong })).is_err());
            assert!(editor.document.objects == before);
        }
        let by_hand = json!({ "set": { "sun_height": 30 } });
        call(&mut editor, "change_world", by_hand).unwrap();
        let sun = editor.far_object(Shape::Sun).unwrap();
        assert_eq!(editor.document.objects[sun].daylight, None);
    }

    #[test]
    fn path_tracing_has_the_same_limits_as_in_the_settings() {
        let mut editor = editor();
        for largest in [false, true] {
            let values = PATHS.iter().map(|field| {
                let value = match field.kind {
                    Kind::Whole(low, high) => json!(if largest { high } else { low }),
                    Kind::Number(low, high) => json!(if largest { high } else { low }),
                    Kind::Choice(names) => json!(names[if largest { names.len() - 1 } else { 0 }]),
                    _ => json!(largest),
                };
                (field.name.to_string(), value)
            });
            let values: JsonObject = values.collect();
            let given = json!({ "path_tracing": values });
            call(&mut editor, "change_view_settings", given).unwrap();
            let mut paths = editor.path_settings;
            assert_eq!(paths.checked(), paths);
            for option in &OPTIONS {
                let at_end = match (option.value)(&mut paths) {
                    path_settings::Value::Whole(value, limits) => {
                        *value
                            == if largest {
                                *limits.end()
                            } else {
                                *limits.start()
                            }
                    }
                    path_settings::Value::Number(value, limits) => {
                        *value
                            == if largest {
                                *limits.end()
                            } else {
                                *limits.start()
                            }
                    }
                    path_settings::Value::Switch(value) => *value == largest,
                    path_settings::Value::Choice(value) => {
                        let last = value.names().len() - 1;
                        value.chosen() == if largest { last } else { 0 }
                    }
                };
                assert!(at_end, "{}", option.name);
            }
        }
        let wrong = json!({ "path_tracing": { "bounces": 1.5 } });
        assert!(call(&mut editor, "change_view_settings", wrong).is_err());
        let traced = json!({ "mode": "path_traced" });
        assert!(call(&mut editor, "change_view_settings", traced).is_err());
        editor.can_path_trace = true;
        let still = json!({ "mode": "static" });
        call(&mut editor, "change_view_settings", still).unwrap();
        let scene = call(&mut editor, "get_scene", json!({})).unwrap();
        assert_eq!(scene["drawn"]["mode"], "static");

        // Nothing plays in a static picture, also in the full window.
        editor.run_for_tool(Command::PlayFullWindow);
        for next in [
            ("play", json!({ "action": "play" })),
            ("change_view_settings", json!({ "mode": "realtime" })),
        ] {
            let still = json!({ "mode": "static" });
            call(&mut editor, "change_view_settings", still).unwrap();
            assert!(editor.play == Play::Paused && editor.still);
            call(&mut editor, next.0, next.1).unwrap();
            assert!(editor.play == Play::Playing && !editor.still && editor.full_window);
        }
    }

    #[test]
    fn lamps_keep_the_size_and_direction_that_they_are_given() {
        let mut editor = Editor::new(None, None);
        let new = json!({ "objects": [
            { "name": "A", "shape": "lamp", "light_type": "rectangle" },
            { "name": "B", "shape": "lamp", "light_type": "rectangle", "scale": [2, 1, 1] },
            { "name": "C", "shape": "lamp", "light_type": "spot", "rotation": [0, 0, 0] },
        ] });
        call(&mut editor, "add_objects", new).unwrap();
        let count = editor.document.objects.len();
        let [a, b, c] = [3, 2, 1].map(|back| editor.document.objects[count - back].clone());
        assert_eq!((a.scale, a.rotation.x), (glam::Vec3::ONE, -90.0));
        assert_eq!((b.scale.x, b.rotation.x), (2.0, -90.0));
        assert_eq!((c.scale.x, c.rotation.x), (0.1, 0.0));
    }

    #[test]
    fn tools_are_described_for_mcp() {
        // Claude Code cuts off what is longer.
        assert!(INSTRUCTIONS.len() < 4096, "{}", INSTRUCTIONS.len());
        let tools = list();
        for tool in &tools {
            let inputs = Value::Object((*tool.input_schema).clone());
            assert_eq!(inputs["type"], "object", "{}", tool.name);
            let about = tool.description.as_ref().unwrap();
            assert!(about.len() < 4096, "{}", tool.name);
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
    fn an_animation_can_be_made_and_changed() {
        let mut editor = editor();
        let key = |time: f32, value: Value| json!({ "object": "Cube", "property": "position", "time": time, "value": value });
        let given = json!({ "name": "Jump", "length": 1, "keys": [
            key(0.0, json!([0, 0.5, 0])), key(0.5, json!([0, 3, 0])), key(1.0, json!([0, 0.5, 0])),
        ]});
        call(&mut editor, "add_clip", given.clone()).unwrap();
        assert!(
            call(&mut editor, "add_clip", given).is_err(),
            "the name is taken"
        );
        let cube = call(&mut editor, "get_objects", json!({ "objects": ["Cube"] })).unwrap();
        assert_eq!(
            cube[0]["keys"][0]["keys"][1]["value"],
            json!([0.0, 3.0, 0.0])
        );
        assert_eq!(cube[0]["keys"][0]["clip"], "Jump");
        call(
            &mut editor,
            "show_animation",
            json!({ "clip": "Jump", "time": 0.5 }),
        )
        .unwrap();
        assert_eq!(editor.shown(&editor.document.objects[1]).position.y, 3.0);

        let before = editor.document.clone();
        let light = json!({ "object": "Cube", "property": "power", "time": 0, "value": 3 });
        for keys in [
            json!([key(0.2, json!([0, 9, 0])), key(1.5, json!([0, 0, 0]))]),
            json!([key(0.2, json!(4))]),
            json!([light]),
            json!([{ "object": "Cube", "property": "shape", "time": 0, "value": 3 }]),
            json!([{ "object": "Cube", "property": "scale", "time": 0, "value": [0, 1, 1] }]),
        ] {
            let given = json!({ "clip": "Jump", "keys": keys });
            assert!(call(&mut editor, "set_keys", given).is_err());
        }
        assert!(
            call(
                &mut editor,
                "change_clip",
                json!({ "clip": "Jump", "length": 0.5 })
            )
            .is_err()
        );
        assert_eq!(editor.document, before);

        let given = json!({ "clip": "Jump", "name": "Hop", "repeats": false });
        call(&mut editor, "change_clip", given).unwrap();
        let old = json!({ "object": "Cube", "property": "position", "time": 1 });
        let given = json!({ "clip": "Hop", "keys": [old] });
        call(&mut editor, "delete_keys", given.clone()).unwrap();
        assert!(call(&mut editor, "delete_keys", given).is_err());
        assert_eq!(editor.document.objects[1].tracks[0].keys.len(), 2);
        call(&mut editor, "delete_clip", json!({ "clip": "Hop" })).unwrap();
        assert!(editor.document.objects[1].tracks.is_empty());
        call(&mut editor, "undo", json!({ "steps": 3 })).unwrap();
        assert_eq!(editor.document, before);
    }

    #[test]
    fn deleting_keeps_what_is_selected() {
        let mut editor = editor();
        editor.selected = vec![2];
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
        assert!(editor.selected.is_empty() && editor.document.objects.len() == 2);
    }

    #[test]
    fn an_edited_mesh_is_kept_until_another_shape_is_chosen() {
        use crate::mesh_edit::MeshCommand;
        let mut editor = editor();
        editor.selected = vec![1];
        for command in [
            MeshCommand::Toggle,
            MeshCommand::SelectAll,
            MeshCommand::Subdivide,
        ] {
            editor.run_for_tool(Command::Mesh(command));
        }
        let mesh = editor.document.objects[1].mesh.clone().unwrap();
        let cube = json!({ "objects": ["Cube"] });
        let known = call(&mut editor, "get_objects", cube.clone()).unwrap();
        assert_eq!(known[0]["mesh"], json!({ "points": 26, "faces": 24 }));
        let mut set = |set: Value| {
            let changes = json!({ "changes": [{ "object": "Cube", "set": set }] });
            call(&mut editor, "change_objects", changes).unwrap();
            editor.document.objects[1].mesh.clone()
        };
        assert!(set(json!({ "color": [1, 0, 0] })).unwrap().is(&mesh));
        assert!(set(json!({ "shape": "cube" })).is_none());

        // While its mesh is edited, all of the object is deleted.
        editor.run_for_tool(Command::Mesh(MeshCommand::SelectAll));
        call(&mut editor, "delete_objects", cube).unwrap();
        assert!(editor.document.objects.len() == 4 && editor.editing.is_none());
    }

    #[test]
    fn deleting_an_object_leaves_selected_keys() {
        let mut editor = editor();
        editor.selected = vec![1];
        editor.run_for_tool(Command::Animate(Action::AddKeys));
        editor.timeline.select_key(1, Property::Location, 0.0);
        assert!(editor.timeline.has_selected_keys());
        call(
            &mut editor,
            "delete_objects",
            json!({ "objects": ["Lamp"] }),
        )
        .unwrap();
        assert_eq!(editor.document.objects.len(), 4);
        assert!(!editor.document.objects[1].tracks.is_empty());
    }

    #[test]
    fn several_objects_can_be_selected() {
        let mut editor = editor();
        let given = json!({ "objects": ["Ground", "Lamp"] });
        call(&mut editor, "select_objects", given).unwrap();
        call(
            &mut editor,
            "delete_objects",
            json!({ "objects": ["Cube"] }),
        )
        .unwrap();
        assert_eq!(editor.selected, [0, 1]);
        let scene = call(&mut editor, "get_scene", json!({})).unwrap();
        assert_eq!(scene["selected"], json!(["Ground", "Lamp"]));
        call(&mut editor, "undo", json!({})).unwrap();
        assert_eq!(editor.document.objects.len(), 5);
        call(&mut editor, "select_objects", json!({})).unwrap();
        assert!(editor.selected.is_empty());
    }

    #[test]
    fn adding_leaves_the_selection() {
        let mut editor = editor();
        editor.selected = vec![2];
        call(
            &mut editor,
            "add_objects",
            json!({ "objects": [{ "shape": "cube" }] }),
        )
        .unwrap();
        call(
            &mut editor,
            "duplicate_objects",
            json!({ "objects": ["Cube"] }),
        )
        .unwrap();
        assert_eq!(editor.selected, [2]);
    }

    #[test]
    fn an_example_hides_the_scene_before_it() {
        let mut editor = editor();
        call(&mut editor, "add_clip", json!({ "name": "Old" })).unwrap();
        let given = json!({ "example": "demo", "discard_changes": true });
        call(&mut editor, "open_scene", given).unwrap();
        for (tool, given) in [
            ("get_objects", json!({ "objects": ["Cube"] })),
            ("select_objects", json!({ "objects": ["Cube"] })),
            ("move_camera", json!({ "object": "Cube" })),
            ("take_picture", json!({ "clip": "Old" })),
        ] {
            assert!(call(&mut editor, tool, given).is_err(), "{tool}");
        }
        call(&mut editor, "move_camera", json!({})).unwrap();
        call(&mut editor, "take_picture", json!({ "time": 1 })).unwrap();
    }

    #[test]
    fn models_come_in_with_their_own_look() {
        let path = crate::model::tests::write_square("tool", [0, 1, 2, 0, 2, 3]);
        let mut editor = editor();
        let before = editor.document.clone();
        editor.selected = vec![2];
        let place = json!({ "model": "Square", "position": [4, 0, 1] });
        assert!(call(&mut editor, "place_model", place.clone()).is_err());
        let imported = call(&mut editor, "import_model", json!({ "file": path })).unwrap();
        assert_eq!(imported["added"], "Square");
        assert_eq!(imported["pieces"].as_array().unwrap().len(), 1);
        assert_eq!(editor.document.objects, before.objects);
        let added = call(&mut editor, "place_model", place).unwrap();
        let name = added["added"][0].as_str().unwrap().to_string();
        assert_eq!(editor.selected, [2]);
        let known = call(&mut editor, "get_objects", json!({ "objects": [name] })).unwrap();
        assert_eq!(known[0]["shape"], "model");
        assert_eq!(known[0]["position"], json!([4.0, 0.0, 1.0]));
        assert!(known[0].get("color").is_none());
        for set in [json!({ "color": [1, 0, 0] }), json!({ "shape": "cube" })] {
            let given = json!({ "changes": [{ "object": name, "set": set }] });
            assert!(call(&mut editor, "change_objects", given).is_err());
        }
        let given = json!({ "changes": [{ "object": name, "set": { "scale": [2, 2, 2] } }] });
        call(&mut editor, "change_objects", given).unwrap();

        // Saved and opened again next to the model, and without it.
        let folder = path.parent().unwrap();
        editor.save_file(folder.join("scene.json")).unwrap();
        let listed = call(&mut editor, "list_scenes", json!({})).unwrap();
        assert_eq!(listed["models"], json!(["square.gltf"]));
        let open = json!({ "file": "scene.json" });
        let opened = call(&mut editor, "open_scene", open.clone()).unwrap();
        assert_eq!(opened["problems"], json!([]));
        let scene = call(&mut editor, "get_scene", json!({})).unwrap();
        assert_eq!(scene["files"][0]["used_by"], 1);
        let gone = json!({ "files": ["Square"] });
        assert!(call(&mut editor, "delete_materials", gone).is_err());
        call(
            &mut editor,
            "place_model",
            json!({ "model": "square.gltf" }),
        )
        .unwrap();
        call(&mut editor, "undo", json!({})).unwrap();
        assert_eq!(editor.document.objects.len(), before.objects.len() + 1);
        assert!(call(&mut editor, "import_model", json!({ "file": "scene.json" })).is_err());
        std::fs::remove_file(&path).unwrap();
        let opened = call(&mut editor, "open_scene", open).unwrap();
        assert_eq!(opened["problems"].as_array().unwrap().len(), 1);
        std::fs::remove_dir_all(folder).unwrap();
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
        assert_eq!(rest["objects"].as_array().unwrap().len(), 5);
        assert!(rest["more"].is_null());
    }

    #[test]
    fn a_new_project_can_start_from_a_template() {
        let folder = std::env::temp_dir().join(format!("maximus-begins-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut editor = editor();
        editor.save_file(folder.join("first.json")).unwrap();
        for (given, problem) in [
            (json!({ "template": "Castle" }), "Third Person Game"),
            (json!({ "template": "Architecture" }), "name"),
            (json!({ "name": "first" }), "exists"),
            (json!({ "name": "../second" }), "Give only the name"),
        ] {
            let error = call(&mut editor, "new_scene", given).unwrap_err();
            assert!(error.contains(problem), "{error}");
        }
        let given = json!({ "template": "first person game", "name": "Yard" });
        call(&mut editor, "new_scene", given).unwrap();
        assert_eq!(editor.path(), Some(&*folder.join("Yard/Yard.maximus")));
        assert!(folder.join("Yard/Yard Files/drone.glb").exists());
        call(&mut editor, "new_scene", json!({ "name": "Plain" })).unwrap();
        // Beside the folder of the other one, not in it.
        assert_eq!(editor.path(), Some(&*folder.join("Plain/Plain.maximus")));
        let again = call(&mut editor, "new_scene", json!({ "name": "Yard" }));
        assert!(again.unwrap_err().contains("exists"));
        // One without a name gets its folder once it is saved.
        editor.preferences.recent = vec![folder.join("Plain/Plain.maximus")];
        call(&mut editor, "new_scene", json!({})).unwrap();
        call(&mut editor, "save_scene", json!({ "file": "Late" })).unwrap();
        assert_eq!(editor.path(), Some(&*folder.join("Late/Late.maximus")));
        let listed = call(&mut editor, "list_scenes", json!({})).unwrap();
        let all = ["Late.maximus", "Plain.maximus", "Yard.maximus"];
        assert_eq!(listed["files"], json!(all));
        call(&mut editor, "open_scene", json!({ "file": "Plain" })).unwrap();
        assert_eq!(editor.path(), Some(&*folder.join("Plain/Plain.maximus")));
        assert_eq!(editor.document.objects.len(), 5);
        std::fs::remove_dir_all(folder).unwrap();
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
        assert!(
            !editor.is_unsaved() && editor.path() == Some(&folder.join("second/second.maximus"))
        );
        call(&mut editor, "open_scene", json!({ "file": "first" })).unwrap();
        assert_eq!(editor.document.objects.len(), 5);
        // Saving keeps the old ending, until the new one is asked for.
        call(&mut editor, "save_scene", json!({})).unwrap();
        assert!(!folder.join("first.maximus").exists());
        call(
            &mut editor,
            "save_scene",
            json!({ "file": "first.maximus" }),
        )
        .unwrap();
        assert!(folder.join("first.maximus").exists() && folder.join("first.json").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_picture_shows_what_fell() {
        let mut editor = editor();
        let ball = json!({ "name": "High", "shape": "sphere", "position": [9, 8, 9],
            "body": "moving", "mass": 2, "bounce": 0.5 });
        call(&mut editor, "add_objects", json!({ "objects": [ball] })).unwrap();
        assert_eq!(editor.document.objects.last().unwrap().body, Body::Moving);
        let mut height = |time: f32| {
            let given = json!({ "time": time }).as_object().cloned().unwrap();
            let mut found = 0.0;
            run(&mut editor, "take_picture", given, |order| {
                let ball = order.scene.objects.iter().rfind(|o| o.motion.is_some());
                found = ball.unwrap().transform_at(order.frame.time).w_axis.y;
                Ok(Vec::new())
            })?;
            Ok::<f32, String>(found)
        };
        assert!((height(0.0).unwrap() - 8.0).abs() < 0.01);
        assert!((height(20.0).unwrap() - 1.0).abs() < 0.05);
        assert!(height(61.0).is_err());
    }

    #[test]
    fn a_camera_can_be_placed_and_rendered() {
        let mut editor = editor();
        let view = editor.camera;
        let camera = json!({ "shape": "camera", "name": "Shot", "focal_length": 50 });
        call(&mut editor, "add_objects", json!({ "objects": [camera] })).unwrap();
        let place = find_camera(&editor, "Shot").unwrap();
        let added = editor.document.objects[place].clone();
        assert!(added.position.distance(view.position) < 1e-4);
        assert_eq!(added.focal_length, 50.0);

        let given = json!({ "camera": "Shot", "position": [0, 2, 9], "target": [0, 2, 0] });
        call(&mut editor, "aim_camera", given).unwrap();
        let seen = editor.document.objects[place].as_camera();
        assert!(seen.forward().distance(Vec3::NEG_Z) < 1e-5);
        assert!(editor.camera == view);
        call(&mut editor, "undo", json!({})).unwrap();
        assert_eq!(editor.document.objects[place], added);

        let size = json!({ "camera": "Shot", "width": 320 });
        assert_eq!(
            call(&mut editor, "take_picture", size).unwrap(),
            "320 x 180 pixels"
        );
        let keys =
            json!([{ "object": "Shot", "property": "position", "time": 1, "value": [50, 2, 9] }]);
        let clip = json!({ "name": "Ride", "length": 2, "keys": keys });
        call(&mut editor, "add_clip", clip).unwrap();
        let given = json!({ "camera": "Shot", "clip": "Ride", "time": 1 });
        let given = given.as_object().cloned().unwrap();
        run(&mut editor, "take_picture", given, |order| {
            assert_eq!(order.frame.camera.position.x, 50.0);
            Ok(Vec::new())
        })
        .unwrap();
        call(&mut editor, "delete_clip", json!({ "clip": "Ride" })).unwrap();
        let set = |set: Value| json!({ "changes": [{ "object": "Shot", "set": set }] });
        assert!(
            call(
                &mut editor,
                "change_objects",
                set(json!({ "shape": "cube" }))
            )
            .is_err()
        );
        assert!(
            call(
                &mut editor,
                "change_objects",
                set(json!({ "filmback": "imax" }))
            )
            .is_err()
        );
        call(
            &mut editor,
            "change_objects",
            set(json!({ "filmback": "square" })),
        )
        .unwrap();

        let size = json!({ "camera": "Shot", "width": 1920 });
        let drawn = call(&mut editor, "take_picture", size).unwrap();
        assert_eq!(drawn, "1080 x 1080 pixels");

        call(&mut editor, "move_camera", json!({ "pilot": "Shot" })).unwrap();
        assert_eq!(editor.piloted(), Some(place));
        call(&mut editor, "move_camera", json!({ "side": "top" })).unwrap();
        assert_eq!(editor.piloted(), None);
        assert_eq!(editor.document.objects[place].position, added.position);

        assert!(
            call(
                &mut editor,
                "render_cameras",
                json!({ "cameras": ["Cube"] })
            )
            .is_err()
        );
        let mine = editor.pictures.output.clone();
        call(&mut editor, "render_cameras", json!({ "width": 640 })).unwrap();
        assert_eq!(editor.pictures.output, mine);
        let still = editor.pictures.next().unwrap();
        editor.pictures.progress = (1, 64);
        assert_eq!(still.size, UVec2::splat(640));
        assert_eq!(still.folder, folder(&editor).unwrap());
        assert!(
            call(
                &mut editor,
                "delete_objects",
                json!({ "objects": ["Shot"] })
            )
            .is_err()
        );
        call(&mut editor, "stop_rendering", json!({})).unwrap();
        call(
            &mut editor,
            "delete_objects",
            json!({ "objects": ["Shot"] }),
        )
        .unwrap();
    }

    #[test]
    fn folders_can_be_changed() {
        let mut editor = editor();
        call(&mut editor, "add_material", json!({ "name": "Paint" })).unwrap();
        let before = editor.document.clone();
        let mut folders = |given| call(&mut editor, "change_folders", given);
        for list in ["objects", "assets"] {
            let given = json!({ "list": list, "action": "add", "folder": "Props" });
            folders(given).unwrap();
        }
        let given = json!({ "list": "objects", "action": "move", "folder": "Props",
            "items": ["Cube"] });
        folders(given).unwrap();
        let given = json!({ "list": "assets", "action": "move", "folder": "Props",
            "items": ["Paint"] });
        folders(given).unwrap();
        let given = json!({ "list": "objects", "action": "rename", "folder": "Props",
            "new_name": "Boxes" });
        let answer = folders(given).unwrap();
        assert_eq!(answer["objects"], json!({ "Boxes": ["Cube"] }));
        assert_eq!(answer["assets"], json!({ "Props": ["Paint"] }));
        let given = json!({ "list": "objects", "action": "move", "folder": "Nowhere",
            "items": ["Cube"] });
        assert!(folders(given).is_err());
        let given = json!({ "list": "objects", "action": "add", "folder": "More",
            "items": ["Cube"] });
        assert_eq!(
            folders(given.clone()).unwrap()["objects"]["More"],
            json!(["Cube"])
        );
        // The name is taken, so they go into the one that was made.
        let answer = folders(given).unwrap();
        assert_eq!(answer["objects"]["More"], json!([]));
        assert_eq!(answer["objects"]["More 2"], json!(["Cube"]));
        let given = json!({ "list": "objects", "action": "delete", "folder": "More",
            "items": ["Cube"] });
        assert!(folders(given).is_err());
        let given = json!({ "list": "assets", "action": "delete", "folder": "Props" });
        assert_eq!(folders(given).unwrap()["assets"], json!({}));
        // Nothing has to be drawn again.
        assert!(before.looks_like(&editor.document));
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
