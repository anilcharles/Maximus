//! Text files that a game reads again whenever they change: tuning values and scenes.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use bevy_ecs::prelude::*;
use serde::de::DeserializeOwned;

use super::prefabs::{Look, Material, Model, PointLight, Sound, Transform};
use crate::document::{Document, Object, Shape};

/// How often files are looked at.
const INTERVAL: Duration = Duration::from_millis(250);

/// Values from a text file, for `Game::tuning`. Write `#[tuning]` above a struct.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be read from a text file",
    label = "not a tuning struct",
    note = "write `#[tuning]` above `struct {Self}`"
)]
pub trait Tuning: Resource + DeserializeOwned {}

/// Reads a file into the game. It is called again whenever the file changes.
pub type Read = Box<dyn FnMut(&mut World, &Path) -> Result<(), String> + Send + Sync>;

struct Watched {
    path: PathBuf,
    changed: Option<(SystemTime, u64)>,
    read: Read,
    problem: Option<String>,
}

#[derive(Resource)]
pub struct Files {
    watched: Vec<Watched>,
    looked: Instant,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            watched: Vec::new(),
            looked: Instant::now(),
        }
    }
}

impl Files {
    /// Reads a file now, and again whenever it changes.
    pub fn watch(world: &mut World, path: &Path, read: Read) -> Result<(), String> {
        let path = find(path);
        let mut watched = Watched {
            changed: version(&path),
            path,
            read,
            problem: None,
        };
        (watched.read)(world, &watched.path)?;
        world.get_resource_or_init::<Self>().watched.push(watched);
        Ok(())
    }

    /// Reads what has changed. With `now`, it doesn't wait for the next time to look.
    pub fn update(world: &mut World, now: bool) {
        let mut files = world.get_resource_or_init::<Self>();
        if !now && files.looked.elapsed() < INTERVAL {
            return;
        }
        files.looked = Instant::now();
        let mut watched = std::mem::take(&mut files.watched);
        for file in &mut watched {
            let changed = version(&file.path);
            // Some programs remove a file for a moment while they save it.
            if changed.is_none() || changed == file.changed {
                continue;
            }
            file.changed = changed;
            file.problem = (file.read)(world, &file.path).err();
            match &file.problem {
                Some(problem) => {
                    eprintln!("error: {problem}\nThe game keeps the values from before.")
                }
                None => println!("Read {} again", file.path.display()),
            }
        }
        world.resource_mut::<Self>().watched = watched;
    }

    /// What is wrong with files right now, for the screen.
    pub fn problems(&self) -> impl Iterator<Item = &str> {
        self.watched
            .iter()
            .filter_map(|file| file.problem.as_deref())
    }
}

fn version(path: &Path) -> Option<(SystemTime, u64)> {
    let data = path.metadata().ok()?;
    Some((data.modified().ok()?, data.len()))
}

/// A path is relative to the folder of the game's `Cargo.toml` while developing, and otherwise to that
/// of the program.
pub fn find(path: &Path) -> PathBuf {
    let project = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
    let program = std::env::current_exe().ok();
    let program = program.and_then(|path| Some(path.parent()?.to_path_buf()));
    let places = [project, program];
    let mut candidates = places.into_iter().flatten().map(|folder| folder.join(path));
    candidates
        .find(|path| path.exists())
        .unwrap_or_else(|| path.into())
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| {
        let folder = std::env::current_dir().unwrap_or_default();
        format!(
            "could not read {}: {error}\nhelp: paths start at the folder with Cargo.toml. This was run \
             in {}",
            path.display(),
            folder.display()
        )
    })
}

pub fn read_tuning<T: Tuning>(world: &mut World, path: &Path) -> Result<(), String> {
    let values: T = toml::from_str(&read(path)?)
        .map_err(|error| format!("{} is wrong: {error}", path.display()))?;
    world.insert_resource(values);
    Ok(())
}

/// Shows a scene that was saved by the editor. When its file changes, only what changed in it is
/// changed in the game.
#[derive(Default)]
pub struct SceneFile {
    known: Vec<(Object, Entity)>,
}

impl SceneFile {
    pub fn read(&mut self, world: &mut World, path: &Path) -> Result<(), String> {
        let document = Document::open(path)?;
        world.insert_resource(document.world.clone());
        let mut old = std::mem::take(&mut self.known);
        for object in document.objects {
            // Names can be there twice, so each one is only used once.
            let same = old.iter().position(|(known, _)| known.name == object.name);
            let entity = match same.map(|index| old.remove(index)) {
                Some((known, entity)) if known == object => entity,
                // It is gone if the game removed it, and then it stays gone.
                Some((_, entity)) if world.get_entity(entity).is_err() => entity,
                Some((known, entity)) => {
                    (world.entity_mut(entity)).remove::<(Model, PointLight, Material)>();
                    place(world, entity, &object);
                    // It goes on playing if something else was changed.
                    if (&known.sound, known.hidden) != (&object.sound, object.hidden) {
                        world.entity_mut(entity).remove::<Sound>();
                        give_sound(world, entity, &object);
                    }
                    entity
                }
                None => {
                    let entity = world.spawn(Name::new(object.name.clone())).id();
                    place(world, entity, &object);
                    give_sound(world, entity, &object);
                    entity
                }
            };
            self.known.push((object, entity));
        }
        for (_, entity) in old {
            if let Ok(entity) = world.get_entity_mut(entity) {
                entity.despawn();
            }
        }
        Ok(())
    }
}

