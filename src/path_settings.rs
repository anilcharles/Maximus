//! How a path-traced picture is made. But for the method, the names and what they do follow Cycles,
//! the path tracer of Blender: https://docs.blender.org/manual/en/latest/render/cycles/render_settings/

use std::ops::RangeInclusive;

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

use crate::still_denoiser;

/// One of a few things that a person can choose from.
pub trait Choice {
    fn names(&self) -> &'static [&'static str];
    fn chosen(&self) -> usize;
    fn choose(&mut self, index: usize);
}

macro_rules! choice {
    ($(#[$about:meta])* $name:ident { $($(#[$more:meta])* $item:ident = $shown:literal,)* }) => {
        $(#[$about])*
        #[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($(#[$more])* $item,)*
        }

        impl Choice for $name {
            fn names(&self) -> &'static [&'static str] {
                &[$($shown),*]
            }

            fn chosen(&self) -> usize {
                *self as usize
            }

            fn choose(&mut self, index: usize) {
                *self = [$(Self::$item),*][index];
            }
        }
    };
}

choice! {
    /// What follows the light. Cycles calls it the same.
    Device {
        /// The graphics card.
        Gpu = "GPU Compute",
        /// The processor: see processor.rs.
        Cpu = "CPU",
    }
}

choice! {
    /// How light is followed. path_methods.rs has more about each.
    Method {
        /// Every path finds its own way, as in Cycles.
        #[serde(alias = "path_tracing")]
        BruteForce = "Brute Force",
        /// Pixels share the light they find.
        Restir = "ReSTIR GI",
        /// Paths stop where the light is known.
        LightCache = "Light Cache",
    }
}

/// How a method is explained to people. The website has more: site/src/pages/docs.astro.
pub struct Help {
    pub does: &'static str,
    pub expect: &'static str,
    pub good_for: &'static str,
    pub page: &'static str,
}

impl Method {
    pub fn help(self) -> Help {
        match self {
            Self::BruteForce => Help {
                does: "Follows every path of light on its own, as Cycles in Blender does.",
                expect: "The most exact picture. It starts noisy, and four times the samples halve \
                         the noise.",
                good_for: "final pictures, and to check the other methods.",
                page: "https://anilcharles.github.io/Maximus/docs/#brute-force",
            },
            Self::Restir => Help {
                does: "Pixels share the bounced light they find with their neighbors and with the \
                       next sample.",
                expect: "Less noise after a few samples, mostly indoors and at night. Corners can be \
                         too dark until 40 samples. It takes more graphics memory, and gains nothing \
                         while things move with Denoise on.",
                good_for: "judging the light of a scene early, while nothing moves.",
                page: "https://anilcharles.github.io/Maximus/docs/#restir-gi",
            },
            Self::LightCache => Help {
                does: "Remembers how bright places are, and ends paths where that is known.",
                expect: "Often faster and calmer indoors, and much the same outdoors. Light is only \
                         about right near edges and thin walls, and can take a moment to follow a \
                         change.",
                good_for: "working on rooms.",
                page: "https://anilcharles.github.io/Maximus/docs/#light-cache",
            },
        }
    }
}

choice! {
    /// How carefully Open Image Denoise works.
    Quality {
        High = "High",
        Balanced = "Balanced",
        Fast = "Fast",
    }
}

choice! {
    /// What Open Image Denoise knows besides the light, to keep details.
    Guides {
        None = "None",
        Albedo = "Albedo",
        AlbedoAndNormal = "Albedo and Normal",
    }
}

choice! {
    /// What happens to the noise in the guides themselves.
    Prefilter {
        /// They are taken as they are.
        None = "None",
        /// They are cleaned together with the light.
        Fast = "Fast",
        /// They are cleaned first.
        Accurate = "Accurate",
    }
}

