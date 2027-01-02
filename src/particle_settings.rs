//! What can be set for smoke, fire, sparks, rain and the like. particles.rs draws them.

use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

/// The limits of the numbers. The inspector and the AI tools have the same.
pub const BURST: [f32; 2] = [1.0, 50_000.0];
pub const SECONDS: [f32; 2] = [0.0, 600.0];
pub const EVERY: [f32; 2] = [0.05, 600.0];
pub const LIFETIME: [f32; 2] = [0.1, 10.0];
pub const SIZE: [f32; 2] = [0.05, 20.0];
pub const PART: [f32; 2] = [0.0, 1.0];
pub const WEIGHT: [f32; 2] = [-2.0, 4.0];
pub const DRAG: [f32; 2] = [0.0, 20.0];
pub const SWIRL: [f32; 2] = [0.0, 5.0];
pub const TRAIL: [f32; 2] = [0.0, 2.0];
pub const LIGHT: [f32; 2] = [0.0, 1000.0];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Smoke,
    Dust,
    Sparks,
    Fire,
    Rain,
    Snow,
}

impl Kind {
    /// If they fill their box, instead of coming out of it.
    pub fn fills(self) -> bool {
        matches!(self, Self::Dust | Self::Rain | Self::Snow)
    }

    pub fn falls(self) -> bool {
        matches!(self, Self::Rain | Self::Snow)
    }
}

/// When particles come.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Timing {
    /// All the time.
    Steady,
    /// All at once, one time.
    Once,
    /// All at once, again and again.
    Repeat,
    /// All at once, whenever a script says so.
    Script,
}

/// What they do where they meet something.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnHit {
    /// They go through it.
    Pass,
    Bounce,
    Stay,
    Vanish,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ParticleSettings {
    pub timing: Timing,
    /// How many come at once, unless they come all the time.
    pub burst: f32,
    /// How many seconds are between two bursts.
    pub every: f32,
    /// When the first come, in seconds.
    pub start: f32,
    /// How many times as long as usual they last.
    pub lifetime: f32,
    /// How many times as large as usual they are.
    pub size: f32,
    /// 0: straight up, 1: to all sides.
    pub spread: f32,
    /// How much they are pulled down. 1 is like a stone, and less than 0 goes up.
    pub weight: f32,
    /// How quickly air slows them down, and the wind takes them along.
    pub drag: f32,
    /// How far air whirls them around, in meters.
    pub swirl: f32,
    pub on_hit: OnHit,
    /// How much of their speed they keep when they bounce.
    pub bounce: f32,
    /// How long the line behind them is, in seconds.
    pub trail: f32,
    /// How bright the light is that they throw on what is around them, as the power of a lamp.
    pub light: f32,
    /// The color that they have in the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_color: Option<[f32; 3]>,
    /// They are around the camera, wherever that is, instead of in their box.
    pub around_camera: bool,
}

impl Default for ParticleSettings {
    fn default() -> Self {
        Self {
            timing: Timing::Steady,
            burst: 200.0,
            every: 2.0,
            start: 0.0,
            lifetime: 1.0,
            size: 1.0,
            spread: 0.3,
            weight: 0.0,
            drag: 0.8,
            swirl: 0.0,
            on_hit: OnHit::Pass,
            bounce: 0.4,
            trail: 0.0,
            light: 0.0,
            end_color: None,
            around_camera: false,
        }
    }
}

impl ParticleSettings {
    /// What those from before there were settings have.
    pub fn plain(kind: Kind) -> Self {
        let usual = Self::default();
        match kind {
            Kind::Sparks => Self {
                weight: 1.0,
                drag: 0.5,
                ..usual
            },
            _ => usual,
        }
    }

    /// What a new object has.
    pub fn new(kind: Kind) -> Self {
        let plain = Self::plain(kind);
        match kind {
            Kind::Smoke => Self {
                swirl: 0.4,
                ..plain
            },
            Kind::Dust => plain,
            Kind::Sparks => Self {
                on_hit: OnHit::Bounce,
                light: 0.5,
                ..plain
            },
            Kind::Fire => Self {
                spread: 0.1,
                drag: 1.5,
                swirl: 0.15,
                light: 30.0,
                ..plain
            },
            // Rain falls at about 8 meters a second, and snow at about 1.
            Kind::Rain => Self {
                weight: 1.0,
                drag: 1.2,
                on_hit: OnHit::Vanish,
                around_camera: true,
                ..plain
            },
            Kind::Snow => Self {
                weight: 1.0,
                drag: 9.0,
                swirl: 0.3,
                on_hit: OnHit::Stay,
                around_camera: true,
                ..plain
            },
        }
    }

    /// Says what is wrong with it, if it can't be used.
    pub fn check(&self) -> Result<(), String> {
        let color = self.end_color.unwrap_or_default();
        let numbers = [
            (self.burst, BURST),
            (self.every, EVERY),
            (self.start, SECONDS),
            (self.lifetime, LIFETIME),
            (self.size, SIZE),
            (self.spread, PART),
            (self.weight, WEIGHT),
            (self.drag, DRAG),
            (self.swirl, SWIRL),
            (self.bounce, PART),
            (self.trail, TRAIL),
            (self.light, LIGHT),
        ];
        let colors = color.map(|part| (part, [0.0, 1.0]));
        let is_right = (numbers.iter().chain(&colors))
            .all(|(value, [low, high])| (low..=high).contains(&value));
        match is_right {
            true => Ok(()),
            false => Err("has particles with a number that is too large or too small".into()),
        }
    }
}

/// What scripts said about the particles of one object.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Said {
    /// When it came into the game, from which everything else is counted.
    pub began: f64,
    /// Since when no new ones come.
    pub stopped: Option<f64>,
    /// The moments when they asked for a burst, and how many of those nobody knows any more.
    pub calls: Vec<f64>,
    pub forgotten: usize,
}

impl Said {
    /// How many bursts stay known. Older ones are long over.
    const MOST: usize = 256;

    pub fn burst(&mut self, time: f64) {
        if self.calls.len() >= 2 * Self::MOST {
            self.calls.drain(..Self::MOST);
            self.forgotten += Self::MOST;
        }
        self.calls.push(time);
    }
}

/// The running game and the scene share it.
pub type SharedSaid = Arc<RwLock<Said>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_usual_can_be_used_and_saved() {
        use Kind::*;
        for kind in [Smoke, Dust, Sparks, Fire, Rain, Snow] {
            for settings in [ParticleSettings::plain(kind), ParticleSettings::new(kind)] {
                settings.check().unwrap();
                let text = serde_json::to_string(&settings).unwrap();
                assert_eq!(settings, serde_json::from_str(&text).unwrap());
            }
        }
        let wrong = ParticleSettings {
            lifetime: f32::NAN,
            ..Default::default()
        };
        assert!(wrong.check().is_err());
    }
}
