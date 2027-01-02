//! Sounds as they are saved: the files, Sound Cues, synths and music in the assets, what an object plays, how a sound gets quieter
//! with the distance, and how a place sounds. speakers.rs plays them, and hearing.rs says what is
//! heard when.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use glam::{Quat, Vec3, vec3};
use serde::{Deserialize, Serialize};

use crate::{
    animation::Property,
    cues::{Cue, CueKind, DOPPLER},
    document::{Document, Object},
    mixer::{PRIORITY, USUAL_PRIORITY},
    music::Music,
};

/// The limits of the numbers. The inspector and the AI tools have the same.
pub const VOLUME: [f32; 2] = [0.0, 4.0];
pub const PITCH: [f32; 2] = [0.1, 4.0];
/// Inner sizes and the distance after them, in meters.
pub const SIZE: [f32; 2] = [0.0, 1000.0];
pub const FALLOFF: [f32; 2] = [0.1, 5000.0];
/// From the middle of a cone to its edge, in degrees.
pub const ANGLE: [f32; 2] = [0.0, 180.0];
pub const PART: [f32; 2] = [0.0, 1.0];
/// Points of a custom curve.
pub const MOST_POINTS: usize = 16;

/// The highest tone that people hear, in hertz. A sound that is clear up to here is not dulled.
pub const CLEAR: f32 = 20_000.0;
/// What is left of it behind a wall, and far away in thick air.
const DULL: f32 = 600.0;

/// A file with a sound, or what makes one: a cue, a synth or music.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct SoundAsset {
    pub id: u32,
    pub name: String,
    /// Empty for those without one.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub file: PathBuf,
    /// Chooses and changes other sounds, or computes one, instead of having a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cue: Option<Cue>,
    /// Loops that go together on the beat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub music: Option<Music>,
    /// 1 is as loud as the file.
    #[serde(default = "one")]
    pub volume: f32,
    /// 2 is twice as fast, and an octave higher.
    #[serde(default = "one")]
    pub pitch: f32,
    #[serde(default)]
    pub repeats: bool,
    /// It is read from the disk while it plays, instead of being in memory as a whole.
    #[serde(default)]
    pub streams: bool,
    /// It goes on while the game is paused, such as music.
    #[serde(default)]
    pub plays_in_pause: bool,
    /// The group of the Mixer that it belongs to. Without one, it is in Master.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
    /// How important it is when not all sounds can play.
    #[serde(default = "usual_priority")]
    pub priority: f32,
    /// How it gets quieter when a script plays it somewhere. Without one, as usual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attenuation: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

impl SoundAsset {
    /// One that plays other sounds.
    pub fn of_cue(name: String, cue: Cue, folder: Option<String>) -> Self {
        Self {
            id: 0,
            name,
            file: PathBuf::new(),
            cue: Some(cue),
            music: None,
            volume: 1.0,
            pitch: 1.0,
            repeats: false,
            streams: false,
            plays_in_pause: false,
            group: None,
            priority: USUAL_PRIORITY,
            attenuation: None,
            folder,
        }
    }

    pub fn of_file(name: String, file: PathBuf, folder: Option<String>) -> Self {
        Self {
            file,
            cue: None,
            ..Self::of_cue(name, Cue::default(), folder)
        }
    }

    pub fn of_music(name: String, music: Music, folder: Option<String>) -> Self {
        Self {
            cue: None,
            music: Some(music),
            ..Self::of_cue(name, Cue::default(), folder)
        }
    }

    pub fn has_file(&self) -> bool {
        self.cue.is_none() && self.music.is_none()
    }

    /// If it plays others by rules.
    pub fn is_cue(&self) -> bool {
        self.cue.as_ref().is_some_and(|cue| !cue.is_synth())
    }

    pub fn is_synth(&self) -> bool {
        self.cue.as_ref().is_some_and(Cue::is_synth)
    }

    /// If it is computed while it plays.
    pub fn is_computed(&self) -> bool {
        self.is_synth() || self.music.is_some()
    }