/// How Open Image Denoise cleans up a picture.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CleanUp {
    pub quality: Quality,
    pub guides: Guides,
    pub prefilter: Prefilter,
    pub strength: f32,
    pub on_gpu: bool,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PathSettings {
    pub device: Device,
    pub method: Method,
    /// How many paths of light are followed for each pixel.
    pub samples: u32,
    /// A pixel that is less noisy than this gets no more samples. 0 gives every pixel all of them.
    pub noise_threshold: f32,
    /// Hides noise until there are enough samples. The pictures to compare with never use it.
    pub denoise: bool,
    /// Removes noise with Open Image Denoise while nothing plays or moves, also when the picture is
    /// done.
    pub denoise_static: bool,
    /// How many frames `denoise` mixes while something moves.
    pub denoise_history: u32,
    /// How many samples there have to be before Open Image Denoise starts.
    pub denoise_start: u32,
    pub denoise_quality: Quality,
    pub denoise_guides: Guides,
    pub denoise_prefilter: Prefilter,
    /// How much of the clean picture is shown, from 0 to 1. The rest is the exact one.
    pub denoise_strength: f32,
    pub denoise_on_gpu: bool,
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
            device: Device::Gpu,
            method: Method::BruteForce,
            samples: 1024,
            noise_threshold: 0.0,
            denoise: true,
            denoise_static: true,
            denoise_history: 8,
            denoise_start: 4,
            denoise_quality: Quality::High,
            denoise_guides: Guides::AlbedoAndNormal,
            denoise_prefilter: Prefilter::Fast,
            denoise_strength: 1.0,
            denoise_on_gpu: true,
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
    Choice(&'a mut dyn Choice),
}

/// How an option is explained to people.
pub struct PathOption {
    pub group: &'static str,
    /// Short enough for the Render tab.
    pub name: &'static str,
    pub about: &'static str,
    pub more: &'static str,
    pub value: fn(&mut PathSettings) -> Value<'_>,
    /// False if it does nothing because of the others.
    pub used: fn(PathSettings) -> bool,
}

pub const GROUPS: [&str; 4] = ["Sampling", "Denoising", "Light Paths", "Clamping"];

pub const DEVICE: &str = "Device";
pub const METHOD: &str = "Method";
pub const CLEAN_UP: &str = "Clean Up";

fn cleans_up(paths: PathSettings) -> bool {
    paths.denoise_static && still_denoiser::library().is_some()
}

/// Every option, in the order it is shown.
pub const OPTIONS: [PathOption; 21] = [
    PathOption {
        group: GROUPS[0],
        name: DEVICE,
        about: "What follows the light: the graphics card or the processor.",
        more: "The picture is the same. GPU Compute is much faster on most computers. CPU leaves the graphics card free for other work, except for Clean Up while Use GPU is on, and works without one that can trace rays.",
        value: |paths| Value::Choice(&mut paths.device),
        used: |_| true,
    },
    PathOption {
        group: GROUPS[0],
        name: METHOD,
        about: "How light is followed.",
        more: "All of them aim for the same light. They differ in speed, in noise and in how exact they are. What the chosen one does is below it.",
        value: |paths| Value::Choice(&mut paths.method),
        used: |_| true,
    },
    PathOption {
        group: GROUPS[0],
        name: "Samples",
        about: "Paths of light for each pixel. More give less noise.",
        more: "The picture is done after this many. Twice as many take twice as long.",
        value: |paths| Value::Whole(&mut paths.samples, 1..=16384),
        used: |_| true,
    },
    PathOption {
        group: GROUPS[0],
        name: "Noise Threshold",
        about: "Clean pixels get no more samples. 0 is off.",
        more: "The time goes to the noisy ones. Lower is cleaner and slower, and 0.01 is a good \
               start. Samples stays the most that a pixel gets.",
        value: |paths| Value::Number(&mut paths.noise_threshold, 0.0..=1.0),
        used: |paths| paths.method != Method::Restir,
    },
    PathOption {
        group: GROUPS[0],
        name: "Seed",
        about: "Chooses another pattern of noise.",
        more: "With Brute Force, the same number always gives the same picture.",
        value: |paths| Value::Whole(&mut paths.seed, 0..=9999),
        used: |_| true,
    },
    PathOption {
        group: GROUPS[1],
        name: "Denoise",
        about: "Hides noise in Path Traced, also while things move.",
        more: "Fast movement gets a little soft or leaves a short trail. It fades out as samples \
               come in.",
        value: |paths| Value::Switch(&mut paths.denoise),
        used: |_| true,
    },
    PathOption {
        group: GROUPS[1],
        name: "History",
        about: "How many frames Denoise mixes while something moves.",
        more: "More are calmer, but leave longer trails. While only the camera moves, it is six times as many.",
        value: |paths| Value::Whole(&mut paths.denoise_history, 1..=32),
        used: |paths| paths.denoise,
    },
    PathOption {
        group: GROUPS[1],
        name: CLEAN_UP,
        about: "Removes the last noise while nothing moves, with Open Image Denoise.",
        more: "The picture looks clean after a few samples, but fine details can get lost. Turn \
               it off for the exact picture.",
        value: |paths| Value::Switch(&mut paths.denoise_static),
        used: |_| true,
    },
    PathOption {
        group: GROUPS[1],
        name: "Start",
        about: "Clean Up starts after this many samples.",
        more: "Then it runs again whenever they have doubled, and at the end. Later keeps the computer free for longer, and shows a better picture at first.",
        value: |paths| Value::Whole(&mut paths.denoise_start, 1..=1024),
        used: cleans_up,
    },
    PathOption {
        group: GROUPS[1],
        name: "Quality",
        about: "How carefully Clean Up works.",
        more: "High is for the final picture. Balanced and Fast take less time.",
        value: |paths| Value::Choice(&mut paths.denoise_quality),
        used: cleans_up,
    },
    PathOption {
        group: GROUPS[1],
        name: "Guides",
        about: "What Clean Up knows besides the light.",
        more: "The colors and directions of surfaces help to keep textures and edges sharp. They take three times the graphics memory for samples.",
        value: |paths| Value::Choice(&mut paths.denoise_guides),
        used: cleans_up,
    },
    PathOption {
        group: GROUPS[1],
        name: "Prefilter",
        about: "How Clean Up treats noise in the guides.",
        more: "Fast cleans everything at once. Accurate cleans them first, which takes longer and can blur leaves and grass. None takes them as they are, which can leave their noise in the picture.",
        value: |paths| Value::Choice(&mut paths.denoise_prefilter),
        used: |paths| cleans_up(paths) && paths.denoise_guides != Guides::None,
    },
    PathOption {
        group: GROUPS[1],
        name: "Strength",
        about: "How much of the cleaned picture is shown.",
        more: "1 is all of it, and 0 is the exact picture. In between, a little noise stays, and more of the fine details.",
        value: |paths| Value::Number(&mut paths.denoise_strength, 0.0..=1.0),
        used: cleans_up,
    },
    PathOption {
        group: GROUPS[1],
        name: "Use GPU",
        about: "Cleans up on the graphics card, if it can.",
        more: "Off uses the processor. That is slower, but leaves the graphics card free for the samples or other work.",
        value: |paths| Value::Switch(&mut paths.denoise_on_gpu),
        used: cleans_up,
    },
    PathOption {
        group: GROUPS[2],
        name: "Bounces",
        about: "How often light may bounce, in all.",
        more: "With Light Cache, known light may have bounced more often. 0 is only direct light. Fewer are faster, but rooms get darker.",
        value: |paths| Value::Whole(&mut paths.bounces, 0..=32),
        used: |_| true,
    },
    PathOption {
        group: GROUPS[2],
        name: "Diffuse",
        about: "How often light may bounce off matte surfaces.",
        more: "Never more than Bounces allows.",
        value: |paths| Value::Whole(&mut paths.diffuse, 0..=32),
        used: |_| true,
    },
    PathOption {
        group: GROUPS[2],
        name: "Glossy",
        about: "How often light may be reflected by shiny surfaces.",
        more: "Never more than Bounces allows. With 0, mirrors only show lights, what glows and the sky.",
        value: |paths| Value::Whole(&mut paths.glossy, 0..=32),
        used: |_| true,
    },
    PathOption {
        group: GROUPS[2],
        name: "Caustics",
        about: "Bright patterns where shiny things and glass reflect light onto matte ones.",
        more: "They cause a lot of noise. Without them the picture is a little too dark.",
        value: |paths| Value::Switch(&mut paths.caustics),
        used: |_| true,
    },
    PathOption {
        group: GROUPS[2],
        name: "Filter",
        about: "Blurs reflections that are only seen by way of a matte surface.",
        more: "Less noise from caustics, but less exact. 0 is off, and 1 is a good start. Cycles \
               calls it Filter Glossy.",
        value: |paths| Value::Number(&mut paths.filter, 0.0..=10.0),
        used: |_| true,
    },
    PathOption {
        group: GROUPS[3],
        name: "Direct",
        about: "The most direct light that one sample may add. 0 is no limit.",
        more: "Removes bright dots. A low limit makes the picture darker.",
        value: |paths| Value::Number(&mut paths.direct_limit, 0.0..=100.0),
        used: |_| true,
    },
    PathOption {
        group: GROUPS[3],
        name: "Indirect",
        about: "The most light that one sample may add after a bounce. 0 is no limit.",
        more: "Removes bright dots. 10 is a good start, and lower makes the picture darker.",
        value: |paths| Value::Number(&mut paths.indirect_limit, 0.0..=100.0),
        used: |_| true,
    },
];

/// Shown where path tracing would be.
pub const NEEDED: &str = if cfg!(target_os = "linux") {
    "Path tracing needs a graphics card with ray queries and timers, or lavapipe to use the \
     processor. Many systems have it in the package mesa-vulkan-drivers."
} else if cfg!(windows) {
    "Path tracing needs a graphics card with ray queries and timers, and without Vulkan also the \
     folder cpu-renderer that comes with Maximus. With it, a newer Windows can also use the \
     processor."
} else {
    "Path tracing needs a graphics card with ray queries and timers, or lavapipe to use the \
     processor. Releases of Maximus come with it."
};

impl Device {
    /// Why it can't be chosen.
    pub fn missing(self) -> &'static str {
        match self {
            Self::Gpu => "No graphics card here has ray queries and timers.",
            Self::Cpu if cfg!(target_os = "linux") => {
                "This needs lavapipe. Many systems have it in the package mesa-vulkan-drivers."
            }
            Self::Cpu if cfg!(windows) => {
                "This needs a newer version of Windows, and the folder cpu-renderer from the download \
                 of Maximus next to the program. If you build Maximus yourself, run \
                 ./get-cpu-renderer.sh in Git Bash and start it again."
            }
            Self::Cpu => {
                "Releases of Maximus come with lavapipe for this, which needs macOS 15. If you \
                 build Maximus yourself, run ./get-cpu-renderer.sh and start it again."
            }
        }
    }
}

