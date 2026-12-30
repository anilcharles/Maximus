//! Text files that a game reads again whenever they change: tuning values and scenes.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use bevy_ecs::prelude::*;
use serde::de::DeserializeOwned;

use super::prefabs::{Look, Material, Model, PointLight, Transform};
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
                Some((_, entity)) => {
                    (world.entity_mut(entity)).remove::<(Model, PointLight, Material)>();
                    place(world, entity, &object);
                    entity
                }
                None => {
                    let entity = world.spawn(Name::new(object.name.clone())).id();
                    place(world, entity, &object);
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
            (_, shape) => Look::Shape(shape),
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
