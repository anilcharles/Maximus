//! Objects with a skeleton: which animations they have, what an object plays, and what scripts change
//! about that while the scene plays.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, PoisonError, RwLock},
};

use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

use crate::{
    attached::{Hold, Place},
    cloth::{Kind, Loose},
    document::{Document, Library},
    faces::{self, Said as SaidAloud, SharedVoice},
    limbs::{Legs, Limbs},
    mesh::Mesh,
    particle_settings::{Said, SharedSaid},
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
    /// Where its animations go, the object goes too, and stops at walls. Needs a script in the scene.
    pub carries: bool,
    /// Its feet stand on slopes and steps instead of in them.
    pub stands: bool,
    /// Its body falls when it dies or a script says so. Otherwise it never does.
    pub collapses: bool,
    /// Other files with animations for it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PathBuf>,
    /// The sound that plays when one of its feet lands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    /// Its eyes blink by themselves, if its face has a shape for that.
    pub blinks: bool,
    /// How strong shapes of its face are, by their names, in addition to what its animations do.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub face: BTreeMap<String, f32>,
    /// Its parts that swing, such as a cloak and hair. Each part is there once.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub loose: Vec<Loose>,
}

impl Default for Animator {
    fn default() -> Self {
        Self {
            clip: String::new(),
            speed: 1.0,
            repeats: true,
            start: 0.0,
            in_place: true,
            carries: false,
            stands: true,
            collapses: true,
            files: Vec::new(),
            steps: None,
            blinks: true,
            face: BTreeMap::new(),
            loose: Vec::new(),
        }
    }
}

impl Animator {
    /// If its animations leave out the way over the ground, because something else moves the object.
    pub fn leaves_out_way(&self) -> bool {
        self.in_place || self.carries
    }

    pub fn check(&self) -> Result<(), String> {
        if !SPEEDS.contains(&self.speed) || !STARTS.contains(&self.start) {
            return Err("has an impossible animation speed or start".into());
        }
        if !self
            .face
            .values()
            .all(|strength| faces::STRENGTHS.contains(strength))
        {
            return Err("has an impossible strength in its face".into());
        }
        self.loose.iter().try_for_each(Loose::check)
    }

