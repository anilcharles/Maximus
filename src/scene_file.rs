//! Opening scenes without the editor, and checking scene files.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use glam::Vec3;
use serde_json::Value;

use crate::{
    animation::{Clip, Key, Moves, Track},
    camera::Camera,
    document::{Document, Library, Object, Shape, View},
    gpu::Gpu,
    scene::Scene,
    scenes,
    sound::{self, Sound},
};

/// The room that lighting is judged in, for when its file isn't there.
const ROOM: &str = include_str!("../scenes/room.json");
pub const ROOM_FILE: &str = "scenes/room.json";

/// True for the name of an example, for `room`, and for a scene file that exists.
pub fn exists(name: &str) -> bool {
    name == "room" || scenes::exists(name) || is_file(name) && Path::new(name).exists()
}

fn is_file(name: &str) -> bool {
    name.ends_with(".json")
}

/// Where the demo room is, for the editor. The installed app has no such file, so it gets one to
/// open. If it was changed and saved there, it stays that way.
pub fn room_file() -> Result<PathBuf, String> {
    let file = PathBuf::from(ROOM_FILE);
    if file.exists() {
        return Ok(file);
    }
    let file =
        std::env::temp_dir().join(concat!("maximus-room-", env!("CARGO_PKG_VERSION"), ".json"));
    if !file.exists() {
        std::fs::write(&file, ROOM)
            .map_err(|error| format!("Could not write {}: {error}", file.display()))?;
    }
    Ok(file)
}

/// An example, `room` or a scene file, as it moves in a game.
pub fn load(gpu: &Gpu, name: &str) -> Result<Scene, String> {
    if let Some(scene) = scenes::by_name(name) {
        return Ok(scene);
    }
    let document = match name {
        "room" if !Path::new(ROOM_FILE).exists() => Document::parse(ROOM)?,
        "room" => Document::open(Path::new(ROOM_FILE))?,
        _ if is_file(name) => Document::open(Path::new(name))?,
        _ => return Err(format!("unknown scene: {name:?}")),
    };
    let mut library = Library::new();
    library.largest_buffer = gpu.largest_buffer();
    if let Some(error) = library.load_all(&document).into_iter().next() {
        return Err(error);
    }
    let mut scene = library.scene(&document, Moves::Game);
    let stem = Path::new(name).file_stem().unwrap_or_default();
    scene.name = stem.to_string_lossy().into_owned();
    if let Some(view) = document.view {
        scene.path = Arc::new(move |time| around(view, time));
    }
    Ok(scene)
}

/// Swings slowly from side to side around the view that was saved, to see how lighting copes
/// with a camera that moves. It starts at that view.
fn around(View { from, to }: View, time: f32) -> Camera {
    let angle = (time * std::f32::consts::TAU / 12.0).sin() * 0.12;
    let from = to + glam::Quat::from_rotation_y(angle) * (from - to);
    Camera::new(from, to)
}

/// What is wrong with a scene file, and what is in it.
pub struct Report {
    pub problems: Vec<String>,
    pub summary: String,
}

/// Checks a scene file more strictly than opening it does: a misspelled name, which would be
/// ignored, is a problem here.
pub fn check(path: &Path) -> Result<Report, String> {
    let name = path.display();
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("Could not open {name}: {error}"))?;
    let value: Value =
        serde_json::from_str(&text).map_err(|error| format!("This is not JSON: {error}"))?;
    let mut problems = Vec::new();
    unknown_names(&value, &example(), "", &mut problems);
    // Without this, the editor would silently use its own.
    let document = Document::open(path);
    let mut summary = String::new();
    match document {
        Err(error) => problems.push(error),
        Ok(document) => {
            check_values(&document, &mut problems);
            problems.extend(Library::new().load_all(&document));
            let sounds = document.objects.iter().filter_map(|o| o.sound.as_ref());
            let files: BTreeSet<_> = sounds.map(|sound| &sound.file).collect();
            problems.extend(files.into_iter().filter_map(|file| sound::read(file).err()));
            let lamps = |object: &&Object| object.shape == Shape::Lamp;
            let count = document.objects.iter().filter(lamps).count();
            summary = format!(
                "{} objects, {count} of them lamps, and {} clips",
                document.objects.len(),
                document.clips.len()
            );
        }
    }
    Ok(Report { problems, summary })
}

/// A scene in which every name that can be in a file is there.
fn example() -> Value {
    let track = Track {
        clip: 0,
        property: crate::animation::Property::Scale,
        keys: vec![Key {
            time: 0.0,
            value: Vec3::ONE,
            easing: crate::animation::Easing::Linear,
        }],
    };
    let mut document = Document::default();
    document.view = Some(View {
        from: Vec3::ONE,
        to: Vec3::ZERO,
    });
    document.objects = vec![Object {
        model: Some("model.glb".into()),
        piece: 1,
        sound: Some(Sound::default()),
        tracks: vec![track],
        ..Object::default()
    }];
    document.clips = vec![Clip::default()];
    serde_json::to_value(document).expect("a scene can be written")
}