    /// The sounds that it is made of.
    pub fn inside(&self) -> impl Iterator<Item = u32> {
        let cue = self.cue.iter().flat_map(Cue::sounds);
        cue.chain(self.music.iter().flat_map(Music::sounds))
    }

    pub fn icon(&self) -> crate::icons::Icon {
        match (self.is_cue(), self.is_synth(), &self.music) {
            (true, ..) => crate::icons::CUE,
            (_, true, _) => crate::icons::SYNTH,
            (.., Some(_)) => crate::icons::MUSIC,
            _ => crate::icons::SOUND,
        }
    }

    /// What it is called in the editor.
    pub fn kind(&self) -> &'static str {
        match (self.is_cue(), self.is_synth(), &self.music) {
            (true, ..) => "Sound Cue",
            (_, true, _) => "Synth",
            (.., Some(_)) => "Music",
            _ => "Sound",
        }
    }
}

fn is_empty(path: &Path) -> bool {
    path.as_os_str().is_empty()
}

fn one() -> f32 {
    1.0
}

fn usual_priority() -> f32 {
    USUAL_PRIORITY
}

/// How sounds get quieter with the distance, for all that use it.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct AttenuationAsset {
    pub id: u32,
    pub name: String,
    pub settings: Attenuation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// Where a sound is as loud as it gets.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Form {
    Sphere,
    Capsule,
    Box,
    Cone,
}

impl Form {
    pub const ALL: [(&'static str, Self); 4] = [
        ("Sphere", Self::Sphere),
        ("Capsule", Self::Capsule),
        ("Box", Self::Box),
        ("Cone", Self::Cone),
    ];
}

/// How loud it is on the way from there to where it can't be heard any more.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Curve {
    Linear,
    Logarithmic,
    Inverse,
    LogReverse,
    Natural,
    Custom,
}

impl Curve {
    pub const ALL: [(&'static str, Self, &'static str); 6] = [
        ("Linear", Self::Linear, "The same less with every meter"),
        (
            "Logarithmic",
            Self::Logarithmic,
            "Quickly quieter nearby, and slowly far away",
        ),
        (
            "Inverse",
            Self::Inverse,
            "Very loud next to it, and then quiet for a long way",
        ),
        (
            "Log Reverse",
            Self::LogReverse,
            "Loud for most of the way, and then quickly gone",
        ),
        (
            "Natural Sound",
            Self::Natural,
            "The same number of decibels less with every meter, as it seems to people",
        ),
        ("Custom", Self::Custom, "As you draw it"),
    ];

    /// How loud it is at a part of the way, from 1 to 0.
    pub fn at(self, part: f32, points: &[[f32; 2]]) -> f32 {
        if part <= 0.0 && self != Self::Custom {
            return 1.0;
        }
        if part >= 1.0 {
            return 0.0;
        }
        let loud = match self {
            Self::Linear => 1.0 - part,
            Self::Logarithmic => -0.5 * part.ln(),
            // It would never end by itself.
            Self::Inverse => (0.02 / part - 0.02) / 0.98,
            Self::LogReverse => 1.0 + 0.5 * (1.0 - part).ln(),
            Self::Natural => 10f32.powf(-60.0 * part / 20.0),
            Self::Custom => through(points, part),
        };
        loud.clamp(0.0, 1.0)
    }
}

/// The height of a line through points at a place between them.
fn through(points: &[[f32; 2]], at: f32) -> f32 {
    let Some(next) = points.iter().position(|[x, _]| *x >= at) else {
        return points.last().map_or(1.0 - at, |[_, y]| *y);
    };
    let [x, y] = points[next];
    let Some([before, low]) = next.checked_sub(1).map(|last| points[last]) else {
        return y;
    };
    low + (y - low) * (at - before) / (x - before).max(1e-6)
}

/// How much louder sounds can come back from walls than in reality.
pub const REFLECTIONS: [f32; 2] = [0.0, 4.0];

