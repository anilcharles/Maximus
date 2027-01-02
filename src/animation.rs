//! Keyframe animation: values that an object has at certain times, what is in between, and sounds that play
//! at such times.
//!
//! A scene has clips, such as "Door opens". The keys of a clip are stored in the objects that it
//! changes, so that copying or deleting an object takes its keys along.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::document::{Document, Object, Shape};

/// Keys are put at multiples of this, in seconds.
pub const STEP: f32 = 0.05;
/// The longest clip, in seconds.
pub const LONGEST: f32 = 3600.0;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Clip {
    pub id: u32,
    pub name: String,
    /// In seconds.
    pub length: f32,
    /// Starts again at its end.
    pub repeats: bool,
    /// Starts when the game does.
    pub in_game: bool,
}

impl Default for Clip {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Clip".into(),
            length: 2.0,
            repeats: true,
            in_game: true,
        }
    }
}

impl Clip {
    /// The time in the clip, when it has been playing for `time`.
    pub fn local(&self, time: f32) -> f32 {
        if self.repeats && time > self.length {
            time % self.length
        } else {
            time.min(self.length)
        }
    }
}

/// What of an object can have keys.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Property {
    Location,
    Rotation,
    Scale,
    Color,
    Rough,
    Glow,
    Power,
    Reach,
    /// A sound that plays at each key: the number of one of `Document::sounds`, how loud it is, and nothing.
    Sound,
}

impl Property {
    pub const ALL: [Self; 9] = [
        Self::Location,
        Self::Rotation,
        Self::Scale,
        Self::Color,
        Self::Rough,
        Self::Glow,
        Self::Power,
        Self::Reach,
        Self::Sound,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Location => "Location",
            Self::Rotation => "Rotation",
            Self::Scale => "Scale",
            Self::Color => "Color",
            Self::Rough => "Roughness",
            Self::Glow => "Emissive",
            Self::Power => "Intensity",
            Self::Reach => "Range",
            Self::Sound => "Sound",
        }
    }

    /// Whether it does anything for a shape.
    pub fn fits(self, shape: Shape) -> bool {
        match self {
            // It isn't a value of the object.
            Self::Sound => false,
            _ if matches!(
                shape,
                Shape::Sky | Shape::Generator | Shape::Volume | Shape::Sound
            ) =>
            {
                false
            }
            // Only its direction and light count, not where its icon is.
            _ if shape == Shape::Sun => matches!(self, Self::Rotation | Self::Color | Self::Power),
            Self::Location | Self::Rotation => true,
            _ if shape == Shape::Camera => false,
            Self::Scale => true,
            // A model has its own materials, or a shared one.
            Self::Color => shape != Shape::Model,
            Self::Rough | Self::Glow if shape.is_particles() => false,
            Self::Glow if matches!(shape, Shape::Decal | Shape::Water) => false,
            Self::Rough | Self::Glow => !matches!(shape, Shape::Lamp | Shape::Model),
            Self::Power | Self::Reach => shape == Shape::Lamp,
        }
    }

    /// Single numbers are in all three places.
    pub fn of(self, object: &Object) -> Vec3 {
        match self {
            Self::Location => object.position,
            Self::Rotation => object.rotation,
            Self::Scale => object.scale,
            Self::Color => object.color.into(),
            Self::Rough => Vec3::splat(object.roughness),
            Self::Glow => Vec3::splat(object.glow),
            Self::Power => Vec3::splat(object.power),
            Self::Reach => Vec3::splat(object.reach),
            Self::Sound => Vec3::ZERO,
        }
    }

    pub fn set(self, object: &mut Object, value: Vec3) {
        match self {
            Self::Location => object.position = value,
            Self::Rotation => object.rotation = value,
            Self::Scale => object.scale = value,
            Self::Color => object.color = value.to_array(),
            Self::Rough => object.roughness = value.x,
            Self::Glow => object.glow = value.x,
            Self::Power => object.power = value.x,
            Self::Reach => object.reach = value.x,
            Self::Sound => {}
        }
    }
}

/// How a value goes from one key to the next.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Easing {
    /// Slows down where the value turns around, and never goes beyond a key.
    #[default]
    Smooth,
    /// Always as fast.
    Linear,
    /// Stays, and then jumps.
    Hold,
}

impl Easing {
    pub const ALL: [Self; 3] = [Self::Smooth, Self::Linear, Self::Hold];

