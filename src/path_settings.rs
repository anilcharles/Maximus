//! How a path-traced picture is made. The names and what they do follow Cycles, the path tracer
//! of Blender: https://docs.blender.org/manual/en/latest/render/cycles/render_settings/

use std::ops::RangeInclusive;

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PathSettings {
    /// How many paths of light are followed for each pixel.
    pub samples: u32,
    /// A pixel that is less noisy than this gets no more samples. 0 gives every pixel all of them.
    pub noise_threshold: f32,
    /// Hides noise until there are enough samples. The pictures to compare with never use it.
    pub denoise: bool,
    /// Removes noise from a static picture with Open Image Denoise, also when it is done.
    pub denoise_static: bool,
    /// Chooses another pattern of noise.
    pub seed: u32,
    /// How often light may bounce, in all and off each kind of surface.
    pub bounces: u32,
    pub diffuse: u32,
    pub glossy: u32,
    /// Matte surfaces show light that arrives by way of a reflection.
    pub caustics: bool,
    /// How much reflections are blurred that are only seen by way of a matte surface.
    pub filter: f32,
    /// The most light that one path may add, before and after it bounced. 0 is no limit.
    pub direct_limit: f32,
    pub indirect_limit: f32,
}

/// Draws the picture that the techniques are compared with. Nothing is left out to save time.
impl Default for PathSettings {
    fn default() -> Self {
        Self {
            samples: 1024,
            noise_threshold: 0.0,
            denoise: true,
            denoise_static: true,
            seed: 0,
            bounces: 8,
            diffuse: 8,
            glossy: 8,
            caustics: true,
            filter: 0.0,
            direct_limit: 0.0,
            indirect_limit: 0.0,
        }
    }
}