/// How a sound that is somewhere gets quieter and duller.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Attenuation {
    pub form: Form,
    /// How large that is, in meters. The radius of a sphere or a cone is the first. A capsule has its
    /// radius and half its height, and a box half of each side.
    pub size: [f32; 3],
    /// How wide a cone is where it is loud, and where it ends, from its middle and in degrees.
    pub angles: [f32; 2],
    /// From there to where nothing is heard, in meters.
    pub falloff: f32,
    pub curve: Curve,
    /// Of a custom curve: parts of the way, and how loud it is there.
    #[serde(skip_serializing_if = "is_usual")]
    pub points: Vec<[f32; 2]>,
    /// It is heard from the side where it is.
    pub directional: bool,
    /// How much duller it gets with the distance, from 0 to 1.
    pub air: f32,
    /// How much walls between it and the camera keep away, from 0 to 1.
    pub walls: f32,
    /// How much of it the echo of a place gives back, from 0 to 1.
    pub echo: f32,
    /// How much higher it gets while it comes closer, and lower while it goes away. 1 is as in the air.
    #[serde(skip_serializing_if = "is_nothing")]
    pub doppler: f32,
    /// It comes from all around, also from above and behind, for somebody with headphones.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub binaural: bool,
    /// How loud it comes back from what is solid around it, where 1 is as in reality.
    #[serde(skip_serializing_if = "is_nothing")]
    pub reflections: f32,
}

fn is_nothing(number: &f32) -> bool {
    *number == 0.0
}

/// A line straight down.
fn usual_points() -> Vec<[f32; 2]> {
    vec![[0.0, 1.0], [0.5, 0.5], [1.0, 0.0]]
}

fn is_usual(points: &[[f32; 2]]) -> bool {
    points == usual_points()
}

impl Default for Attenuation {
    fn default() -> Self {
        Self {
            form: Form::Sphere,
            size: [1.0; 3],
            angles: [30.0, 60.0],
            falloff: 25.0,
            curve: Curve::Linear,
            points: usual_points(),
            directional: true,
            air: 0.3,
            walls: 0.7,
            echo: 1.0,
            doppler: 0.0,
            binaural: false,
            reflections: 0.0,
        }
    }
}

/// How something sounds where the camera is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Reaching {
    /// From 0 to 1.
    pub volume: f32,
    /// The highest tone that is left, in hertz.
    pub clear_to: f32,
    /// How much it comes from one side, from 0 to 1. Inside of a large sound, it is all around.
    pub sided: f32,
}

impl Attenuation {
    /// Says what is wrong with it, if it can't be used.
    pub fn check(&self) -> Result<(), String> {
        let within = |value: f32, [low, high]: [f32; 2]| (low..=high).contains(&value);
        let sorted = self.points.windows(2).all(|pair| pair[0][0] < pair[1][0]);
        let is_right = self.size.iter().all(|size| within(*size, SIZE))
            && self.angles.iter().all(|angle| within(*angle, ANGLE))
            && within(self.falloff, FALLOFF)
            && (self.points.iter().flatten()).all(|number| within(*number, PART))
            && (2..=MOST_POINTS).contains(&self.points.len())
            && sorted
            && within(self.air, PART)
            && within(self.walls, PART)
            && within(self.echo, PART)
            && within(self.doppler, DOPPLER)
            && within(self.reflections, REFLECTIONS);
        match is_right {
            true => Ok(()),
            false => Err("has a sound with a number that is too large or too small".into()),
        }
    }

    /// The farthest that it is heard from its middle, in meters.
    pub fn reach(&self) -> f32 {
        let [x, y, z] = self.size;
        let inner = match self.form {
            Form::Sphere | Form::Cone => x,
            Form::Capsule => x.max(y),
            Form::Box => vec3(x, y, z).length(),
        };
        inner + self.falloff
    }