/// The names of what can follow light on this computer.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Devices {
    pub gpu: Option<String>,
    pub cpu: Option<String>,
}

impl Devices {
    pub fn name(&self, device: Device) -> Option<&str> {
        match device {
            Device::Gpu => self.gpu.as_deref(),
            Device::Cpu => self.cpu.as_deref(),
        }
    }

    /// What does the work if this one was chosen. A choice may come from another computer.
    pub fn used(&self, chosen: Device) -> Device {
        match (&self.gpu, &self.cpu) {
            (None, Some(_)) => Device::Cpu,
            (_, None) => Device::Gpu,
            _ => chosen,
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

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
            (Value::Choice(value), Value::Choice(usual)) => value.choose(usual.chosen()),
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
        self == Self {
            samples: self.samples,
            denoise: self.denoise,
            denoise_static: self.denoise_static,
            denoise_history: self.denoise_history,
            denoise_start: self.denoise_start,
            denoise_quality: self.denoise_quality,
            denoise_guides: self.denoise_guides,
            denoise_prefilter: self.denoise_prefilter,
            denoise_strength: self.denoise_strength,
            denoise_on_gpu: self.denoise_on_gpu,
            ..other
        }
    }

    pub fn clean_up(self) -> CleanUp {
        CleanUp {
            quality: self.denoise_quality,
            guides: self.denoise_guides,
            prefilter: self.denoise_prefilter,
            strength: self.denoise_strength,
            on_gpu: self.denoise_on_gpu,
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
                Value::Switch(_) | Value::Choice(_) => {}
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

    /// The random numbers of a picture that is drawn again and again, if the method would otherwise
    /// learn from the same paths each time.
    pub fn reseeded(self, number: u32) -> Self {
        match self.method {
            Method::BruteForce => self,
            _ => Self {
                seed: self.seed.wrapping_add(number.wrapping_mul(10_000)),
                ..self
            },
        }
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
            // Shared light is alike in many samples, which looks as if there were no noise.
            noise_threshold: match self.method {
                Method::Restir => 0.0,
                _ => self.noise_threshold,
            },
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
        for option in OPTIONS.iter().filter(|option| option.group == GROUPS[1]) {
            let mut changed = usual;
            match (option.value)(&mut changed) {
                Value::Whole(value, _) => *value += 1,
                Value::Number(value, _) => *value /= 2.0,
                Value::Switch(value) => *value = !*value,
                Value::Choice(value) => value.choose((value.chosen() + 1) % value.names().len()),
            }
            assert!(
                changed != usual && changed.looks_like(usual),
                "{}",
                option.name
            );
        }
    }

    #[test]
    fn every_option_is_in_a_group() {
        for option in &OPTIONS {
            assert!(GROUPS.contains(&option.group), "{}", option.name);
            assert!(!option.is_changed(PathSettings::default()));
        }
    }

    #[test]
    fn every_method_is_explained_on_the_website() {
        let docs = include_str!("../site/src/pages/docs.astro");
        let mut method = Method::BruteForce;
        for (index, name) in method.names().iter().enumerate() {
            method.choose(index);
            let (_, place) = method.help().page.split_once('#').unwrap();
            let heading = format!("<h3 id=\"{place}\">{name}</h3>");
            assert!(docs.contains(&heading), "{heading}");
        }
    }
}
