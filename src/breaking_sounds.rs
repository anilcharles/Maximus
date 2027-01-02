//! What is heard when something breaks, falls or explodes. These sounds are computed instead of read from files,
//! so every scene has them.

use std::{
    f32::consts::TAU,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

use glam::Vec3;
use kira::{
    Frame,
    sound::static_sound::{StaticSoundData, StaticSoundSettings},
};

use crate::{
    fracture::Substance,
    random::Random,
    sounds::{Attenuation, SoundAsset},
};

const RATE: u32 = 44_100;
/// Each has a few versions, so that no two breaks sound the same.
const VERSIONS: u32 = 3;
/// The numbers from here on belong to no sound of a project.
const FIRST: u32 = u32::MAX - 64;
/// In front of their names, where others have a file.
const FOLDER: &str = "sounds of Maximus";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Explosion,
    Breaks(Substance),
    /// Something heavy hits the ground.
    Lands,
    /// A building comes down.
    Rumbles,
}

impl Kind {
    const ALL: [Self; 8] = [
        Self::Explosion,
        Self::Breaks(Substance::Concrete),
        Self::Breaks(Substance::Brick),
        Self::Breaks(Substance::Stone),
        Self::Breaks(Substance::Wood),
        Self::Breaks(Substance::Glass),
        Self::Lands,
        Self::Rumbles,
    ];

    fn name(self) -> String {
        match self {
            Self::Explosion => "Explosion".into(),
            Self::Breaks(substance) => format!("{} breaks", substance.name()),
            Self::Lands => "Debris lands".into(),
            Self::Rumbles => "A building collapses".into(),
        }
    }

    /// How far it is heard, in meters.
    fn far(self) -> f32 {
        match self {
            Self::Explosion | Self::Rumbles => 250.0,
            Self::Lands => 90.0,
            Self::Breaks(_) => 60.0,
        }
    }

    /// The number of its sound, for one of its versions.
    pub fn sound(self, version: u32) -> u32 {
        let place = Self::ALL.iter().position(|kind| *kind == self).unwrap_or(0) as u32;
        FIRST + place * VERSIONS + version % VERSIONS
    }
}

/// Something that is heard.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Noise {
    /// Which one it is since the start of the game.
    pub number: u32,
    pub kind: Kind,
    pub at: Vec3,
    /// From 0 to 1.
    pub loud: f32,
    pub pitch: f32,
}

static SOUNDS: LazyLock<Vec<(Arc<SoundAsset>, Arc<Attenuation>)>> = LazyLock::new(|| {
    let all = Kind::ALL.iter().flat_map(|kind| {
        (0..VERSIONS).map(|version| {
            let file = PathBuf::from(FOLDER).join(kind.sound(version).to_string());
            let mut asset = SoundAsset::of_file(kind.name(), file, None);
            asset.id = kind.sound(version);
            let attenuation = Attenuation {
                size: [kind.far() * 0.03; 3],
                falloff: kind.far(),
                ..Attenuation::default()
            };
            (Arc::new(asset), Arc::new(attenuation))
        })
    });
    all.collect()
});

/// The sound with a number, if it is one of these.
pub fn sound(id: u32) -> Option<&'static Arc<SoundAsset>> {
    let place = id.checked_sub(FIRST)?;
    SOUNDS.get(place as usize).map(|(sound, _)| sound)
}

/// How it gets quieter with the distance.
pub fn attenuation(id: u32) -> Option<&'static Arc<Attenuation>> {
    let place = id.checked_sub(FIRST)?;
    SOUNDS.get(place as usize).map(|(_, known)| known)
}

/// What is in such a "file". Nothing if it is a real one.
pub fn computed(file: &Path) -> Option<StaticSoundData> {
    let name = file.strip_prefix(FOLDER).ok()?.to_str()?;
    let place = name.parse::<u32>().ok()?.checked_sub(FIRST)?;
    let kind = *Kind::ALL.get((place / VERSIONS) as usize)?;
    let frames = made(kind, u64::from(place));
    let frames = frames.into_iter().map(Frame::from_mono);
    Some(StaticSoundData {
        sample_rate: RATE,
        frames: frames.collect(),
        settings: StaticSoundSettings::new(),
        slice: None,
    })
}

/// Sounds on top of each other.
struct Mix {
    random: Random,
    all: Vec<f32>,
}