    /// How far outside of its shape a place is, and where inside, from 0 in the middle to 1 at the
    /// edge. The place is seen from the sound.
    fn outside(&self, place: Vec3) -> (f32, f32) {
        let [x, y, z] = self.size;
        // From a line, a box or a point, and how thick that is.
        let (core, round) = match self.form {
            Form::Sphere | Form::Cone => (Vec3::ZERO, x),
            Form::Capsule => (Vec3::Y * (y - x).max(0.0), x),
            Form::Box => (vec3(x, y, z), 0.0),
        };
        let far = place.distance(place.clamp(-core, core));
        let outside = (far - round).max(0.0);
        let inside = match self.form {
            Form::Box => (place.abs() / core.max(Vec3::splat(1e-3))).max_element(),
            _ => far / round.max(1e-3),
        };
        // Right next to the ear it must not jump from side to side.
        let near = place.length() / 0.5;
        (outside, inside.min(near).min(1.0))
    }

    /// How it reaches a place, when the sound is somewhere with a rotation.
    pub fn at(&self, sound: (Vec3, Quat), ear: Vec3) -> Reaching {
        let own = sound.1.inverse() * (ear - sound.0);
        let (far, sided) = self.outside(own);
        let part = far / self.falloff.max(1e-3);
        let mut volume = self.curve.at(part, &self.points);
        if self.form == Form::Cone && own.length() > 1e-3 {
            let angle = own.angle_between(Vec3::NEG_Z).to_degrees();
            let [inner, outer] = self.angles;
            let edge = (angle - inner) / (outer - inner).max(1e-3);
            volume *= 1.0 - edge.clamp(0.0, 1.0);
        }
        Reaching {
            volume,
            clear_to: dulled(self.air * part.min(1.0)),
            sided: match self.directional {
                true => sided,
                false => 0.0,
            },
        }
    }
}

/// The highest tone that is left when a part of the way to dull is gone, in even steps for the ear.
pub fn dulled(part: f32) -> f32 {
    CLEAR * (DULL / CLEAR).powf(part.clamp(0.0, 1.0))
}

/// How a sound plays around the camera, such as birds in a forest. The object says with its attenuation
/// where the camera has to be.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Ambience {
    /// How long it waits until it plays again: at least and at most, in seconds.
    pub wait: [f32; 2],
    /// How far from the camera it is: at least and at most, in meters over the ground.
    pub distance: [f32; 2],
    /// How far above the camera it can be.
    pub above: f32,
}

impl Default for Ambience {
    fn default() -> Self {
        Self {
            wait: [2.0, 8.0],
            distance: [5.0, 15.0],
            above: 3.0,
        }
    }
}

/// What the numbers of an `Ambience` can be.
pub const WAIT: [f32; 2] = [0.05, 600.0];
pub const AROUND: [f32; 2] = [0.0, 1000.0];

impl Ambience {
    fn is_right(&self) -> bool {
        let within = |value: &f32, [low, high]: [f32; 2]| (low..=high).contains(value);
        self.wait.iter().all(|wait| within(wait, WAIT))
            && self.distance.iter().all(|far| within(far, AROUND))
            && within(&self.above, AROUND)
    }
}

impl Object {
    /// The sounds that it uses: its own, those with a key and that of its steps.
    pub fn sounds(&self) -> impl Iterator<Item = u32> {
        let own = self.sound.iter().filter_map(|own| own.sound);
        let steps = self.animator.iter().filter_map(|animator| animator.steps);
        let tracks = self.tracks.iter();
        let tracks = tracks.filter(|track| track.property == Property::Sound);
        let keys = tracks.flat_map(|track| &track.keys);
        own.chain(steps).chain(keys.map(|key| key.value.x as u32))
    }

    /// Takes the sounds away that aren't there any more.
    pub fn keep_sounds(&mut self, is_known: impl Fn(u32) -> bool) {
        if let Some(own) = &mut self.sound {
            own.sound = own.sound.filter(|id| is_known(*id));
        }
        if let Some(animator) = &mut self.animator {
            animator.steps = animator.steps.filter(|id| is_known(*id));
        }
        for track in &mut self.tracks {
            if track.property == Property::Sound {
                track.keys.retain(|key| is_known(key.value.x as u32));
            }
        }
        self.tracks.retain(|track| !track.keys.is_empty());
    }
}

