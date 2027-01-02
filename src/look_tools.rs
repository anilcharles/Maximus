//! What AI tools see of a scene without a picture: what is at a point, how things move while the
//! scene plays, how sounds are, and what drawing costs. Also what stands on the ground.

use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

use glam::{Quat, UVec2, Vec2, Vec3};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    animation::{Moves, Property},
    camera::Camera,
    cue_player,
    cues::{self, Cue, CueKind, Values, word},
    document::{Document, Object, Shape},
    editor::{Editor, Mode, Play},
    editor_ui::technique,
    file_assets::FileKind,
    game::Game,
    physics::Physics,
    settings::{PRESETS, SCALES},
    sky::Lighting,
    sound_files::SoundFile,
    sound_tools::find_sound,
    synth_player::{self, Clip, Clips},
    synth_ui::{BARS, FRAMES, TONES, bars, tones},
    technique_ui::{GROUPS, PATH_TRACED, cost, needed_by, presets_with},
    tools::{
        Nothing, Outcome, asset_file, find_all, needs_editing, needs_list, point, seen_from, shown,
    },
    widgets::{GO, HALT},
};

/// The most points that one call looks at.
const MOST_POINTS: usize = 500;
/// The editor stands still while it looks, which takes long on models with millions of triangles.
const LONGEST_LOOK: Duration = Duration::from_secs(if cfg!(test) { 600 } else { 4 });
/// How many moving objects are listed at once.
const PAGE: usize = 200;
/// The first seconds of a sound that are looked at.
const HEARD: f32 = 60.0;
const SYNTH_RATE: f32 = 48_000.0;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FindSurface {
    /// Points of a picture, each with how far it is from the left and from the top: [0, 0] is the top left corner
    /// and [1, 1] the bottom right one. The picture is the one that take_picture makes with the same width, height,
    /// camera, position and target.
    #[serde(default)]
    picture: Vec<[f32; 2]>,
    width: Option<u32>,
    height: Option<u32>,
    camera: Option<String>,
    position: Option<[f32; 3]>,
    target: Option<[f32; 3]>,
    /// Looks straight down from these places, to find the floor or the ground there. Start below the roof to
    /// find the floor of a room, and high up for a landscape.
    #[serde(default)]
    below: Vec<[f32; 3]>,
    /// Looks from one place towards another and beyond it, for what is in between or behind.
    #[serde(default)]
    lines: Vec<Line>,
    /// Names of objects to look through.
    #[serde(default)]
    without: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Line {
    from: [f32; 3],
    to: [f32; 3],
}

/// If rays stop at it: not at what is only a place, or is looked through.
fn stops_rays(object: &Object) -> bool {
    object.has_surface() || object.shape == Shape::Lamp || object.shape == Shape::Generator
}

struct Found {
    index: usize,
    place: Vec3,
    far: f32,
    /// Away from the surface, if it has a side there.
    facing: Option<Vec3>,
}

/// The first surface on the way, without the objects at some places in the list.
fn first_surface(editor: &Editor, from: Vec3, along: Vec3, without: &[usize]) -> Option<Found> {
    let along = along.try_normalize()?;
    let hit = |from: Vec3| {
        let counts =
            |index: usize, object: &Object| stops_rays(object) && !without.contains(&index);
        editor.hit_from(from, along, counts)
    };
    let (index, far) = hit(from)?;
    let place = from + along * far;
    // Three points close to each other tell which way it faces.
    let aside = (far * 1e-3).clamp(1e-3, 0.05);
    let (right, up) = along.any_orthonormal_pair();
    let near = |side: Vec3| {
        let (other, far) = hit(from + side)?;
        (other == index).then_some(from + side + along * far)
    };
    let facing = [1.0, -1.0].into_iter().find_map(|sign| {
        let a = near(right * sign * aside)? - place;
        let b = near(up * sign * aside)? - place;
        // On the other side of an edge it would be far away.
        if a.length().max(b.length()) > aside * 40.0 {
            return None;
        }
        let normal = a.cross(b).try_normalize()?;
        Some(if normal.dot(along) > 0.0 {
            -normal
        } else {
            normal
        })
    });
    Some(Found {
        index,
        place,
        far,
        facing,
    })
}

/// Three numbers after the point are a millimeter.
fn rounded(place: Vec3) -> Value {
    // Without -0.
    shown(&(((place * 1000.0).round() / 1000.0) + Vec3::ZERO))
}

pub fn find_surface(editor: &mut Editor, given: FindSurface) -> Result<Outcome, String> {
    needs_list(editor)?;
    if editor.play != Play::Stopped {
        return Err("The scene is playing, and this finds things only where they start. get_game says where they \
                    are now. Or stop it first: play with the action stop."
            .into());
    }
    let count = given.picture.len() + given.below.len() + given.lines.len();
    if count == 0 {
        return Err("Give points of a picture, places to look down from, or lines.".into());
    }
    if count > MOST_POINTS {
        return Err(format!("One call looks at up to {MOST_POINTS} points."));
    }
    let without = match given.without.is_empty() {
        true => Vec::new(),
        false => find_all(editor, &given.without)?,
    };
    let began = Instant::now();
    let describe = |from: Vec3, along: Vec3| {
        if began.elapsed() > LONGEST_LOOK {
            return Err(TOO_SLOW.to_string());
        }
        let Some(found) = first_surface(editor, from, along, &without) else {
            return Ok(Value::Null);
        };
        Ok(json!({
            "object": editor.document.objects[found.index].name,
            "position": rounded(found.place),
            "facing": found.facing.map(rounded),
            "distance": (f64::from(found.far) * 1000.0).round() / 1000.0,
        }))
    };
    let mut answer = json!({});
    if !given.picture.is_empty() {
        let view = (given.position, given.target);
        let (size, camera) = seen_from(
            editor,
            [given.width, given.height],
            given.camera.as_deref(),
            view,
            editor.moves(),
            editor.shown_time(),
        )?;
        let camera = camera.unwrap_or(editor.camera);
        let seen = given.picture.iter().map(|&[x, y]| {
            if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
                return Err("The points of a picture are from [0, 0] to [1, 1].".to_string());
            }
            describe(camera.position, ray_at(&camera, size, Vec2::new(x, y)))
        });
        answer["picture"] = seen.collect::<Result<_, _>>()?;
    }
    if !given.below.is_empty() {
        let places = given.below.iter();
        let seen = places.map(|&place| describe(point(place)?, Vec3::NEG_Y));
        answer["below"] = seen.collect::<Result<_, String>>()?;
    }
    if !given.lines.is_empty() {
        let seen = given.lines.iter().map(|line| {
            let (from, to) = (point(line.from)?, point(line.to)?);
            if from.distance(to) < 1e-4 {
                return Err("A line needs two different places.".to_string());
            }
            describe(from, to - from)
        });
        answer["lines"] = seen.collect::<Result<_, _>>()?;
    }
    Ok(Outcome::Tell(answer))
}