impl Mix {
    fn new(seed: u64, seconds: f32) -> Self {
        Self {
            random: Random::new(seed + 1),
            all: vec![0.0; (seconds * RATE as f32) as usize],
        }
    }

    /// Noise between two tones, in hertz, that starts at once and dies away in about this many seconds.
    fn noise(&mut self, start: f32, lasts: f32, tones: [f32; 2], loud: f32) {
        let part = |tone: f32| 1.0 - (-TAU * tone / RATE as f32).exp();
        let (high, low) = (part(tones[1]), part(tones[0]));
        // What a filter takes away of the noise, so that dull and bright ones are as loud.
        let gain = loud / (high / (2.0 - high)).sqrt();
        let (mut one, mut two, mut deep) = (0.0, 0.0, 0.0);
        let first = (start * RATE as f32) as usize;
        let count = (lasts * 5.0 * RATE as f32) as usize;
        for (place, out) in self.all.iter_mut().skip(first).take(count).enumerate() {
            let time = place as f32 / RATE as f32;
            one += (self.random.between(-1.0, 1.0) - one) * high;
            two += (one - two) * high;
            deep += (two - deep) * low;
            let swell = (time / 0.002).min(1.0);
            *out += (two - deep) * gain * swell * (-time / lasts).exp();
        }
    }

    /// A tone that goes from one pitch to another, in hertz.
    fn tone(&mut self, start: f32, lasts: f32, pitches: [f32; 2], loud: f32) {
        let first = (start * RATE as f32) as usize;
        let count = (lasts * 5.0 * RATE as f32) as usize;
        let mut turn = self.random.unit() * 0.1;
        for (place, out) in self.all.iter_mut().skip(first).take(count).enumerate() {
            let time = place as f32 / RATE as f32;
            let left = (-time / lasts).exp();
            turn += (pitches[1] + (pitches[0] - pitches[1]) * left) / RATE as f32;
            *out += (turn * TAU).sin() * loud * left * (time / 0.002).min(1.0);
        }
    }

    /// Crumbs and splinters that fall one after the other, fewer and fewer.
    fn crumbs(&mut self, count: usize, until: f32, lasts: f32, tones: [f32; 2], loud: f32) {
        for _ in 0..count {
            let start = self.random.unit().powi(2) * until;
            let high = self.random.between(0.6, 1.5);
            let quiet = self.random.unit().powi(2) * (1.0 - 0.6 * start / until);
            self.noise(
                start,
                lasts * high,
                tones.map(|tone| tone * high),
                loud * quiet,
            );
        }
    }
}