/// What an object plays.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ObjectSound {
    /// One of `Document::sounds`.
    pub sound: Option<u32>,
    pub volume: f32,
    pub pitch: f32,
    /// As soon as the scene plays. Otherwise a script starts it, or that its object breaks.
    pub starts: bool,
    /// It is equally loud everywhere, such as music.
    pub everywhere: bool,
    /// It plays again and again around the camera, instead of where the object is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub around: Option<Ambience>,
    /// A group of the Mixer, instead of that of the sound.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
    /// One of `Document::attenuations`, instead of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared: Option<u32>,
    pub attenuation: Attenuation,
}

impl Default for ObjectSound {
    fn default() -> Self {
        Self {
            sound: None,
            volume: 1.0,
            pitch: 1.0,
            starts: true,
            everywhere: false,
            around: None,
            group: None,
            shared: None,
            attenuation: Attenuation::default(),
        }
    }
}

impl ObjectSound {
    pub fn check(&self) -> Result<(), String> {
        let within = |value: f32, [low, high]: [f32; 2]| (low..=high).contains(&value);
        if !within(self.volume, VOLUME) || !within(self.pitch, PITCH) {
            return Err("has a sound with an impossible volume or pitch".into());
        }
        if !self.around.as_ref().is_none_or(Ambience::is_right) {
            return Err("has a sound around the camera with an impossible number".into());
        }
        self.attenuation.check()
    }

    /// Changes what is different between two versions of another one.
    pub fn take_changes(&mut self, before: &Self, after: &Self) {
        macro_rules! take {
            ($($($part:ident).+),*) => {$(
                if before.$($part).+ != after.$($part).+ {
                    self.$($part).+ = after.$($part).+.clone();
                }
            )*};
        }
        take!(sound, volume, pitch, starts, everywhere, group, shared);
        take!(attenuation.form, attenuation.falloff, attenuation.curve);
        take!(attenuation.size, attenuation.angles, attenuation.points);
        take!(attenuation.directional, attenuation.air, attenuation.walls);
        take!(attenuation.echo, attenuation.doppler, around);
        take!(attenuation.binaural, attenuation.reflections);
    }
}

/// How a place gives sounds back.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Echo {
    /// How loud it is, from 0 to 1.
    pub amount: f32,
    /// From 0 for a small room to 1 for a cathedral.
    pub size: f32,
    /// How much softer it gets with every wall that it hits, from 0 for stone to 1 for carpets.
    pub softness: f32,
}

impl Echo {
    pub const NONE: Self = Self {
        amount: 0.0,
        size: 0.5,
        softness: 0.5,
    };
    pub const PLACES: [(&'static str, Self); 6] = [
        ("Small Room", Self::new(0.15, 0.1, 0.6)),
        ("Hall", Self::new(0.3, 0.55, 0.4)),
        ("Bathroom", Self::new(0.35, 0.25, 0.05)),
        ("Cave", Self::new(0.45, 0.8, 0.3)),
        ("Cathedral", Self::new(0.5, 1.0, 0.25)),
        ("Forest", Self::new(0.1, 0.65, 0.95)),
    ];

    const fn new(amount: f32, size: f32, softness: f32) -> Self {
        Self {
            amount,
            size,
            softness,
        }
    }

    pub fn is_possible(&self) -> bool {
        [self.amount, self.size, self.softness]
            .iter()
            .all(|number| (PART[0]..=PART[1]).contains(number))
    }

    /// Something in between.
    pub fn mixed(&self, other: &Self, part: f32) -> Self {
        // One that isn't heard has no size of its own.
        let own = if self.amount > 0.0 { self } else { other };
        let mix = |from: f32, to: f32| from + (to - from) * part;
        Self {
            amount: mix(self.amount, other.amount),
            size: mix(own.size, other.size),
            softness: mix(own.softness, other.softness),
        }
    }
}

impl Default for Echo {
    fn default() -> Self {
        Self::PLACES[1].1
    }
}

impl Document {
    /// If some sound comes back from walls.
    pub fn has_reflections(&self) -> bool {
        let shared = self.attenuations.iter().map(|asset| &asset.settings);
        let own = self
            .objects
            .iter()
            .filter_map(|object| object.sound.as_ref());
        let own = own.map(|sound| &sound.attenuation);
        shared.chain(own).any(|own| own.reflections > 0.0)
    }