    pub fn name(self) -> &'static str {
        match self {
            Self::Smooth => "Smooth",
            Self::Linear => "Linear",
            Self::Hold => "Hold",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Key {
    /// In seconds from the start of the clip.
    pub time: f32,
    pub value: Vec3,
    /// Until the next key.
    #[serde(default)]
    pub easing: Easing,
}

/// The keys of one property in one clip.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Track {
    /// The `id` of the clip.
    pub clip: u32,
    pub property: Property,
    /// At least one, in order of time. No two have the same.
    pub keys: Vec<Key>,
}

impl Track {
    /// Adds a key, or changes the one that is there. A new key goes on like the one before it.
    pub fn set(&mut self, time: f32, value: Vec3) {
        match self.keys.binary_search_by(|key| key.time.total_cmp(&time)) {
            Ok(index) => self.keys[index].value = value,
            Err(index) => {
                let before = index.checked_sub(1).map(|index| self.keys[index].easing);
                let easing = before.unwrap_or_default();
                self.keys.insert(
                    index,
                    Key {
                        time,
                        value,
                        easing,
                    },
                );
            }
        }
    }

    pub fn has(&self, time: f32) -> bool {
        self.keys.iter().any(|key| key.time == time)
    }

    /// The value at a time: that of the nearest key before the first and after the last.
    pub fn at(&self, time: f32) -> Vec3 {
        let keys = &self.keys;
        let next = keys.partition_point(|key| key.time <= time);
        if next == 0 {
            return keys[0].value;
        }
        let from = keys[next - 1];
        let Some(to) = keys.get(next) else {
            return from.value;
        };
        let span = to.time - from.time;
        let part = (time - from.time) / span;
        match from.easing {
            Easing::Hold => from.value,
            Easing::Linear => from.value.lerp(to.value, part),
            Easing::Smooth => {
                let (a, b) = (self.slope(next - 1) * span, self.slope(next) * span);
                let (two, three) = (part * part, part * part * part);
                // Rounding must not carry it beyond a key, where a size could become negative.
                (from.value * (2.0 * three - 3.0 * two + 1.0)
                    + a * (three - 2.0 * two + part)
                    + to.value * (3.0 * two - 2.0 * three)
                    + b * (three - two))
                    .clamp(from.value.min(to.value), from.value.max(to.value))
            }
        }
    }

    /// How fast the value changes at a key, so that a smooth line goes through it without going
    /// beyond any. From "A Method for Constructing Local Monotone Piecewise Cubic Interpolants"
    /// (Fritsch and Butland, 1984).
    fn slope(&self, index: usize) -> Vec3 {
        let Some(before) = index.checked_sub(1).map(|before| self.keys[before]) else {
            return Vec3::ZERO;
        };
        let (key, Some(after)) = (self.keys[index], self.keys.get(index + 1)) else {
            return Vec3::ZERO;
        };
        if before.easing == Easing::Hold {
            return Vec3::ZERO;
        }
        let (first, second) = (key.time - before.time, after.time - key.time);
        let a = (key.value - before.value) / first;
        let b = (after.value - key.value) / second;
        let weight = (first + 2.0 * second) / (3.0 * (first + second));
        Vec3::from_array(std::array::from_fn(|axis| {
            let (a, b) = (a[axis], b[axis]);
            if a * b <= 0.0 {
                0.0
            } else {
                a * b / (weight * b + (1.0 - weight) * a)
            }
        }))
    }
}

/// What moves in a scene.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Moves {
    /// Everything is where it was put.
    Nothing,
    /// The clip with this id, to look at it while editing.
    Clip(u32),
    /// Everything that moves in a game.
    Game,
}

/// An object that has keys, on its own.
#[derive(Clone)]
pub struct Animated {
    /// Without its name and keys, so that a copy is cheap.
    still: Object,
    tracks: Vec<(Clip, Track)>,
}

impl Animated {
    /// `None` if it has no keys that count.
    pub fn new(document: &Document, object: &Object, moves: Moves) -> Option<Self> {
        let counts = |clip: &&Clip| match moves {
            Moves::Nothing => false,
            Moves::Clip(id) => clip.id == id,
            Moves::Game => clip.in_game,
        };
        // In the order of the clips, so that a later one wins.
        let tracks: Vec<_> = (document.clips.iter().filter(counts))
            .flat_map(|clip| {
                let own = object.tracks.iter();
                // A sound changes nothing that is seen.
                let own = own.filter(|track| track.property != Property::Sound);
                let own = own.filter(|track| track.clip == clip.id);
                own.map(|track| (clip.clone(), track.clone()))
            })
            .collect();
        (!tracks.is_empty()).then(|| Self {
            still: Object {
                name: String::new(),
                tracks: Vec::new(),
                ..object.clone()
            },
            tracks,
        })
    }

    pub fn at(&self, time: f32) -> Object {
        let mut object = self.still.clone();
        for (clip, track) in &self.tracks {
            track.property.set(&mut object, track.at(clip.local(time)));
        }
        object
    }

    pub fn changes(&self, properties: &[Property]) -> bool {
        let mut tracks = self.tracks.iter();
        tracks.any(|(_, track)| properties.contains(&track.property))
    }
}