fn place(world: &mut World, entity: Entity, object: &Object) {
    if !object.tracks.is_empty() || object.transform_at(1.0) != object.transform() {
        log::warn!(
            "{} is animated in the editor, which games don't play yet",
            object.name
        );
    }
    let mut entity = world.entity_mut(entity);
    entity.insert(Transform {
        position: object.position,
        rotation: object.turn(),
        scale: object.scale,
    });
    if !object.hidden {
        let look = match (&object.model, object.shape) {
            (Some(file), Shape::Model) => Look::File(file.clone(), Some(object.piece)),
            (_, shape) => Look::EditorShape(shape),
        };
        let glow = if object.shape == Shape::Lamp {
            9.0
        } else {
            object.glow
        };
        entity.insert((
            Model(look),
            Material {
                color: object.color,
                roughness: object.roughness,
                metallic: object.metallic,
                glow,
            },
        ));
    }
    if object.shape == Shape::Lamp && !object.hidden {
        entity.insert(PointLight {
            brightness: object.power * 100.0,
            color: object.color,
            reach: object.reach,
        });
    }
}

fn give_sound(world: &mut World, entity: Entity, object: &Object) {
    if let Some(sound) = object.sound.as_ref().filter(|_| !object.hidden) {
        world.entity_mut(entity).insert(Sound {
            repeats: sound.repeats,
            ..Sound::load(&sound.file)
                .volume(sound.volume)
                .reach(sound.reach)
        });
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use crate::{document::Document, prelude::*};

    /// A file that is removed at the end of the test.
    struct Temporary(PathBuf);

    impl Temporary {
        fn new(name: &str, text: &str) -> Self {
            let name = format!("maximus-{}-{name}", std::process::id());
            let file = Self(std::env::temp_dir().join(name));
            file.write(text);
            file
        }

        fn write(&self, text: &str) {
            fs::write(&self.0, text).unwrap();
        }
    }

    impl Drop for Temporary {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    #[tuning]
    struct Balance {
        speed: f32,
    }

    #[test]
    fn values_change_with_their_file_but_not_to_nonsense() {
        let file = Temporary::new("balance.toml", "speed = 5.0");
        let mut game = Game::new("test").tuning::<Balance>(&file.0);
        let speed = |game: &mut Game| game.world().resource::<Balance>().speed;
        assert_eq!(speed(&mut game), 5.0);
        file.write("speed = 12.5");
        game.reload_files();
        assert_eq!(speed(&mut game), 12.5);
        file.write("speeed = 7.0");
        game.reload_files();
        assert_eq!(speed(&mut game), 12.5);
        let files = game.world().resource::<super::Files>();
        let problem = files.problems().next().unwrap().to_string();
        assert!(
            problem.contains("line 1") && problem.contains("speeed"),
            "{problem}"
        );
        file.write("speed = 7.0");
        game.reload_files();
        assert_eq!(speed(&mut game), 7.0);
        let files = game.world().resource::<super::Files>();
        assert_eq!(files.problems().count(), 0);
    }

    #[test]
    #[should_panic = "could not read nowhere.toml"]
    fn a_missing_file_stops_the_start() {
        let _ = Game::new("test").tuning::<Balance>("nowhere.toml");
    }

    #[test]
    fn a_scene_changes_only_where_its_file_does() {
        let text = |document: &Document| serde_json::to_string(document).unwrap();
        let mut document = Document::default();
        let file = Temporary::new("level.json", &text(&document));
        let mut game = Game::new("test").scene(&file.0);
        let place = |game: &mut Game, name: &str| {
            let world = game.world();
            let mut all = world.query::<(&Name, &Transform)>();
            let mut known = all.iter(world).filter(|(known, _)| known.as_str() == name);
            known.next().map(|(_, transform)| transform.position)
        };
        assert!(place(&mut game, "Ground").is_some());

        // The game moves everything, and then one object is moved in the editor.
        let world = game.world();
        for mut transform in world.query::<&mut Transform>().iter_mut(world) {
            transform.position = Vec3::ONE;
        }
        let sound = |game: &mut Game| game.all::<Sound>().first().map(|sound| sound.number);
        document.objects[1].sound = Some(crate::sound::Sound::default());
        file.write(&text(&document));
        game.reload_files();
        let playing = sound(&mut game);
        assert!(playing.is_some());
        document.objects[1].position = vec3(7.0, 8.0, 9.0);
        document.objects[2].name = "Moon".into();
        file.write(&text(&document));
        game.reload_files();
        let moved = document.objects[1].name.clone();
        assert_eq!(place(&mut game, &moved), Some(vec3(7.0, 8.0, 9.0)));
        assert_eq!(place(&mut game, "Ground"), Some(Vec3::ONE));
        assert!(place(&mut game, "Moon").is_some());
        assert_eq!(place(&mut game, "Lamp"), None);
        // Moving an object doesn't start its sound again.
        assert_eq!(sound(&mut game), playing);
        document.objects[1].hidden = true;
        file.write(&text(&document));
        game.reload_files();
        assert_eq!(sound(&mut game), None);
    }
}