    pub fn sound(&self, id: u32) -> Option<&Arc<SoundAsset>> {
        let own = self.sounds.iter().find(|sound| sound.id == id);
        own.or_else(|| crate::breaking_sounds::sound(id))
    }

    pub fn sound_mut(&mut self, id: u32) -> Result<&mut SoundAsset, String> {
        let known = self.sounds.iter_mut().find(|known| known.id == id);
        let known = known.ok_or_else(|| format!("There is no sound {id}."))?;
        Ok(Arc::make_mut(known))
    }

    pub fn attenuation(&self, id: u32) -> Option<&Arc<AttenuationAsset>> {
        self.attenuations.iter().find(|known| known.id == id)
    }

    pub fn attenuation_mut(&mut self, id: u32) -> Result<&mut AttenuationAsset, String> {
        let known = self.attenuations.iter_mut().find(|known| known.id == id);
        let known = known.ok_or_else(|| format!("There is no attenuation {id}."))?;
        Ok(Arc::make_mut(known))
    }

    /// How the sound of an object gets quieter. Nothing if it is equally loud everywhere.
    pub fn attenuation_of<'a>(&'a self, sound: &'a ObjectSound) -> Option<&'a Attenuation> {
        let shared = sound.shared.and_then(|id| self.attenuation(id));
        let own = shared.map_or(&sound.attenuation, |shared| &shared.settings);
        (!sound.everywhere).then_some(own)
    }

    /// The names of the objects that play a sound.
    pub fn players(&self, sound: u32) -> impl Iterator<Item = &str> {
        let objects = self.all_objects();
        let objects = objects.filter(move |object| object.sounds().any(|known| known == sound));
        objects.map(|object| object.name.as_str())
    }

    /// The names of the objects and sounds that use an attenuation.
    pub fn attenuated(&self, id: u32) -> impl Iterator<Item = &str> {
        let uses = move |own: &ObjectSound| own.shared == Some(id);
        let objects = self.all_objects();
        let objects = objects.filter(move |object| object.sound.as_ref().is_some_and(uses));
        let sounds = self.sounds.iter();
        let sounds = sounds.filter(move |sound| {
            let inside = sound.cue.as_ref().map(|cue| cue.attenuations());
            sound.attenuation == Some(id) || inside.into_iter().flatten().any(|inside| inside == id)
        });
        (objects.map(|object| object.name.as_str())).chain(sounds.map(|sound| sound.name.as_str()))
    }