    /// As it is kept with an object. A building whose door doesn't turn is drawn as quickly as any other
    /// without one.
    pub fn kept(self, rig: &Rig) -> Option<Self> {
        let is_still = self.clip.is_empty()
            && self.files.is_empty()
            && !rig.bends
            && self.face.is_empty()
            && !(self.blinks && rig.face.can_blink())
            && self.loose.is_empty();
        (!is_still).then_some(self)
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
        take!(
            clip, speed, repeats, start, in_place, carries, stands, collapses, files, steps,
            blinks, face, loose
        );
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
    /// The names of the parts that can swing. Each is there once.
    pub parts: Vec<String>,
    /// What it stands on, if it has that.
    pub legs: Option<Arc<Legs>>,
    /// What falls when nothing holds it up. Empty if it can't.
    pub limbs: Limbs,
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
        let moved: Vec<_> = (meshes.iter())
            .flat_map(|mesh| faces::farthest(mesh))
            .collect();
        let reach = skeleton::reach(vertices.clone().chain(&moved), rig.joints.len());
        let mut parts: Vec<String> = Vec::new();
        for mesh in meshes.iter().filter(|mesh| !mesh.skin.is_empty()) {
            if !parts.contains(&mesh.name) {
                parts.push(mesh.name.clone());
            }
        }
        let legs = Legs::new(rig).filter(|_| rig.bends);
        let limbs = match rig.bends {
            true => Limbs::new(rig, legs.as_ref(), vertices),
            false => Limbs::default(),
        };
        let bounds = skeleton::bounds(rig, &clips, &reach);
        Self {
            parts,
            reach: with_falls(rig, bounds, legs.as_ref(), &limbs),
            legs: legs.map(Arc::new),
            limbs,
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

    /// Its parts that are loose by their names, such as hair. Nobody chose them yet.
    pub fn usual_loose(&self) -> Vec<Loose> {
        let parts = self.parts.iter();
        let found = parts.filter_map(|part| Some(Kind::of_name(part)?.usual(part)));
        found.collect()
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
        for (name, strength) in &animator.face {
            if let Some(shape) = self.rig.face.find(name) {
                playing.set_face(time, shape, *strength, 0.0);
            }
        }
        playing
    }
}

/// The ball around a character, also when it stands on a slope or lies on the ground.
fn with_falls(
    rig: &Rig,
    (middle, radius): (Vec3, f32),
    legs: Option<&Legs>,
    limbs: &Limbs,
) -> (Vec3, f32) {
    let radius = radius + legs.map_or(0.0, Legs::reach);
    let Some(hips) = limbs.0.first() else {
        return (middle, radius);
    };
    // It falls around its hips, which then lie between the ground and where they are now.
    let hips = rig.places(&rig.rest())[hips.bone].w_axis.truncate();
    let other = hips.with_y(hips.y / 2.0);
    let far = other.distance(middle) + radius;
    if other.is_finite() && far.is_finite() {
        (other, far)
    } else {
        (middle, radius)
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

    /// Lets it blink, if it can and should. Each `seed` does it at other times.
    pub fn live(self, animator: &Animator, seed: usize) -> Self {
        if animator.blinks && self.cast.rig.face.can_blink() {
            self.change(|playing| playing.blink(seed as u64));
        }
        self
    }

    /// Where all its bones are, before the object's own transform.
    pub fn places(&self, time: f32) -> Vec<Mat4> {
        let rig = &self.cast.rig;
        rig.places(&self.read(|playing| playing.pose(time, rig)))
    }

    pub fn change(&self, change: impl FnOnce(&mut Playing)) {
        change(&mut self.playing.write().unwrap_or_else(PoisonError::into_inner));
    }

    pub fn read<T>(&self, read: impl FnOnce(&Playing) -> T) -> T {
        read(&self.playing.read().unwrap_or_else(PoisonError::into_inner))
    }
}

/// All objects that play animations in a game, by their places in the document.
#[derive(Default)]
pub struct Characters {
    actors: HashMap<usize, Actor>,
    /// Those that only scripts can let move, and that none has moved yet. They are drawn like everything
    /// else, which is faster.
    still: HashSet<usize>,
    /// What they hold or wear, by its place in the document.
    held: HashMap<usize, Hold>,
    /// What scripts said about particles.
    particles: HashMap<usize, SharedSaid>,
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
    /// Lets a shape of its face go to a strength.
    Face {
        shape: String,
        strength: f32,
    },
    /// Lets its mouth follow a voice.
    Speak {
        voice: SharedVoice,
        speed: f32,
        repeats: bool,
    },
    /// The voice that its mouth follows plays in another way.
    Speech(SaidAloud),
}

impl Characters {
    pub fn new(document: &Document, library: &Library) -> Self {
        let mut characters = Self::default();
        let usual = Animator::default();
        // A script can also move other objects than its own.
        let has_scripts = (document.objects.iter()).any(|object| !object.scripts.is_empty());
        for (index, object) in document.objects.iter().enumerate() {
            if has_scripts && object.shape.is_particles() {
                characters.begin_particles(index, Some(0.0));
            }
            if let Some((hold, cast)) = library.hold(document, object) {
                characters.held.insert(index, hold);
                // One that never moves can hold something too.
                let owner = document.objects[hold.owner].animator.as_ref();
                let animator = owner.unwrap_or(&usual);
                let actor = || Actor::new(cast, animator, 0.0).live(animator, hold.owner);
                characters.actors.entry(hold.owner).or_insert_with(actor);
                if owner.is_none() {
                    characters.still.insert(hold.owner);
                }
            }
            if object.animator.is_none() && !has_scripts {
                continue;
            }
            let Some(cast) = library.cast(object) else {
                continue;
            };
            let animator = object.animator.as_ref().unwrap_or(&usual);
            if object.animator.is_none() {
                characters.still.insert(index);
            }
            let actor = Actor::new(cast, animator, 0.0).live(animator, index);
            characters.actors.insert(index, actor);
        }
        characters
    }

    /// What scripts said about the particles of an object.
    pub fn said(&self, object: usize) -> Option<SharedSaid> {
        self.particles.get(&object).cloned()
    }

    /// Says something about them. False if the object has none.
    pub fn say_of_particles(&mut self, object: usize, say: impl FnOnce(&mut Said)) -> bool {
        let Some(said) = self.particles.get(&object) else {
            return false;
        };
        say(&mut said.write().unwrap_or_else(|broken| broken.into_inner()));
        true
    }

    /// The same for a new object, or one that is another now.
    pub fn begin_particles(&mut self, object: usize, began: Option<f64>) {
        self.particles.remove(&object);
        if let Some(began) = began {
            let said = Said {
                began,
                ..Default::default()
            };
            self.particles.insert(object, Arc::new(RwLock::new(said)));
        }
    }

    pub fn get(&self, object: usize) -> Option<&Actor> {
        self.actors.get(&object)
    }

    /// The same for one that is drawn as its animations move it.
    pub fn moved(&self, object: usize) -> Option<&Actor> {
        self.get(object).filter(|_| !self.still.contains(&object))
    }

    /// What holds an object.
    pub fn hold(&self, object: usize) -> Option<Hold> {
        self.held.get(&object).copied()
    }

    /// Everything that is held, in the same order every time.
    pub fn all_held(&self) -> Vec<(usize, Hold)> {
        let held = self.held.iter().map(|(&object, &hold)| (object, hold));
        let mut held: Vec<_> = held.collect();
        held.sort_unstable_by_key(|(object, _)| *object);
        held
    }

    /// Lets a character hold something from now on. Says what is wrong if it can't.
    pub fn attach(
        &mut self,
        object: usize,
        owner: usize,
        bone: &str,
        place: impl FnOnce(&Actor, usize) -> Place,
    ) -> Result<(), String> {
        if object == owner || self.held.contains_key(&owner) {
            return Err("nothing can be attached to what is attached itself".into());
        }
        if self.held.values().any(|hold| hold.owner == object) {
            return Err("it holds something, so it can't be attached".into());
        }
        let actor = self.actors.get(&owner).ok_or("it has no bones")?;
        let found =
            (actor.cast.rig.find(bone)).ok_or_else(|| format!("it has no bone {bone:?}"))?;
        let place = place(actor, found);
        let hold = Hold {
            owner,
            bone: found,
            place,
        };
        self.held.insert(object, hold);
        Ok(())
    }

    /// Those that move, in the same order every time.
    pub fn all_moved(&self) -> Vec<usize> {
        let moved = self.actors.keys().filter(|one| !self.still.contains(one));
        let mut moved: Vec<_> = moved.copied().collect();
        moved.sort_unstable();
        moved
    }

    /// From now on, it is drawn as its bones are. Returns if it wasn't before.
    pub fn wake(&mut self, object: usize) -> bool {
        self.still.remove(&object)
    }

    /// A copy takes over the body of another one, as it is at this moment, and all that it holds.
    pub fn take_body(&mut self, from: usize, to: usize) {
        if let Some(actor) = self.actors.get(&from).cloned() {
            self.actors.insert(to, actor);
            self.still.remove(&to);
        }
        for hold in self.held.values_mut().filter(|hold| hold.owner == from) {
            hold.owner = to;
        }
    }

    pub fn put_back(&mut self, object: usize, hold: Hold) {
        self.held.insert(object, hold);
    }

    /// Returns if something held it.
    pub fn detach(&mut self, object: usize) -> bool {
        self.held.remove(&object).is_some()
    }

    /// An object has a copy now, which starts from the beginning.
    pub fn copy(&mut self, from: usize, to: usize, animator: &Animator, time: f32) {
        if let Some(cast) = self.actors.get(&from).map(|actor| actor.cast.clone()) {
            let actor = Actor::new(cast, animator, time).live(animator, to);
            self.actors.insert(to, actor);
            if self.still.contains(&from) {
                self.still.insert(to);
            }
        }
    }

    pub fn remove(&mut self, object: usize) {
        self.actors.remove(&object);
        self.still.remove(&object);
        self.held.remove(&object);
    }

    /// Returns whether it moves for the first time, so that it has to be drawn in another way. Says what is
    /// wrong if it can't be done.
    pub fn order(
        &mut self,
        object: usize,
        time: f32,
        fade: f32,
        order: &Order,
    ) -> Result<bool, String> {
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
            Order::Face { shape, strength } => {
                let face = &cast.rig.face;
                let found = face.find(shape).ok_or_else(|| {
                    let names = face.shapes.join(", ");
                    format!("its face has no {shape:?}, only: {names}")
                })?;
                if !strength.is_finite() {
                    return Err("the strength for its face is no number".into());
                }
                let (low, high) = (*faces::STRENGTHS.start(), *faces::STRENGTHS.end());
                let strength = strength.clamp(low, high);
                actor.change(|playing| playing.set_face(time, found, strength, manner.fade));
            }
            Order::Speech(said) => {
                actor.change(|playing| playing.change_speech(time, *said));
                return Ok(false);
            }
            Order::Speak {
                voice,
                speed,
                repeats,
            } => {
                // Without a mouth that opens, it is only heard.
                if !cast.rig.face.can_talk() {
                    return Ok(false);
                }
                let (speed, repeats) = (*speed, *repeats);
                actor.change(|playing| playing.speak(time, voice.clone(), speed, repeats));
            }
        }
        Ok(!matches!(order, Order::Speed(_)) && self.still.remove(&object))
    }

    /// The name of what it plays.
    pub fn current(&self, object: usize, time: f32) -> Option<String> {
        let actor = self.actors.get(&object)?;
        actor.read(|playing| playing.current(time).map(str::to_owned))
    }

    /// If nothing plays any more. That is also so for an object without animations.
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
        "{} only has animations. Drag it from the assets onto a character, or select one and add the \
         file under Animation in the Inspector.",
        path.display()
    )
}