const TOO_SLOW: &str =
    "This takes too long, because there are so many triangles here. Ask for fewer at once.";

/// Where a camera looks at a point of its picture, from the top left corner.
fn ray_at(camera: &Camera, size: UVec2, place: Vec2) -> Vec3 {
    let aspect = size.x as f32 / size.y as f32;
    camera.ray(Vec2::new(place.x * 2.0 - 1.0, 1.0 - place.y * 2.0), aspect)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StandObjects {
    /// The names of the objects, or of folders with objects. Each stands on what is below it, but not on another one
    /// of these: to stack things, call this once for each layer.
    objects: Vec<String>,
    /// Keeps them as they are to each other, for a building or a car that is made of several objects: all move by
    /// the same amount, until what stands lowest is nowhere above the ground, also at its corners. Smoke, lights and
    /// the like move along. The answer says how far the ground then reaches up into it on a slope.
    #[serde(default)]
    together: bool,
    /// How many meters of them are in the ground, for the roots of a tree or a house on a slope. 0 if left out.
    #[serde(default)]
    sink: f32,
    /// Turns them as the ground slopes, such as a rock or a car. They stay upright if left out.
    #[serde(default)]
    follow_slope: bool,
}

pub fn stand_objects(editor: &mut Editor, given: StandObjects) -> Result<Outcome, String> {
    needs_editing(editor)?;
    if !given.sink.is_finite() {
        return Err("`sink` has to be a number.".into());
    }
    if given.together && given.follow_slope {
        return Err("Give either `together` or `follow_slope`.".into());
    }
    let mut names = Vec::new();
    for name in &given.objects {
        let objects = editor.document.objects.iter();
        let is_object = objects.clone().any(|object| object.name == *name);
        let inside = objects.filter(|object| object.folder.as_ref() == Some(name));
        let inside: Vec<_> = inside.map(|object| object.name.clone()).collect();
        match is_object || inside.is_empty() {
            true => names.push(name.clone()),
            false => names.extend(inside),
        }
    }
    let places = find_all(editor, &names)?;
    // From here, everything is below. Not higher than needed, which would make it less exact.
    let others = editor
        .document
        .objects
        .iter()
        .filter(|object| stops_rays(object));
    let sky = others.map(|object| box_of(editor, object)[1].y);
    let sky = sky.filter(|y| y.is_finite()).fold(0.0, f32::max) + 1.0;
    let mut changed = Vec::new();
    let mut parts = Vec::new();
    let began = Instant::now();
    let (mut moved, mut nothing) = (Vec::new(), Vec::new());
    for &place in &places {
        let object = &editor.document.objects[place];
        let name = &object.name;
        let stands =
            (object.has_surface() && object.shape != Shape::Terrain) || object.shape == Shape::Lamp;
        // Such as the smoke of a chimney, which moves along with the house.
        let goes_along = given.together && object.shape != Shape::Terrain;
        if !stands && !goes_along {
            return Err(format!("{name:?} is nothing that stands on the ground."));
        }
        if object
            .tracks
            .iter()
            .any(|track| track.property == Property::Location)
        {
            return Err(format!(
                "{name:?} has keys for its position in a clip, which decide where it is."
            ));
        }
        if given.together {
            if stands {
                parts.push((place, box_of(editor, object)));
            }
            continue;
        }
        if began.elapsed() > LONGEST_LOOK {
            return Err(TOO_SLOW.into());
        }
        let [_, high] = box_of(editor, object);
        // From its top, so that a thing in a house doesn't land on the roof. What is below the ground
        // altogether comes up.
        let [from, sky] = [high.y + 0.01, sky].map(|y| object.position.with_y(y));
        let found = first_surface(editor, from, Vec3::NEG_Y, &places)
            .or_else(|| first_surface(editor, sky, Vec3::NEG_Y, &places));
        let Some(found) = found else {
            nothing.push(name.clone());
            continue;
        };
        let mut object = object.clone();
        if given.follow_slope {
            let up = found.facing.filter(|up| up.y > 0.1).unwrap_or(Vec3::Y);
            let turn = object.turn();
            object.set_turn(Quat::from_rotation_arc(turn * Vec3::Y, up) * turn);
            let [low, _] = editor.library.corners(&object);
            // It keeps its x and z, and its lower side is on the slope there.
            let above = -(low.y * object.scale.y + given.sink);
            object.position.y = found.place.y + above / up.y;
        } else {
            let [low, _] = box_of(editor, &object);
            object.position.y += found.place.y - low.y - given.sink;
        }
        object.check()?;
        moved.push(json!({
            "name": object.name,
            "position": rounded(object.position),
            "on": editor.document.objects[found.index].name,
        }));
        changed.push((place, object));
    }
    if given.together {
        let Some(ground) = ground_below(editor, &parts, &places, sky)? else {
            return Err(
                "There is nothing below them, or none of them can stand on the ground.".into(),
            );
        };
        let by = ground.by - given.sink;
        for &place in &places {
            let mut object = editor.document.objects[place].clone();
            object.position.y += by;
            object.check()?;
            changed.push((place, object));
        }
        for (place, object) in changed {
            editor.document.objects[place] = object;
        }
        let what = format!("Put {} objects on the ground together", places.len());
        let answer = json!({
            "moved_up_by": shown(&by),
            "objects": places.len(),
            "on": ground.on,
            "ground_reaches_up_into_it": shown(&(ground.most - by).max(0.0)),
        });
        return Ok(Outcome::Done(what, answer));
    }
    for (place, object) in changed {
        editor.document.objects[place] = object;
    }
    let what = match &moved[..] {
        [] => return Err("There is nothing below any of them.".into()),
        [_] => format!("Put {} on the ground", moved[0]["name"]),
        all => format!("Put {} objects on the ground", all.len()),
    };
    let answer = json!({ "moved": moved, "nothing_below": nothing });
    Ok(Outcome::Done(what, answer))
}

/// What is below the lowest parts of a building.
struct Ground {
    /// How far the building goes up until it is nowhere above the ground, and until it is nowhere in it.
    by: f32,
    most: f32,
    /// The names of what it stands on.
    on: BTreeSet<String>,
}

fn ground_below(
    editor: &Editor,
    parts: &[(usize, [Vec3; 2])],
    without: &[usize],
    sky: f32,
) -> Result<Option<Ground>, String> {
    let began = Instant::now();
    let lowest = (parts.iter().map(|(_, [low, _])| low.y)).fold(f32::INFINITY, f32::min);
    let mut ground: Option<Ground> = None;
    // What stands on the ground, and not a roof or a door handle.
    let stand = parts.iter().filter(|(_, [low, _])| low.y < lowest + 0.1);
    for (place, [low, high]) in stand {
        // Its corners, the middles of its sides and its own middle. Not quite at the edge, where a thing
        // beside it could be.
        let middle = editor.document.objects[*place].position;
        let steps = [0.01, 0.5, 0.99];
        let around = steps
            .iter()
            .flat_map(|x| steps.map(|z| Vec3::new(*x, 0.0, z)));
        let places = around.map(|part| *low + (*high - *low) * part);
        for place in places.chain([middle]) {
            if began.elapsed() > LONGEST_LOOK {
                return Err(
                    "This takes too long, because there are so many triangles here. Use \
                            find_surface for a few places below it, then change_objects."
                        .into(),
                );
            }
            let found = [high.y + 0.01, sky].into_iter().find_map(|y| {
                editor
                    .hit_from(place.with_y(y), Vec3::NEG_Y, |index, object| {
                        stops_rays(object) && !without.contains(&index)
                    })
                    .map(|(index, far)| (index, y - far))
            });
            let Some((index, height)) = found else {
                continue;
            };
            let up = height - low.y;
            let ground = ground.get_or_insert(Ground {
                by: up,
                most: up,
                on: BTreeSet::new(),
            });
            ground.by = ground.by.min(up);
            ground.most = ground.most.max(up);
            ground
                .on
                .insert(editor.document.objects[index].name.clone());
        }
    }
    Ok(ground)
}

/// The lowest and highest x, y and z that an object reaches, before it moves.
fn box_of(editor: &Editor, object: &Object) -> [Vec3; 2] {
    crate::tools::box_around(editor, object)
}

/// The places of the objects that scripts made and that are still there. `own` is how many the scene has.
pub fn made_by_scripts(document: &Document, own: usize) -> Vec<usize> {
    let places = own..document.objects.len();
    places
        .filter(|place| !document.objects[*place].hidden)
        .collect()
}

/// Where an object is in a game or a clip, and how it moves.
pub fn where_now(
    document: &Document,
    physics: Option<&Physics>,
    place: usize,
    moves: Moves,
    time: f32,
) -> Value {
    let object = &document.objects[place];
    let posed = document.posed(object, moves, time);
    let now = physics.and_then(|physics| physics.place_now(place));
    let (position, turn) = now.unwrap_or((posed.position, posed.turn()));
    let mut value = json!({
        "name": object.name,
        "position": rounded(position),
        "rotation": rounded(crate::document::angles_of(turn)),
        "hidden": object.hidden,
    });
    let speed = physics.map_or(Vec3::ZERO, |physics| physics.velocity(place));
    if speed.length() > 1e-3 {
        value["velocity"] = rounded(speed);
    }
    value
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetGame {
    /// The names of objects to look at. Those that scripts made, such as enemies and bullets, if left out.
    #[serde(default)]
    objects: Vec<String>,
}

pub fn get_game(editor: &mut Editor, given: GetGame) -> Result<Outcome, String> {
    needs_list(editor)?;
    let state = match editor.play {
        Play::Stopped => {
            return Err("Nothing plays. Start it with play, or use try_game.".into());
        }
        Play::Playing => "playing",
        Play::Paused => "paused",
    };
    let document = editor
        .game
        .as_ref()
        .map_or(&editor.document, Game::document);
    let physics = editor.physics.as_ref();
    let own = editor.document.objects.len();
    let objects = document.objects.iter().enumerate();
    let made = made_by_scripts(document, own);
    let made = |index: usize| made.binary_search(&index).is_ok();
    for name in &given.objects {
        if !document.objects.iter().any(|object| object.name == *name) {
            return Err(format!("No object is called {name:?} in the game now."));
        }
    }
    let wanted = objects.filter(|(index, object)| match given.objects.is_empty() {
        true => made(*index),
        // Copies can have the same name.
        false => given.objects.contains(&object.name) && (*index < own || made(*index)),
    });
    let all: Vec<_> = wanted.map(|(index, _)| index).collect();
    let listed = all.iter().take(PAGE);
    let listed = listed.map(|&index| where_now(document, physics, index, Moves::Game, editor.time));
    let mut answer = json!({
        "play": state,
        "scene": editor.document.name,
        "time": shown(&editor.time),
        "camera": {
            "position": rounded(editor.camera.position),
            "target": rounded(editor.looks_at()),
        },
        "objects": listed.collect::<Vec<_>>(),
        "object_count": all.len(),
    });
    if let Some(game) = &editor.game {
        answer["shown"] = game.shown().into();
    }
    let sounds = editor.hearing.playing().iter();
    let sounds = sounds.filter(|playing| playing.fate.is_heard());
    let sounds = sounds.filter_map(|playing| document.sound(playing.sound));
    answer["sounds_now"] = sounds.map(|sound| sound.name.clone()).collect();
    Ok(Outcome::Tell(answer))
}

/// What a material, a model or a reusable object looks like, on its own in even light. Returns where to
/// look at it from, too.
pub fn studio(editor: &mut Editor, name: &str, aspect: f32) -> Result<(Document, Camera), String> {
    let document = &editor.document;
    let material = document.materials.iter().find(|known| known.name == name);
    let reusable = document.reusable_called(name).map(|known| known.id);
    let is_material = material.is_some();
    let mut things = if let Some(material) = material {
        if (material.draft()).is_some_and(|graph| graph.is_function()) {
            return Err(format!(
                "{name:?} is a function, which has no look of its own."
            ));
        }
        vec![Object {
            material: Some(material.id),
            ..Object::new(Shape::Sphere)
        }]
    } else if let Some(id) = reusable {
        vec![document.one_of(id, Vec3::ZERO)?]
    } else {
        let file = asset_file(editor, FileKind::Model, name.as_ref()).map_err(|_| {
            format!("No material, model or reusable object is called {name:?} in the assets.")
        })?;
        editor.placed_model(&file, Some(Vec3::ZERO), None)?.0
    };
    for thing in &mut things {
        thing.hidden = false;
    }
    let boxes = things.iter().map(|thing| box_of(editor, thing));
    let around = boxes.reduce(|[a, b], [low, high]| [a.min(low), b.max(high)]);
    let [low, high] = around
        .filter(|[low, high]| low.is_finite() && high.is_finite())
        .ok_or_else(|| format!("{name:?} is nothing that can be seen."))?;
    let (middle, size) = ((low + high) / 2.0, (high - low).length().max(0.01));
    let light = Lighting {
        sun_height: 42.0,
        sun_direction: -38.0,
        fog: 0.0,
        ..Lighting::default()
    };
    things.extend(light.objects());
    let mut stage = editor.document.clone();
    stage.objects = things;
    let from = match is_material {
        true => Vec3::Z,
        false => Vec3::new(0.55, 0.35, 1.0).normalize(),
    };
    // A sphere around the box fills most of the height, or of the width of a narrow picture.
    let far = size / aspect.min(1.0) * if is_material { 0.62 } else { 1.05 };
    Ok((stage, Camera::new(middle + from * far, middle)))
}

pub fn list_techniques(editor: &mut Editor, _: Nothing) -> Result<Outcome, String> {
    let traced = editor.is_path_tracing();
    let groups = GROUPS.iter().map(|(group, names)| {
        let techniques = names.iter().map(|&name| {
            let known = technique(name);
            let mut value = json!({
                "name": name,
                "title": known.title,
                "on": editor.settings.has(name),
                "about": format!("{} {}", known.about, known.more).trim(),
                "presets": presets_with(name),
            });
            if let Some(needed) = needed_by(name) {
                value["needs"] = needed.into();
            }
            let (tag, color, why) = cost(name);
            value["cost"] = match color {
                GO => format!("Saves {tag}. {why}"),
                HALT => format!("Adds {tag}. {why}"),
                _ => why,
            }
            .into();
            if let Some(time) = editor.gain(name) {
                value["more_ms_in_this_scene"] = shown(&(time * 1000.0));
            }
            let traced = traced && !PATH_TRACED.contains(&name);
            let why = traced.then_some(crate::technique_ui::NOT_TRACED);
            if let Some(why) = why.or_else(|| editor.why_idle(name)) {
                value["no_effect_now"] = why.into();
            }
            value
        });
        (group.to_string(), techniques.collect::<Value>())
    });
    Ok(Outcome::Tell(json!({
        "presets": PRESETS.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        "now": editor.settings.preset().map_or_else(|| editor.settings.to_string(), String::from),
        "how_to_write": format!(
            "For quality in change_view_settings: a preset, then + or - and a name for each difference, such as \
             high+volumetrics-gtao. scale{} to scale{} is the size that the picture is drawn at, in percent.",
            SCALES.start(), SCALES.end()
        ),
        "techniques": groups.collect::<serde_json::Map<_, _>>(),
    })))
}

/// How long to wait until the picture has settled, and how long to wait for a window that draws nothing.
const MEASURED: Duration = Duration::from_secs(3);
const LONGEST: Duration = Duration::from_secs(20);

pub fn measure_speed(editor: &mut Editor, _: Nothing) -> Result<Outcome, String> {
    if editor.show_start {
        return Err("No scene is open.".into());
    }
    if !editor.is_scene_seen() {
        editor.measured_since = None;
        return Err(
            "Another tab covers the scene, so it isn't drawn. The person can choose the tab of the scene.".into(),
        );
    }
    if editor.mode() == Mode::Static {
        editor.measured_since = None;
        return Err(
            "In Static, the scene is only drawn when something changes. Choose Realtime first: \
                    change_view_settings with the mode."
                .into(),
        );
    }
    if editor.measuring.is_some() {
        editor.measured_since = None;
        return Err(
            "The person is measuring every setting, so settings are switched all the time. Try again in a minute.".into(),
        );
    }
    // An AI tool can stop asking, and measure again much later.
    let since = editor.measured_since;
    let since = since.filter(|since| since.elapsed() < LONGEST * 2);
    let Some(since) = since else {
        editor.measured_since = Some(Instant::now());
        editor.frame_rate = Default::default();
        editor.costs = Default::default();
        return Ok(Outcome::Again(MEASURED));
    };
    let passed = since.elapsed();
    let [frame, processor, graphics] = editor.frame_rate.times();
    if passed < MEASURED || frame.is_none() && passed < LONGEST {
        return Ok(Outcome::Again(Duration::from_millis(500)));
    }
    editor.measured_since = None;
    let frame = frame.ok_or(
        "The editor drew nothing in this time. Its window may be minimized or behind others.",
    )?;
    let milliseconds = |seconds: f32| (f64::from(seconds) * 1e5).round() / 100.0;
    let mut costs: Vec<_> = (GROUPS.iter().flat_map(|(_, names)| *names))
        .filter(|name| editor.settings.has(name))
        .filter_map(|name| Some((*name, editor.costs.of(name)?)))
        .collect();
    costs.sort_by(|a, b| b.1.total_cmp(&a.1));
    let costs = costs.into_iter();
    let costs = costs.map(|(name, time)| json!({ "name": name, "ms": milliseconds(time) }));
    let size = editor.viewport.rect.size() * editor.pictures.scale;
    let mut answer = json!({
        "frames_per_second": (1.0 / frame).round(),
        "frame_ms": milliseconds(frame),
        "cpu_ms": processor.map(milliseconds),
        "gpu_ms": graphics.map(milliseconds),
        "techniques": costs.collect::<Vec<_>>(),
        "memory": editor.memory.text(),
        "triangles": editor.triangles,
        "viewport": [size.x.round(), size.y.round()],
        "vsync": editor.vsync,
    });
    if let Some(drawn) = editor.frame_rate.drawn_of_them() {
        answer["drawn_per_second"] = drawn.round().into();
        answer["made_up_frames"] = "Frame Generation shows more frames than are drawn.".into();
    }
    if editor.vsync {
        answer["note"] = "VSync limits the frames per second, so compare cpu_ms and gpu_ms.".into();
    }
    if editor.is_path_tracing() {
        answer["note"] = "Path Traced decides itself how long it works on a frame, so this says \
                          nothing about the speed of the game."
            .into();
    }
    Ok(Outcome::Tell(answer))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckSound {
    /// The name of a sound of the assets.
    sound: String,
    /// How many seconds of a synth are computed, up to 30. 4 if left out.
    seconds: Option<f32>,
    /// Values for the parameters of a synth, by their names: a number, or one of the words that it can be.
    /// What is left out has its usual value.
    #[serde(default)]
    values: serde_json::Map<String, Value>,
}

/// The first seconds of a file, and how long all of it is.
fn samples(path: &std::path::Path, most: f32) -> Result<(Clip, f32), String> {
    let failed = |error| format!("Could not read {}: {error}", path.display());
    let mut file = SoundFile::open(path).map_err(failed)?;
    let rate = file.rate();
    let length = file.length();
    let mut all = Vec::new();
    while let Some(mut frames) = file.next().map_err(failed)? {
        all.append(&mut frames);
        if all.len() as f32 >= most * rate as f32 {
            break;
        }
    }
    let frames = all.into();
    Ok((Clip { frames, rate }, length))
}

fn values_of(cue: &Cue, given: &serde_json::Map<String, Value>) -> Result<Values, String> {
    let parameters = cue.nodes.iter().filter_map(|node| match &node.kind {
        CueKind::Parameter { name, choices, .. } => Some((name, choices)),
        _ => None,
    });
    let parameters: Vec<_> = parameters.collect();
    let values = given.iter().map(|(name, value)| {
        let known = parameters
            .iter()
            .find(|(known, _)| word(known) == word(name));
        let (_, choices) = known.ok_or_else(|| {
            let names: Vec<_> = parameters.iter().map(|(name, _)| name.as_str()).collect();
            format!(
                "It has no parameter {name:?}. It has: {}.",
                names.join(", ")
            )
        })?;
        let value = match (value.as_f64(), value.as_str()) {
            (Some(number), _) => cues::Value::Number(number as f32),
            (_, Some(text)) if choices.iter().any(|known| word(known) == word(text)) => {
                cues::Value::Word(word(text))
            }
            _ => return Err(format!("{name:?} can't be {value}.")),
        };
        Ok((word(name), value))
    });
    values.collect()
}

pub fn check_sound(editor: &mut Editor, given: CheckSound) -> Result<Outcome, String> {
    needs_list(editor)?;
    let document = &editor.document;
    let id = find_sound(document, &given.sound)?;
    let sound = document.sound(id).ok_or("It is gone.")?;
    let seconds = given.seconds.unwrap_or(4.0);
    if !(0.1..=30.0).contains(&seconds) {
        return Err("`seconds` should be from 0.1 to 30.".into());
    }
    let is_synth = sound.cue.as_ref().is_some_and(|cue| cue.is_synth());
    if !is_synth && !(given.values.is_empty() && given.seconds.is_none()) {
        return Err("Only synths have `values` and `seconds`.".into());
    }
    let name_of = |id: u32| document.sound(id).map(|sound| sound.name.clone());
    if sound.music.is_some() {
        return Err(
            "Music goes on until it is told to stop. Check the sounds of its layers instead."
                .into(),
        );
    }
    let (left, right, rate, length) = match &sound.cue {
        Some(cue) if is_synth => {
            let mut clips = Clips::new();
            for used in cue
                .nodes
                .iter()
                .filter_map(|node| node.kind.sound().flatten())
            {
                let file = document.sound(used).filter(|sound| sound.has_file());
                if let Some(file) = file {
                    clips.insert(used, samples(&file.file, HEARD)?.0);
                }
            }
            let values = values_of(cue, &given.values)?;
            let frames = (seconds * SYNTH_RATE) as usize;
            let all = synth_player::render(cue, &values, &clips, SYNTH_RATE, frames);
            let left: Vec<_> = all.iter().map(|frame| frame.left).collect();
            let right: Vec<_> = all.iter().map(|frame| frame.right).collect();
            (left, right, SYNTH_RATE, None)
        }
        Some(cue) => {
            let mut of_file = |id: u32| {
                let known = document.sound(id).filter(|sound| sound.has_file());
                let file = known.and_then(|known| SoundFile::open(&known.file).ok());
                file.map_or(0.0, |file| file.length())
            };
            let length = cue_player::length(document, id, &mut of_file);
            let plays = cue
                .nodes
                .iter()
                .filter_map(|node| node.kind.sound().flatten());
            let mut plays: Vec<_> = plays.filter_map(name_of).collect();
            plays.dedup();
            return Ok(Outcome::Tell(json!({
                "kind": "cue",
                "longest_way": length.map(|length| shown(&length)),
                "ends_by_itself": length.is_some(),
                "plays": plays,
                "note": "Check the sounds that it plays one by one.",
            })));
        }
        None => {
            let (clip, length) = samples(&sound.file, HEARD)?;
            let left: Vec<_> = clip.frames.iter().map(|frame| frame.left).collect();
            let right: Vec<_> = clip.frames.iter().map(|frame| frame.right).collect();
            (left, right, clip.rate as f32, Some(length))
        }
    };
    let mut answer = heard(&left, &right, rate);
    answer["kind"] = if is_synth { "synth" } else { "file" }.into();
    if let Some(length) = length {
        answer["length"] = shown(&length);
    }
    Ok(Outcome::Tell(answer))
}

/// What can be said about a sound without ears.
fn heard(left: &[f32], right: &[f32], rate: f32) -> Value {
    let tenths = |decibels: f32| f64::from((decibels * 10.0).round()) / 10.0;
    let decibels = |level: f32| (level > 1e-5).then(|| tenths(20.0 * level.log10()));
    let both = || left.iter().zip(right);
    let peak = both().fold(0f32, |most, (a, b)| most.max(a.abs()).max(b.abs()));
    let level = |from: usize, to: usize| {
        let part = left[from..to].iter().chain(&right[from..to]);
        (part.map(|sample| sample * sample).sum::<f32>() / (2 * (to - from)).max(1) as f32).sqrt()
    };
    let count = left.len();
    const PARTS: usize = 20;
    let parts = (0..PARTS).map(|part| (count * part / PARTS, count * (part + 1) / PARTS));
    let over_time = parts.map(|(from, to)| decibels(level(from, to)));
    let mut answer = json!({
        "seconds_checked": shown(&(count as f32 / rate)),
        "silent": peak < 1e-4,
        // Louder than a file can hold, it sounds broken.
        "distorts": peak > 1.0,
        "peak_db": decibels(peak),
        "loudness_db": decibels(level(0, count)),
        "loudness_over_time_db": over_time.collect::<Vec<_>>(),
        "stereo": both().any(|(a, b)| (a - b).abs() > 1e-4),
    });
    // The tones of the loudest part.
    let mono: Vec<_> = both().map(|(a, b)| (a + b) / 2.0).collect();
    let loudest = mono.as_chunks::<FRAMES>().0.iter().max_by(|a, b| {
        let sum = |part: &[f32; FRAMES]| part.iter().map(|sample| sample * sample).sum::<f32>();
        sum(a).total_cmp(&sum(b))
    });
    let mut short = mono.clone();
    short.resize(FRAMES, 0.0);
    if peak >= 1e-4 {
        let part = loudest.map_or(&short[..], |part| &part[..]);
        let bars = bars(part, rate);
        let tone =
            |bar: usize| TONES[0] * (TONES[1] / TONES[0]).powf((bar as f32 + 0.5) / BARS as f32);
        let all = tones(part);
        let strongest = (0..all.len()).max_by(|a, b| all[*a].total_cmp(&all[*b]));
        let step = rate / FRAMES as f32;
        let band = |low: f32, high: f32| {
            let inside = (0..BARS).filter(|bar| (low..high).contains(&tone(*bar)));
            let most = inside.map(|bar| bars[bar]).fold(0.0, f32::max);
            // The bars go from -60 dB to the loudest.
            tenths(most * 60.0 - 60.0)
        };
        answer["strongest_hertz"] = strongest.map(|place| (place as f32 * step).round()).into();
        answer["tones_db"] = json!({
            "bass_below_200": band(0.0, 200.0),
            "middle_200_to_2000": band(200.0, 2000.0),
            "bright_above_2000": band(2000.0, f32::INFINITY),
        });
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{
        run,
        tests::{call, editor},
    };

    fn near(value: &Value, wanted: [f32; 3]) -> bool {
        let found: [f32; 3] = serde_json::from_value(value.clone()).unwrap();
        (Vec3::from(found) - Vec3::from(wanted)).length() < 0.02
    }

    #[test]
    fn what_is_at_a_point_is_found() {
        let mut editor = editor();
        let things = json!({ "objects": [
            { "name": "Box", "shape": "cube", "position": [40, 1, 0], "scale": [2, 2, 2] },
            { "name": "Glow", "shape": "sparks", "position": [40, 3, 0] },
        ]});
        call(&mut editor, "add_objects", things).unwrap();
        let given = json!({
            "picture": [[0.5, 0.5], [0.5, 0.01]],
            "position": [40, 1, 10], "target": [40, 1, 0],
            "below": [[40, 9, 0], [500, 9, 500]],
            "lines": [{ "from": [50, 1, 0], "to": [49, 1, 0] }],
        });
        let found = call(&mut editor, "find_surface", given).unwrap();
        let middle = &found["picture"][0];
        assert_eq!(middle["object"], "Box");
        assert!(
            near(&middle["position"], [40.0, 1.0, 1.0]) && near(&middle["facing"], [0.0, 0.0, 1.0])
        );
        assert_eq!(found["picture"][1], Value::Null);
        assert!(
            near(&found["below"][0]["position"], [40.0, 2.0, 0.0]),
            "{found}"
        );
        assert!(near(&found["below"][0]["facing"], [0.0, 1.0, 0.0]));
        assert_eq!(found["below"][1], Value::Null);
        assert_eq!(found["lines"][0]["distance"], 9.0);
        let through = json!({ "below": [[40, 9, 0]], "without": ["Box"] });
        let through = call(&mut editor, "find_surface", through).unwrap();
        assert_ne!(through["below"][0]["object"], "Box");
        for wrong in [
            json!({}),
            json!({ "picture": [[2, 0]] }),
            json!({ "without": ["No"], "below": [[0, 0, 0]] }),
        ] {
            assert!(call(&mut editor, "find_surface", wrong).is_err());
        }
    }

    #[test]
    fn objects_stand_on_what_is_below() {
        let mut editor = editor();
        let things = json!({ "objects": [
            { "name": "Hills", "shape": "terrain", "position": [3000, 0, 0] },
            { "name": "House", "shape": "cube", "position": [3100, 900, 200], "scale": [4, 3, 4] },
            { "name": "Deep", "shape": "sphere", "position": [3050, -500, 100] },
            { "name": "Rock", "shape": "cube", "position": [3120, 900, 230], "rotation": [0, 30, 0] },
            { "name": "Lost", "shape": "cube", "position": [9000, 5, 0] },
        ]});
        call(&mut editor, "add_objects", things).unwrap();
        let given = json!({ "objects": ["House", "Deep", "Lost"], "sink": 0.5 });
        let steps = editor.undo.len();
        let answer = call(&mut editor, "stand_objects", given).unwrap();
        assert_eq!(answer["nothing_below"], json!(["Lost"]));
        assert_eq!(answer["moved"][0]["on"], "Hills");
        assert_eq!(editor.undo.len(), steps + 1);
        let low = |editor: &Editor, name: &str| {
            let object = editor
                .document
                .objects
                .iter()
                .find(|known| known.name == name);
            box_of(editor, object.unwrap())[0].y
        };
        let ground = json!({ "below": [[3100, 9000, 200], [3050, 9000, 100], [3120, 9000, 230]],
            "without": ["House", "Deep", "Rock"] });
        let ground = call(&mut editor, "find_surface", ground).unwrap();
        for (place, name) in ["House", "Deep"].into_iter().enumerate() {
            let height = ground["below"][place]["position"][1].as_f64().unwrap() as f32;
            assert!((low(&editor, name) + 0.5 - height).abs() < 0.02, "{name}");
        }
        // Again on the slope, it stays as it is.
        let given = json!({ "objects": ["Rock"], "follow_slope": true });
        let first = call(&mut editor, "stand_objects", given.clone()).unwrap();
        let rock = editor
            .document
            .objects
            .iter()
            .find(|known| known.name == "Rock");
        let up = rock.unwrap().turn() * Vec3::Y;
        let facing: [f32; 3] =
            serde_json::from_value(ground["below"][2]["facing"].clone()).unwrap();
        assert!(up.dot(Vec3::from(facing)) > 0.999);
        let second = call(&mut editor, "stand_objects", given).unwrap();
        let place = serde_json::from_value(first["moved"][0]["position"].clone()).unwrap();
        assert!(
            near(&second["moved"][0]["position"], place),
            "{first} {second}"
        );
        assert!(
            call(
                &mut editor,
                "stand_objects",
                json!({ "objects": ["Hills"] })
            )
            .is_err()
        );
    }

    #[test]
    fn no_ray_slips_through_the_ground() {
        let mut editor = editor();
        let hills = json!({ "objects": [{ "name": "Hills", "shape": "terrain", "position": [3060, 0, 0] }] });
        call(&mut editor, "add_objects", hills).unwrap();
        // Right at the edges of its triangles and parts.
        let places = (0..400).map(|at| json!([3060 + at % 40 - 20, 900, at / 40 - 5]));
        let given = json!({ "below": places.collect::<Vec<_>>() });
        let found = call(&mut editor, "find_surface", given).unwrap();
        let missed = found["below"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|one| one.is_null());
        assert_eq!(missed.count(), 0);
    }

    #[test]
    fn a_building_stays_whole() {
        let mut editor = editor();
        let things = json!({ "objects": [
            { "name": "Hills", "shape": "terrain", "position": [3000, 0, 0] },
            { "name": "Left", "shape": "cube", "position": [3098, 301.5, 100], "scale": [0.2, 3, 4] },
            { "name": "Right", "shape": "cube", "position": [3102, 301.5, 100], "scale": [0.2, 3, 4] },
            { "name": "Roof", "shape": "cube", "position": [3100, 303.1, 100], "scale": [5, 0.2, 5] },
            { "name": "Smoke", "shape": "smoke", "position": [3100, 302, 100] },
        ]});
        call(&mut editor, "add_objects", things).unwrap();
        let folder = json!({ "list": "objects", "action": "add", "folder": "House",
            "items": ["Left", "Right", "Roof", "Smoke"] });
        call(&mut editor, "change_folders", folder).unwrap();
        let given = json!({ "objects": ["House"], "together": true });
        let answer = call(&mut editor, "stand_objects", given).unwrap();
        let up = answer["moved_up_by"].as_f64().unwrap() as f32;
        let places: Vec<_> = editor.document.objects.iter().rev().take(4).collect();
        for (object, before) in places.iter().zip([302.0, 303.1, 301.5, 301.5]) {
            assert!((object.position.y - before - up).abs() < 1e-3);
        }
        let feet = [3098.0, 3102.0].into_iter().flat_map(|x| {
            let sides = [-0.098, 0.0, 0.098].into_iter();
            sides.flat_map(move |by| [-1.96, 0.0, 1.96].map(|z| json!([x + by, 900, 100.0 + z])))
        });
        let below =
            json!({ "below": feet.collect::<Vec<_>>(), "without": ["Left", "Right", "Roof"] });
        let below = call(&mut editor, "find_surface", below).unwrap();
        let heights = below["below"].as_array().unwrap().iter();
        let heights = heights.map(|one| one["position"][1].as_f64().unwrap() as f32);
        let lowest = heights.fold(f32::INFINITY, f32::min);
        assert!((300.0 + up - lowest).abs() < 0.02, "{answer} {below}");
        // It is a slope, so some of the ground is higher.
        assert!(
            answer["ground_reaches_up_into_it"].as_f64().unwrap() > 0.01,
            "{answer}"
        );
    }

    #[test]
    fn nothing_misleading_is_measured_or_found() {
        let mut editor = editor();
        let mode = json!({ "mode": "static" });
        call(&mut editor, "change_view_settings", mode).unwrap();
        let wrong = call(&mut editor, "measure_speed", json!({})).unwrap_err();
        assert!(wrong.contains("Static"), "{wrong}");
        let mode = json!({ "mode": "realtime" });
        call(&mut editor, "change_view_settings", mode).unwrap();
        editor.play = Play::Playing;
        let below = json!({ "below": [[0, 9, 0]] });
        let wrong = call(&mut editor, "find_surface", below).unwrap_err();
        assert!(wrong.contains("playing"), "{wrong}");
    }

    #[test]
    fn things_are_seen_moving() {
        let mut editor = editor();
        let ball = json!({ "objects": [{ "name": "Ball", "shape": "sphere", "position": [30, 20, 0],
            "body": "moving" }] });
        call(&mut editor, "add_objects", ball).unwrap();
        let given = json!({ "seconds": 1, "objects": ["Ball"], "every": 0.25 });
        let end = call(&mut editor, "try_game", given).unwrap();
        let path = end["path"].as_array().unwrap();
        assert_eq!(path.len(), 5);
        let heights = path
            .iter()
            .map(|moment| moment["objects"][0]["position"][1].as_f64().unwrap());
        let heights: Vec<_> = heights.collect();
        assert!(heights.is_sorted_by(|a, b| a > b), "{end}");
        assert!(end["objects"][0]["velocity"][1].as_f64().unwrap() < -9.0);
        for wrong in [
            json!({ "seconds": 1, "every": 0.0 }),
            json!({ "seconds": 60, "every": 0.02, "objects": ["Ball"] }),
        ] {
            assert!(call(&mut editor, "try_game", wrong).is_err());
        }

        // Several pictures in one call.
        let given = json!({ "times": [0, 0.5, 1] })
            .as_object()
            .cloned()
            .unwrap();
        let mut seen = Vec::new();
        let answer = run(&mut editor, "take_picture", given, |order| {
            let ball = order
                .scene
                .objects
                .iter()
                .rfind(|object| object.motion.is_some());
            seen.push(ball.unwrap().transform_at(order.frame.time).w_axis.y);
            Ok(Vec::new())
        });
        let answer = answer.unwrap();
        assert_eq!((answer.pictures.len(), answer.text.lines().count()), (3, 3));
        assert!(seen.is_sorted_by(|a, b| a > b), "{seen:?}");

        assert!(call(&mut editor, "get_game", json!({})).is_err());
        call(&mut editor, "play", json!({ "action": "play" })).unwrap();
        let now = call(&mut editor, "get_game", json!({ "objects": ["Ball"] })).unwrap();
        assert!(
            near(&now["objects"][0]["position"], [30.0, 20.0, 0.0]),
            "{now}"
        );
        assert!(call(&mut editor, "get_game", json!({ "objects": ["Nobody"] })).is_err());
    }

    #[test]
    fn an_asset_is_seen_on_its_own() {
        let mut editor = editor();
        call(&mut editor, "add_material", json!({ "name": "Brick" })).unwrap();
        let before = editor.document.clone();
        let given = json!({ "asset": "Brick", "width": 200 })
            .as_object()
            .cloned()
            .unwrap();
        run(&mut editor, "take_picture", given, |order| {
            assert_eq!(order.scene.objects.len(), 1);
            Ok(Vec::new())
        })
        .unwrap();
        assert!(before == editor.document);
        assert!(call(&mut editor, "take_picture", json!({ "asset": "Nothing" })).is_err());
        let both = json!({ "asset": "Brick", "time": 2 });
        assert!(call(&mut editor, "take_picture", both).is_err());
    }

    #[test]
    fn techniques_are_explained() {
        let mut editor = editor();
        let all = call(&mut editor, "list_techniques", json!({})).unwrap();
        let groups = all["techniques"].as_object().unwrap().values();
        let count: usize = groups.map(|group| group.as_array().unwrap().len()).sum();
        assert_eq!(count, crate::settings::TECHNIQUES.len());
    }

    #[test]
    fn the_speed_takes_a_moment() {
        let mut editor = editor();
        editor.show_start = false;
        let ask = |editor: &mut Editor| {
            run(editor, "measure_speed", Default::default(), |_| {
                Ok(Vec::new())
            })
        };
        assert!(ask(&mut editor).unwrap().again.is_some());
        let long_ago = Instant::now().checked_sub(MEASURED).unwrap();
        editor.measured_since = Some(long_ago);
        // Nothing was drawn yet.
        assert!(ask(&mut editor).unwrap().again.is_some());
        for _ in 0..30 {
            editor.frame_rate.count(1.0 / 50.0, Some(0.003), 1);
        }
        let answer = ask(&mut editor).unwrap();
        let answer: Value = serde_json::from_str(&answer.text).unwrap();
        assert_eq!(
            (&answer["frames_per_second"], &answer["cpu_ms"]),
            (&json!(50.0), &json!(3.0))
        );
        assert!(editor.measured_since.is_none());
    }

    #[test]
    fn a_tone_is_measured() {
        let wave = |loud: f32, hertz: f32| -> Vec<f32> {
            let at = |frame: u32| frame as f32 / 48_000.0 * hertz * std::f32::consts::TAU;
            (0..48_000).map(|frame| at(frame).sin() * loud).collect()
        };
        let tone = wave(0.5, 440.0);
        let found = heard(&tone, &tone, 48_000.0);
        assert!((found["peak_db"].as_f64().unwrap() + 6.0).abs() < 0.1);
        assert!(
            (found["strongest_hertz"].as_f64().unwrap() - 440.0).abs() < 40.0,
            "{found}"
        );
        assert_eq!(
            (&found["silent"], &found["distorts"]),
            (&json!(false), &json!(false))
        );
        assert!(found["tones_db"]["bright_above_2000"].as_f64().unwrap() < -40.0);
        let nothing = heard(&[0.0; 100], &[0.0; 100], 48_000.0);
        assert_eq!(nothing["silent"], true);
        assert_eq!(heard(&[], &[], 48_000.0)["silent"], true);
        let loud = wave(2.0, 60.0);
        assert_eq!(heard(&loud, &loud, 48_000.0)["distorts"], true);
    }

    #[test]
    fn a_large_scene_can_be_asked_for_parts() {
        let mut editor = editor();
        let lamp =
            json!({ "objects": [{ "name": "Far", "shape": "lamp", "position": [70, 2, 0] }] });
        call(&mut editor, "add_objects", lamp).unwrap();
        let given =
            json!({ "near": [71, 2, 0], "within": 3, "shape": "lamp", "parts": ["objects"] });
        let found = call(&mut editor, "get_scene", given).unwrap();
        assert_eq!(found.as_object().unwrap().len(), 1);
        assert_eq!(found["objects"].as_array().unwrap().len(), 1);
        assert!(call(&mut editor, "get_scene", json!({ "parts": ["nonsense"] })).is_err());
    }
}