    pub fn check_sounds(&mut self) -> Result<(), String> {
        let mut ids = HashSet::from([0]);
        for known in &self.attenuations {
            if !ids.insert(known.id) {
                let name = &known.name;
                return Err(format!("the attenuation {name:?} has the id of another"));
            }
            let fine = known.settings.check();
            fine.map_err(|error| format!("{:?} {error}", known.name))?;
        }
        let has_attenuation = |id: &u32| ids.contains(id);
        let mut sounds = HashSet::from([0]);
        for sound in &mut self.sounds {
            let within = |value: f32, [low, high]: [f32; 2]| (low..=high).contains(&value);
            let name = &sound.name;
            if !sounds.insert(sound.id) {
                return Err(format!("the sound {name:?} has the id of another"));
            }
            if !within(sound.volume, VOLUME) || !within(sound.pitch, PITCH) {
                return Err(format!("the sound {name:?} has a wrong volume or pitch"));
            }
            if !within(sound.priority, PRIORITY) {
                return Err(format!("the sound {name:?} has a wrong priority"));
            }
            if !sound.attenuation.iter().all(has_attenuation) {
                Arc::make_mut(sound).attenuation = None;
            }
        }
        for sound in &mut self.sounds {
            if let Some(music) = &sound.music
                && music.sounds().any(|id| !sounds.contains(&id))
            {
                let music = Arc::make_mut(sound).music.as_mut().expect("it has one");
                music.keep_sounds(|id| sounds.contains(&id));
            }
            if sound.music.is_some() {
                continue;
            }
            let Some(cue) = &sound.cue else {
                if is_empty(&sound.file) {
                    return Err(format!("the sound {:?} has no file", sound.name));
                }
                continue;
            };
            let is_gone = |kind: &CueKind| match kind {
                CueKind::Attenuation { attenuation } => {
                    attenuation.is_some_and(|id| !has_attenuation(&id))
                }
                kind => kind
                    .sound()
                    .flatten()
                    .is_some_and(|id| !sounds.contains(&id)),
            };
            if cue.nodes.iter().any(|node| is_gone(&node.kind)) {
                let cue = Arc::make_mut(sound).cue.as_mut().expect("it has one");
                for node in cue.nodes.iter_mut().filter(|node| is_gone(&node.kind)) {
                    match &mut node.kind {
                        CueKind::Attenuation { attenuation } => *attenuation = None,
                        kind => drop(kind.sound_mut().map(Option::take)),
                    }
                }
            }
        }
        for sound in &self.sounds {
            self.check_cue(sound.id)
                .map_err(|error| format!("{:?} is broken: {error}", sound.name))?;
        }
        let reusables = self.reusables.iter_mut();
        let reusables = reusables.filter(|known| known.object.sounds().next().is_some());
        let reusables = reusables.map(|known| &mut Arc::make_mut(known).object);
        let objects = self.objects.iter_mut().chain(reusables);
        for object in objects {
            object.keep_sounds(|id| sounds.contains(&id));
            if let Some(own) = &mut object.sound {
                own.shared = own.shared.filter(has_attenuation);
            }
        }
        Ok(())
    }
}

pub fn is_sound(path: &Path) -> bool {
    let ending = path.extension().unwrap_or_default().to_string_lossy();
    SOUND_FILES.1.contains(&ending.to_lowercase().as_str())
}

/// The files that can be played.
pub const SOUND_FILES: (&str, &[&str]) = ("Sound", &["wav", "ogg", "mp3", "flac"]);

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(attenuation: &Attenuation, x: f32, y: f32, z: f32) -> Reaching {
        attenuation.at((Vec3::ZERO, Quat::IDENTITY), vec3(x, y, z))
    }

    #[test]
    fn every_curve_goes_from_loud_to_silent() {
        let points = usual_points();
        for (name, curve, _) in Curve::ALL {
            assert_eq!(curve.at(0.0, &points), 1.0, "{name}");
            assert_eq!(curve.at(1.0, &points), 0.0, "{name}");
            let all: Vec<_> = (0..=100)
                .map(|step| curve.at(step as f32 / 100.0, &points))
                .collect();
            assert!(all.is_sorted_by(|a, b| a >= b), "{name}");
            // Nothing is heard to stop there.
            assert!(all[99] < 0.03 || curve == Curve::LogReverse, "{name}");
        }
        // In the middle, they are as they should be.
        let middle = Curve::ALL.map(|(_, curve, _)| curve.at(0.5, &points));
        let wanted = [0.5, 0.347, 0.0204, 0.653, 0.0316, 0.5];
        for (is, wanted) in middle.into_iter().zip(wanted) {
            assert!((is - wanted).abs() < 1e-3, "{is}, not {wanted}");
        }
    }

