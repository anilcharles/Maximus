//! Objects with a skeleton: which animations they have, what an object plays, and what scripts change
//! about that while the scene plays.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, PoisonError, RwLock},
};

use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

use crate::{
    document::{Document, Library},
    mesh::Mesh,
    skeleton::{self, Animation, Clip, Manner, Playing, Rig, SharedPlaying},
};

/// How fast an animation can play, against how it was made. Less than 0 is backwards.
pub const SPEEDS: std::ops::RangeInclusive<f32> = -4.0..=4.0;
/// Where in an animation it can start, in seconds.
pub const STARTS: std::ops::RangeInclusive<f32> = 0.0..=600.0;

/// What a model with a skeleton plays, as the scene file has it.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Animator {
    /// The name of an animation. Empty is none: it stands as it was modelled.
    pub clip: String,
    pub speed: f32,
    pub repeats: bool,
    /// Where in the animation it starts, in seconds, so that a crowd doesn't move as one.
    pub start: f32,
    /// What its animations say about the way over the ground doesn't count, because something else
    /// moves the object.
    pub in_place: bool,
    /// Other files with animations for it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PathBuf>,
}

impl Default for Animator {
    fn default() -> Self {
        Self {
            clip: String::new(),
            speed: 1.0,
            repeats: true,
            start: 0.0,
            in_place: true,
            files: Vec::new(),
        }
    }
}

impl Animator {
    pub fn check(&self) -> Result<(), String> {
        if SPEEDS.contains(&self.speed) && STARTS.contains(&self.start) {
            Ok(())
        } else {
            Err("has an impossible animation speed or start".into())
        }
    }

    /// Changes the same things that are different between two versions of another one.
    pub fn take_changes(&mut self, before: &Self, after: &Self) {
        macro_rules! take {
            ($($field:ident),*) => {$(
                if before.$field != after.$field {
                    self.$field.clone_from(&after.$field);
                }
            )*};
        }
        take!(clip, speed, repeats, start, in_place, files);
    }
}

/// What all objects of the same model and the same files with animations share.
#[derive(Debug)]
pub struct Cast {
    pub rig: Arc<Rig>,
    /// In the order of the files. Every name is there once.
    pub clips: Vec<Arc<Clip>>,
    /// A ball around it, wherever its animations move it.
    pub reach: (Vec3, f32),
}

impl Cast {
    pub fn new(
        rig: &Arc<Rig>,
        animations: &[Arc<Animation>],
        meshes: &[&Arc<Mesh>],
        in_place: bool,
    ) -> Self {
        let clips = animations.iter();
        let mut clips: Vec<_> = clips
            .filter_map(|animation| Clip::new(animation, rig, in_place))
            .collect();
        let names = clips.iter().map(|clip| clip.name.clone());
        let names = skeleton::unlike(names, "Animation");
        for (clip, name) in clips.iter_mut().zip(names) {
            clip.name = name;
        }
        let clips: Vec<_> = clips.into_iter().map(Arc::new).collect();
        let vertices = meshes.iter().flat_map(|mesh| &mesh.skin);
        let reach = skeleton::reach(vertices, rig.joints.len());
        Self {
            reach: skeleton::bounds(rig, &clips, &reach),
            rig: rig.clone(),
            clips,
        }
    }

    pub fn find(&self, name: &str) -> Option<&Arc<Clip>> {
        let exact = self.clips.iter().find(|clip| clip.name == name);
        exact.or_else(|| {
            let mut clips = self.clips.iter();
            clips.find(|clip| clip.name.eq_ignore_ascii_case(name.trim()))
        })
    }

    pub fn names(&self) -> Vec<&str> {
        self.clips.iter().map(|clip| &*clip.name).collect()
    }

    /// What it plays when nobody chose anything yet: how it stands around, or the first.
    pub fn usual(&self) -> String {
        let idle = |clip: &&Arc<Clip>| clip.name.to_lowercase().contains("idle");
        let clip = self.clips.iter().find(idle).or(self.clips.first());
        clip.map_or(String::new(), |clip| clip.name.clone())
    }

    /// What plays from a moment on if no script says something else.
    pub fn playing(&self, animator: &Animator, time: f32) -> Playing {
        let mut playing = Playing::default();
        if let Some(clip) = self.find(&animator.clip) {
            let manner = Manner {
                speed: animator.speed,
                repeats: animator.repeats,
                fade: 0.0,
            };
            playing.play(time, clip, manner);
            playing.skip(animator.start);
        }
        playing.set_speed(time, animator.speed);
        playing
    }
}

/// One of the objects that play animations.
#[derive(Clone)]
pub struct Actor {
    pub cast: Arc<Cast>,
    pub playing: SharedPlaying,
}

impl Actor {
    pub fn new(cast: Arc<Cast>, animator: &Animator, time: f32) -> Self {
        let playing = cast.playing(animator, time);
        Self {
            cast,
            playing: Arc::new(RwLock::new(playing)),
        }
    }