/// The same turn as `rotation`, written with the angles closest to `near`. Without this, turning
/// something past 180 degrees would make it spin back between two keys.
pub fn nearest_angles(rotation: Vec3, near: Vec3) -> Vec3 {
    let around = |angles: Vec3| angles + ((near - angles) / 360.0).round() * 360.0;
    // Every turn can be written in two ways.
    let first = around(rotation);
    let other = around(Vec3::new(
        180.0 - rotation.x,
        rotation.y + 180.0,
        rotation.z + 180.0,
    ));
    let far = |angles: Vec3| (angles - near).abs().element_sum();
    if far(other) < far(first) - 0.01 {
        other
    } else {
        first
    }
}

/// The nearest time that keys are put at.
pub fn snapped_time(time: f32) -> f32 {
    // Dividing gives the same number for the same step, whichever way it was reached.
    (time / STEP).round() / (1.0 / STEP).round()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::vec3;

    fn track(keys: &[(f32, f32, Easing)]) -> Track {
        let keys = keys.iter().map(|&(time, value, easing)| Key {
            time,
            value: Vec3::splat(value),
            easing,
        });
        Track {
            clip: 0,
            property: Property::Location,
            keys: keys.collect(),
        }
    }

    #[test]
    fn values_go_from_key_to_key() {
        let track = track(&[
            (1.0, 0.0, Easing::Linear),
            (2.0, 10.0, Easing::Hold),
            (3.0, 20.0, Easing::Smooth),
            (4.0, 0.0, Easing::Smooth),
        ]);
        for (time, value) in [
            (0.0, 0.0),
            (1.25, 2.5),
            (2.0, 10.0),
            (2.9, 10.0),
            (3.0, 20.0),
            (3.5, 10.0),
            (9.0, 0.0),
        ] {
            assert!((track.at(time).x - value).abs() < 1e-4, "{time}");
        }
        // Slow at first, unlike a linear change.
        assert!(track.at(3.1).x > 19.0);
    }

    #[test]
    fn a_smooth_line_flows_through_keys_but_never_beyond() {
        let track = track(&[
            (0.0, 0.0, Easing::Smooth),
            (1.0, 1.0, Easing::Smooth),
            (2.0, 3.0, Easing::Smooth),
            (2.2, 3.1, Easing::Smooth),
            (3.0, 0.5, Easing::Smooth),
        ]);
        let at = |time: f32| track.at(time).x;
        let [before, after] = [at(1.0) - at(0.99), at(1.01) - at(1.0)];
        assert!(before > 0.005 && (before - after).abs() < 0.002);
        let mut last = 0.0;
        for step in 0..=220 {
            let value = at(step as f32 / 100.0);
            assert!(value >= last - 1e-5 && value <= 3.1);
            last = value;
        }
    }

    #[test]
    fn a_key_at_the_same_time_is_changed() {
        let mut track = track(&[(1.0, 0.0, Easing::Hold)]);
        track.set(1.0, Vec3::ONE);
        track.set(0.5, Vec3::ZERO);
        track.set(2.0, Vec3::ZERO);
        let times: Vec<_> = track.keys.iter().map(|key| key.time).collect();
        assert_eq!(times, [0.5, 1.0, 2.0]);
        assert_eq!(track.keys[1].value, Vec3::ONE);
        assert_eq!(track.keys[2].easing, Easing::Hold);
    }

    #[test]
    fn a_clip_repeats_or_stops() {
        let mut clip = Clip::default();
        assert_eq!(clip.local(2.0), 2.0);
        assert_eq!(clip.local(2.5), 0.5);
        clip.repeats = false;
        assert_eq!(clip.local(2.5), 2.0);
    }

    #[test]
    fn steps_are_the_same_number_from_both_sides() {
        for step in 0..1000 {
            let time = snapped_time(step as f32 * STEP);
            assert_eq!(time, snapped_time(time + 0.4 * STEP));
            assert_eq!(time, snapped_time(time - 0.4 * STEP));
        }
    }

    #[test]
    fn angles_stay_close_to_the_last_ones() {
        let object = |rotation| Object {
            rotation,
            ..Object::default()
        };
        for (rotation, near) in [
            (vec3(0.0, -170.0, 0.0), vec3(0.0, 175.0, 0.0)),
            (vec3(80.0, 180.0, 180.0), vec3(95.0, 0.0, 0.0)),
            (vec3(10.0, 20.0, 30.0), vec3(700.0, 20.0, -400.0)),
        ] {
            let angles = nearest_angles(rotation, near);
            assert!((angles - near).abs().max_element() < 100.0, "{angles}");
            let [a, b] = [rotation, angles].map(|rotation| object(rotation).turn());
            assert!(a.angle_between(b) < 1e-2, "{angles}");
        }
        assert_eq!(
            nearest_angles(vec3(0.0, -170.0, 0.0), vec3(0.0, 175.0, 0.0)).y,
            190.0
        );
    }
}