    #[test]
    fn a_drawn_curve_goes_through_its_points() {
        let points = [[0.0, 0.2], [0.25, 1.0], [0.75, 0.4]];
        let at = |part| Curve::Custom.at(part, &points);
        assert_eq!((at(0.0), at(0.25), at(0.5)), (0.2, 1.0, 0.7));
        assert!((at(0.9) - 0.4).abs() < 1e-6 && at(1.0) == 0.0);
    }

    #[test]
    fn each_shape_is_loud_inside() {
        let mut sound = Attenuation {
            size: [2.0, 5.0, 3.0],
            falloff: 10.0,
            ..Attenuation::default()
        };
        assert_eq!(heard(&sound, 2.0, 0.0, 0.0).volume, 1.0);
        assert!((heard(&sound, 7.0, 0.0, 0.0).volume - 0.5).abs() < 1e-5);
        sound.form = Form::Capsule;
        assert_eq!(heard(&sound, 0.0, 5.0, 0.0).volume, 1.0);
        assert!((heard(&sound, 0.0, 10.0, 0.0).volume - 0.5).abs() < 1e-5);
        sound.form = Form::Box;
        assert_eq!(heard(&sound, 2.0, 5.0, 3.0).volume, 1.0);
        assert!((heard(&sound, 0.0, 0.0, -8.0).volume - 0.5).abs() < 1e-5);
        sound.form = Form::Cone;
        sound.size[0] = 1.0;
        // It looks along -z, and is silent behind.
        assert!((heard(&sound, 0.0, 0.0, -6.0).volume - 0.5).abs() < 1e-5);
        assert_eq!(heard(&sound, 0.0, 0.0, 6.0).volume, 0.0);
        let edge = heard(&sound, 1.0, 0.0, -1.0).volume;
        assert!(edge > 0.4 && edge < 0.6, "{edge}");
        let turned = (Vec3::ZERO, Quat::from_rotation_y(std::f32::consts::PI));
        assert!(sound.at(turned, vec3(0.0, 0.0, 6.0)).volume > 0.49);
    }

    #[test]
    fn far_sounds_are_duller_and_near_ones_all_around() {
        let sound = Attenuation {
            air: 1.0,
            size: [4.0; 3],
            ..Attenuation::default()
        };
        assert_eq!(heard(&sound, 4.0, 0.0, 0.0).clear_to, CLEAR);
        let far = heard(&sound, 29.0, 0.0, 0.0);
        assert!((far.clear_to - DULL).abs() < 1.0 && far.sided == 1.0);
        assert!((heard(&sound, 2.0, 0.0, 0.0).sided - 0.5).abs() < 1e-5);
        assert_eq!(heard(&sound, 0.0, 0.0, 0.0).sided, 0.0);
    }

    #[test]
    fn wrong_numbers_are_refused() {
        assert_eq!(ObjectSound::default().check(), Ok(()));
        let with = |attenuation| ObjectSound {
            attenuation,
            ..ObjectSound::default()
        };
        let usual = Attenuation::default;
        for wrong in [
            Attenuation {
                falloff: 0.0,
                ..usual()
            },
            Attenuation {
                air: f32::NAN,
                ..usual()
            },
            Attenuation {
                points: vec![[0.5, 1.0], [0.5, 0.0]],
                ..usual()
            },
            Attenuation {
                points: Vec::new(),
                ..usual()
            },
        ] {
            assert!(with(wrong).check().is_err());
        }
    }

    #[test]
    fn only_what_changed_is_taken_over() {
        let before = ObjectSound::default();
        let mut after = before.clone();
        after.attenuation.falloff = 9.0;
        let mut other = ObjectSound {
            volume: 0.5,
            ..ObjectSound::default()
        };
        other.attenuation.air = 0.9;
        other.take_changes(&before, &after);
        let all = (other.volume, other.attenuation.air);
        assert_eq!(all, (0.5, 0.9));
        assert_eq!(other.attenuation.falloff, 9.0);
    }
}