    fn change(&self, change: impl FnOnce(&mut Playing)) {
        change(&mut self.playing.write().unwrap_or_else(PoisonError::into_inner));
    }

    fn read<T>(&self, read: impl FnOnce(&Playing) -> T) -> T {
        read(&self.playing.read().unwrap_or_else(PoisonError::into_inner))
    }
}

/// All objects that play animations in a game, by their places in the document.
#[derive(Default)]
pub struct Characters {
    actors: HashMap<usize, Actor>,
}

/// What a script wants to see.
#[derive(Clone, PartialEq, Debug)]
pub enum Order {
    /// Over and over, or once and then it stays as it is at the end.
    Play {
        clip: String,
        repeats: bool,
    },
    /// Once, and then what was there before. With a bone, only that one and those that hang on it move.
    Once {
        clip: String,
        from: Option<String>,
    },
    /// Animations that each belong to a number, such as a speed, and the number that counts now.
    Mix {
        clips: Vec<(String, f32)>,
        value: f32,
    },
    Speed(f32),
}

impl Characters {
    pub fn new(document: &Document, library: &Library) -> Self {
        let objects = document.objects.iter().enumerate();
        let actors = objects.filter_map(|(index, object)| {
            let usual = Animator::default();
            // Without one, only a script can let it play something.
            let animator = match &object.animator {
                Some(animator) => animator,
                None if object.scripts.is_empty() => return None,
                None => &usual,
            };
            Some((index, Actor::new(library.cast(object)?, animator, 0.0)))
        });
        Self {
            actors: actors.collect(),
        }
    }

    pub fn get(&self, object: usize) -> Option<&Actor> {
        self.actors.get(&object)
    }

    /// An object has a copy now, which starts from the beginning.
    pub fn copy(&mut self, from: usize, to: usize, animator: &Animator, time: f32) {
        if let Some(cast) = self.actors.get(&from).map(|actor| actor.cast.clone()) {
            self.actors.insert(to, Actor::new(cast, animator, time));
        }
    }

    /// Says what is wrong if it can't be done.
    pub fn order(&self, object: usize, time: f32, fade: f32, order: &Order) -> Result<(), String> {
        let actor = self.actors.get(&object).ok_or("it has no animations")?;
        let cast = &actor.cast;
        let find = |name: &str| {
            cast.find(name).ok_or_else(|| {
                let names = cast.names().join(", ");
                format!("it has no animation {name:?}, only: {names}")
            })
        };
        let manner = Manner {
            speed: actor.read(Playing::speed),
            repeats: true,
            fade: if fade.is_finite() { fade.max(0.0) } else { 0.0 },
        };
        match order {
            Order::Play { clip, repeats } => {
                let clip = find(clip)?;
                let repeats = *repeats;
                actor.change(|playing| playing.play(time, clip, Manner { repeats, ..manner }));
            }
            Order::Once { clip, from } => {
                let clip = find(clip)?;
                let from = match from {
                    Some(name) => {
                        let bone = cast.rig.find(name);
                        Some(bone.ok_or_else(|| format!("it has no bone {name:?}"))?)
                    }
                    None => None,
                };
                let manner = Manner {
                    speed: 1.0,
                    ..manner
                };
                actor.change(|playing| playing.once(time, clip, &cast.rig, from, manner));
            }
            Order::Mix { clips, value } => {
                let clips = clips
                    .iter()
                    .map(|(name, at)| Ok((find(name)?.clone(), *at)));
                let clips = clips.collect::<Result<_, String>>()?;
                actor.change(|playing| playing.mix(time, clips, *value, manner));
            }
            Order::Speed(speed) if speed.is_finite() => {
                actor.change(|playing| playing.set_speed(time, *speed));
            }
            Order::Speed(_) => return Err("its speed is no number".into()),
        }
        Ok(())
    }

    /// The name of what it plays.
    pub fn current(&self, object: usize, time: f32) -> Option<String> {
        let actor = self.actors.get(&object)?;
        actor.read(|playing| playing.current(time).map(str::to_owned))
    }

    pub fn has_ended(&self, object: usize, time: f32) -> bool {
        let actor = self.actors.get(&object);
        actor.is_none_or(|actor| actor.read(|playing| playing.has_ended(time)))
    }

    /// Where a bone is, before the object's own transform.
    pub fn bone(&self, object: usize, name: &str, time: f32) -> Option<Mat4> {
        let actor = self.actors.get(&object)?;
        let rig = &actor.cast.rig;
        let bone = rig.find(name)?;
        let pose = actor.read(|playing| playing.pose(time, rig));
        Some(rig.places(&pose)[bone])
    }
}

/// Animations by the files that they are from and the piece of the model that they are for.
pub type CastKey = (PathBuf, usize, bool, Vec<PathBuf>);

/// Why a file without a mesh can't be an object of its own.
pub fn only_animations(path: &Path) -> String {
    format!(
        "{} only has animations. Select a character, and add the file under Animation in the \
         Inspector.",
        path.display()
    )
}