/// One channel, with its loudest moment at 0.9.
fn made(kind: Kind, seed: u64) -> Vec<f32> {
    let mut mix;
    match kind {
        Kind::Explosion => {
            mix = Mix::new(seed, 3.5);
            mix.noise(0.0, 0.05, [300.0, 7000.0], 0.8);
            mix.noise(0.0, 0.3, [40.0, 900.0], 1.2);
            mix.noise(0.03, 0.8, [25.0, 220.0], 1.2);
            mix.tone(0.0, 0.35, [95.0, 32.0], 1.1);
            mix.crumbs(30, 1.6, 0.03, [500.0, 3500.0], 0.25);
        }
        Kind::Breaks(Substance::Concrete) => {
            mix = Mix::new(seed, 1.6);
            mix.noise(0.0, 0.02, [400.0, 5000.0], 0.9);
            mix.noise(0.0, 0.12, [60.0, 700.0], 1.0);
            mix.tone(0.0, 0.07, [110.0, 55.0], 0.7);
            mix.crumbs(24, 0.9, 0.025, [250.0, 2200.0], 0.5);
        }
        Kind::Breaks(Substance::Stone) => {
            mix = Mix::new(seed, 1.5);
            mix.noise(0.0, 0.012, [900.0, 8000.0], 1.0);
            mix.noise(0.0, 0.1, [80.0, 900.0], 0.8);
            mix.crumbs(14, 0.8, 0.02, [600.0, 3500.0], 0.6);
        }
        Kind::Breaks(Substance::Brick) => {
            mix = Mix::new(seed, 1.5);
            mix.noise(0.0, 0.05, [200.0, 2500.0], 0.8);
            mix.crumbs(34, 1.0, 0.016, [700.0, 3800.0], 0.8);
        }
        Kind::Breaks(Substance::Wood) => {
            mix = Mix::new(seed, 1.0);
            mix.noise(0.0, 0.01, [900.0, 7000.0], 1.0);
            for _ in 0..7 {
                let (start, pitch) = (mix.random.unit() * 0.16, mix.random.between(180.0, 900.0));
                mix.tone(start, 0.03, [pitch * 1.1, pitch], 0.5);
                mix.noise(start, 0.008, [1200.0, 6000.0], 0.7);
            }
            mix.crumbs(8, 0.6, 0.012, [400.0, 2500.0], 0.4);
        }
        Kind::Breaks(Substance::Glass) => {
            mix = Mix::new(seed, 1.8);
            mix.noise(0.0, 0.05, [2500.0, 14_000.0], 0.9);
            for _ in 0..46 {
                let start = mix.random.unit().powi(2) * 1.1;
                let pitch = mix.random.between(2200.0, 8800.0);
                let loud = 0.22 * mix.random.unit() * (1.0 - 0.6 * start);
                mix.tone(start, 0.05, [pitch; 2], loud);
                mix.tone(start, 0.03, [pitch * 1.47; 2], loud * 0.6);
            }
            mix.crumbs(20, 1.1, 0.01, [4000.0, 12_000.0], 0.4);
        }
        Kind::Lands => {
            mix = Mix::new(seed, 1.6);
            mix.noise(0.0, 0.16, [30.0, 350.0], 1.2);
            mix.tone(0.0, 0.1, [80.0, 40.0], 0.9);
            mix.crumbs(18, 0.7, 0.03, [200.0, 1800.0], 0.4);
        }
        Kind::Rumbles => {
            mix = Mix::new(seed, 6.0);
            for _ in 0..26 {
                let start = mix.random.unit() * 3.2;
                let loud = 0.4 + 0.6 * (start / 3.2 * std::f32::consts::PI).sin();
                mix.noise(start, 0.45, [22.0, 260.0], loud);
            }
            mix.crumbs(90, 4.0, 0.05, [150.0, 2000.0], 0.7);
        }
    }
    let most = mix
        .all
        .iter()
        .fold(1e-6, |most: f32, one| most.max(one.abs()));
    let count = mix.all.len() as f32;
    let all = mix.all.iter().enumerate().map(|(place, one)| {
        // It may not stop in the middle of a wave.
        let left = ((1.0 - place as f32 / count) * 10.0).min(1.0);
        // Loud moments are rounded, as in the air and on film. That makes the rest louder.
        (one / most * 2.0).tanh() * 0.93 * left
    });
    all.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_is_heard_and_sounds_different() {
        let bright = |all: &[f32]| {
            let changes = all.windows(2).map(|two| (two[1] - two[0]).powi(2));
            let loud: f32 = all.iter().map(|one| one * one).sum();
            changes.sum::<f32>() / loud
        };
        let mut known = Vec::new();
        for kind in Kind::ALL {
            let id = kind.sound(1);
            let asset = sound(id).unwrap();
            assert_eq!(asset.id, id);
            assert!(attenuation(id).unwrap().falloff > 50.0);
            let frames: Vec<f32> = (computed(&asset.file).unwrap().frames.iter())
                .map(|frame| frame.left)
                .collect();
            let most = frames
                .iter()
                .fold(0.0, |most: f32, one| most.max(one.abs()));
            assert!(most > 0.7 && most < 1.0, "{kind:?} {most}");
            assert!(frames.iter().all(|one| one.is_finite()));
            assert!(frames[frames.len() - 1].abs() < 0.01);
            known.push((kind, bright(&frames)));
        }
        let of = |wanted| known.iter().find(|(kind, _)| *kind == wanted).unwrap().1;
        let (glass, concrete) = (Substance::Glass, Substance::Concrete);
        assert!(
            of(Kind::Breaks(glass)) > 5.0 * of(Kind::Breaks(concrete)),
            "{known:?}"
        );
        assert!(of(Kind::Rumbles) < of(Kind::Breaks(concrete)), "{known:?}");
        assert!(computed(Path::new("breaks.ogg")).is_none());
        assert!(sound(7).is_none() && sound(0).is_none());
    }
}