/// Finds names that mean nothing, and suggests the closest one that does.
fn unknown_names(value: &Value, known: &Value, at: &str, problems: &mut Vec<String>) {
    match (value, known) {
        (Value::Object(value), Value::Object(known)) => {
            for (name, inside) in value {
                let at = if at.is_empty() {
                    name.clone()
                } else {
                    format!("{at}.{name}")
                };
                match known.get(name) {
                    Some(known) => unknown_names(inside, known, &at, problems),
                    None => {
                        let closest = known.keys().min_by_key(|known| distance(known, name));
                        let help = match closest {
                            Some(closest) if distance(closest, name) <= 2 => {
                                format!("did you mean {closest:?}?")
                            }
                            _ => {
                                let names: Vec<_> = known.keys().map(String::as_str).collect();
                                format!("known names: {}", names.join(", "))
                            }
                        };
                        problems.push(format!("{at}: this name is unknown; {help}"));
                    }
                }
            }
        }
        (Value::Array(value), Value::Array(known)) => {
            // Lists of numbers have nothing with a name in them.
            if let Some(known) = known.first().filter(|known| known.is_object()) {
                for (index, inside) in value.iter().enumerate() {
                    unknown_names(inside, known, &format!("{at}[{index}]"), problems);
                }
            }
        }
        _ => {}
    }
}

/// How many letters have to be added, removed or replaced to turn one word into another (the
/// Levenshtein distance).
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, letter) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, other) in b.iter().enumerate() {
            let replaced = diagonal + usize::from(letter != *other);
            diagonal = row[j + 1];
            row[j + 1] = replaced.min(diagonal + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

/// Values that can be read but make no sense.
fn check_values(document: &Document, problems: &mut Vec<String>) {
    let within = |value: f32| (0.0..=1.0).contains(&value);
    for (index, object) in document.objects.iter().enumerate() {
        let at = format!("objects[{index}] ({:?})", object.name);
        if !object.color.iter().copied().all(within) {
            problems.push(format!("{at}: each part of color must be from 0 to 1"));
        }
        if !within(object.roughness) {
            problems.push(format!("{at}: roughness must be from 0 to 1"));
        }
        if let Some(sound) = &object.sound
            && !(within(sound.volume) && sound.reach > 0.0)
        {
            problems.push(format!(
                "{at}: a sound needs a volume from 0 to 1 and a reach above 0"
            ));
        }
        if object.shape == Shape::Model && object.model.is_none() {
            problems.push(format!("{at}: a model needs the name of its file in model"));
        }
        if object.shape == Shape::Lamp && !(object.power >= 0.0 && object.reach > 0.0) {
            problems.push(format!(
                "{at}: a lamp needs a power of 0 or more and a reach above 0"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_text(text: &str) -> Report {
        let name = format!("maximus-check-{:?}.json", std::thread::current().id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, text).unwrap();
        let report = check(&path);
        std::fs::remove_file(path).unwrap();
        report.unwrap()
    }

    #[test]
    fn the_room_is_right_and_its_lamp_moves() {
        let report = check(Path::new(ROOM_FILE)).unwrap();
        assert_eq!(report.problems, [""; 0]);
        let document = Document::parse(ROOM).unwrap();
        let scene = Library::new().scene(&document, Moves::Game);
        assert_eq!(scene.lights.len(), 1);
        assert_ne!(
            scene.lights[0].at(0.0).position,
            scene.lights[0].at(1.0).position
        );
    }

    #[test]
    fn a_misspelled_name_is_found() {
        let report =
            check_text(r#"{"version": 1, "objects": [{"shape": "cube", "colour": [1, 1, 1]}]}"#);
        let expected = "objects[0].colour: this name is unknown; did you mean \"color\"?";
        assert_eq!(report.problems, [expected]);
    }

    #[test]
    fn values_that_make_no_sense_are_found() {
        let text = r#"{"version": 1, "objects": [{"shape": "lamp", "reach": 0, "color": [2, 1, 1]}, {"shape": "model"}]}"#;
        assert_eq!(check_text(text).problems.len(), 3);
        // The file isn't there either.
        let text = r#"{"version": 1, "objects": [{"sound": {"file": "a.ogg", "reach": 0}}]}"#;
        assert_eq!(check_text(text).problems.len(), 2);
        assert_eq!(
            check_text(r#"{"version": 1, "objects": [{"shape": "pyramid"}]}"#)
                .problems
                .len(),
            1
        );
    }

    #[test]
    fn distances_count_letters() {
        assert_eq!(distance("color", "colour"), 1);
        assert_eq!(distance("roughness", "rough"), 4);
        assert_eq!(distance("", "abc"), 3);
    }
}