/// The value of an option, and what it may be.
pub enum Value<'a> {
    Whole(&'a mut u32, RangeInclusive<u32>),
    Number(&'a mut f32, RangeInclusive<f32>),
    Switch(&'a mut bool),
}

/// How an option is explained to people.
pub struct PathOption {
    pub group: &'static str,
    /// Short enough for the Render tab.
    pub name: &'static str,
    pub about: &'static str,
    pub more: &'static str,
    pub value: fn(&mut PathSettings) -> Value<'_>,
}

pub const GROUPS: [&str; 3] = ["Sampling", "Light Paths", "Clamping"];

pub const DENOISE: &str = "Denoise";
pub const DENOISE_STATIC: &str = "Denoise Static";

/// Every option, in the order it is shown.
pub const OPTIONS: [PathOption; 12] = [
    PathOption {
        group: GROUPS[0],
        name: "Samples",
        about: "Paths of light for each pixel. More give less noise.",
        more: "The picture is done after this many. Twice as many take twice as long.",
        value: |paths| Value::Whole(&mut paths.samples, 1..=16384),
    },
    PathOption {
        group: GROUPS[0],
        name: "Noise Threshold",
        about: "Clean pixels get no more samples. 0 is off.",
        more: "The time goes to the noisy ones. Lower is cleaner and slower, and 0.01 is a good \
               start. Samples stays the most that a pixel gets.",
        value: |paths| Value::Number(&mut paths.noise_threshold, 0.0..=1.0),
    },
    PathOption {
        group: GROUPS[0],
        name: DENOISE,
        about: "Hides noise in Path Traced, also while things move.",
        more: "Fast movement gets a little soft or leaves a short trail. It fades out as samples \
               come in.",
        value: |paths| Value::Switch(&mut paths.denoise),
    },
    PathOption {
        group: GROUPS[0],
        name: DENOISE_STATIC,
        about: "Removes noise from Static, with Open Image Denoise.",
        more: "The picture looks clean after a few samples, but fine details can get lost. Turn \
               it off for the exact picture.",
        value: |paths| Value::Switch(&mut paths.denoise_static),
    },
    PathOption {
        group: GROUPS[0],
        name: "Seed",
        about: "Chooses another pattern of noise.",
        more: "The same number always gives the same picture.",
        value: |paths| Value::Whole(&mut paths.seed, 0..=9999),
    },
    PathOption {
        group: GROUPS[1],
        name: "Bounces",
        about: "How often light may bounce, in all.",
        more: "0 is only direct light. Fewer are faster, but rooms get darker.",
        value: |paths| Value::Whole(&mut paths.bounces, 0..=32),
    },
    PathOption {
        group: GROUPS[1],
        name: "Diffuse",
        about: "How often light may bounce off matte surfaces.",
        more: "Never more than Bounces allows.",
        value: |paths| Value::Whole(&mut paths.diffuse, 0..=32),
    },
    PathOption {
        group: GROUPS[1],
        name: "Glossy",
        about: "How often light may be reflected by shiny surfaces.",
        more: "Never more than Bounces allows. With 0, mirrors only show lights, what glows and the sky.",
        value: |paths| Value::Whole(&mut paths.glossy, 0..=32),
    },
    PathOption {
        group: GROUPS[1],
        name: "Caustics",
        about: "Bright patterns where shiny things reflect light onto matte ones.",
        more: "They cause a lot of noise. Without them the picture is a little too dark.",
        value: |paths| Value::Switch(&mut paths.caustics),
    },
    PathOption {
        group: GROUPS[1],
        name: "Filter",
        about: "Blurs reflections that are only seen by way of a matte surface.",
        more: "Less noise from caustics, but less exact. 0 is off, and 1 is a good start. Cycles \
               calls it Filter Glossy.",
        value: |paths| Value::Number(&mut paths.filter, 0.0..=10.0),
    },
    PathOption {
        group: GROUPS[2],
        name: "Direct",
        about: "The most direct light that one sample may add. 0 is no limit.",
        more: "Removes bright dots. A low limit makes the picture darker.",
        value: |paths| Value::Number(&mut paths.direct_limit, 0.0..=100.0),
    },
    PathOption {
        group: GROUPS[2],
        name: "Indirect",
        about: "The most light that one sample may add after a bounce. 0 is no limit.",
        more: "Removes bright dots. 10 is a good start, and lower makes the picture darker.",
        value: |paths| Value::Number(&mut paths.indirect_limit, 0.0..=100.0),
    },
];

impl PathOption {
    pub fn is_changed(&self, paths: PathSettings) -> bool {
        let mut usual = paths;
        self.put_back(&mut usual);
        usual != paths
    }

    /// Goes back to the usual value.
    pub fn put_back(&self, paths: &mut PathSettings) {
        let mut usual = PathSettings::default();
        match ((self.value)(paths), (self.value)(&mut usual)) {
            (Value::Whole(value, _), Value::Whole(usual, _)) => *value = *usual,
            (Value::Number(value, _), Value::Number(usual, _)) => *value = *usual,
            (Value::Switch(value), Value::Switch(usual)) => *value = *usual,
            _ => unreachable!("an option always has the same kind of value"),
        }
    }
}

/// What the shader needs to know. Must match `Paths` in path_trace.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct PathUniform {
    seed: u32,
    bounces: u32,
    diffuse: u32,
    glossy: u32,
    caustics: u32,
    filter: f32,
    direct_limit: f32,
    indirect_limit: f32,
    noise_threshold: f32,
    minimum_samples: u32,
    padding: [u32; 2],
}

impl PathSettings {
    /// The same picture, whatever the number of samples, and with or without a denoiser.
    pub fn looks_like(self, other: Self) -> bool {
        let (samples, denoise, denoise_static) = (self.samples, self.denoise, self.denoise_static);
        self == Self {
            samples,
            denoise,
            denoise_static,
            ..other
        }
    }

    /// Without values that nothing can draw. They come from a file that anyone may edit.
    pub fn checked(mut self) -> Self {
        for option in &OPTIONS {
            match (option.value)(&mut self) {
                Value::Whole(value, limits) => {
                    *value = (*value).clamp(*limits.start(), *limits.end());
                }
                Value::Number(value, limits) => {
                    *value = value.clamp(*limits.start(), *limits.end());
                }
                Value::Switch(_) => {}
            }
        }
        self
    }

    /// How many samples every pixel gets before it may count as clean. With only a few, a pixel
    /// that rarely finds a small light would look free of noise. As many as Cycles takes.
    pub fn minimum_samples(self) -> u32 {
        (16.0 / self.noise_threshold.powf(0.3)).ceil() as u32
    }

    /// What the random numbers of a sample start from. Must match path_trace.wgsl.
    pub fn seed_of(self, sample: u32) -> u32 {
        sample ^ self.seed.wrapping_mul(0x9e37_79b9)
    }

    pub fn uniform(self) -> PathUniform {
        PathUniform {
            seed: self.seed,
            bounces: self.bounces,
            diffuse: self.diffuse,
            glossy: self.glossy,
            caustics: self.caustics.into(),
            filter: self.filter,
            direct_limit: self.direct_limit,
            indirect_limit: self.indirect_limit,
            noise_threshold: self.noise_threshold,
            minimum_samples: self.minimum_samples(),
            padding: [0; 2],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_that_cannot_be_drawn_are_corrected() {
        let usual = PathSettings::default();
        assert_eq!(usual.checked(), usual);
        let wrong = PathSettings {
            samples: 0,
            bounces: 1_000_000,
            filter: -1.0,
            ..usual
        };
        let right = PathSettings {
            samples: 1,
            bounces: 32,
            ..usual
        };
        assert_eq!(wrong.checked(), right);
    }

    #[test]
    fn only_more_samples_keep_the_picture() {
        let usual = PathSettings::default();
        let more = PathSettings {
            samples: 4096,
            ..usual
        };
        let other = PathSettings { seed: 1, ..usual };
        assert!(more.looks_like(usual) && !other.looks_like(usual));
    }

    #[test]
    fn every_option_is_in_a_group() {
        for option in &OPTIONS {
            assert!(GROUPS.contains(&option.group), "{}", option.name);
            assert!(!option.is_changed(PathSettings::default()));
        }
    }
}
