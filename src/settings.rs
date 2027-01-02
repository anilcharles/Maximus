//! Which rendering techniques are on. They can be changed while the engine runs.

use crate::dlss;

/// Every technique that can be switched, with the name used on the command line.
/// A technique's bit in `Settings` is its place in this list.
pub const TECHNIQUES: &[(&str, &str)] = &[
    ("sun", "direct light from the sun"),
    ("lights", "direct light from lamps"),
    ("sky", "light from the sky"),
    ("culling", "only draw what is in view"),
    ("shadows", "cascaded shadow maps for the sun"),
    ("lod", "draw simpler meshes where nobody can tell"),
    (
        "clusters",
        "only light a pixel with the lamps that reach it",
    ),
    (
        "gtao",
        "darken the sky's and bounced light where nearby things block it",
    ),
    (
        "upscaling",
        "draw smaller, then enlarge to full size with the help of earlier frames",
    ),
    (
        "gi",
        "let light bounce between surfaces, with probes lit by ray queries",
    ),
    ("lampshadows", "shadows for the two strongest lamps"),
    (
        "virtualizedgeometry",
        "draw each part of a mesh only as detailed as can be seen",
    ),
    (
        "showclusters",
        "with virtualized geometry, give each cluster a color of its own",
    ),
    (
        "reflections",
        "let smooth surfaces mirror what else is in the picture",
    ),
    (
        "virtualtexturing",
        "only keep the parts of images that can be seen in graphics memory",
    ),
    (
        "manylights",
        "Many Lights: shadows for every lamp, with one ray for each pixel",
    ),
    (
        "impostors",
        "draw small, distant objects as flat pictures of them",
    ),
    (
        "voxeltrees",
        "draw distant leaves as voxels the size of a pixel",
    ),
    (
        "simpleleaves",
        "with gi, light rays hit simple versions of leaves, made from voxels",
    ),
    (
        "streaming",
        "only keep detailed meshes in graphics memory near the camera",
    ),
    (
        "hierarchicalinstancing",
        "keep a branch that a tree repeats only once in graphics memory",
    ),
    (
        "virtualshadows",
        "sharp shadows of the sun at any distance, only drawn where they are seen",
    ),
    ("volumetrics", "fog that light shines through, and clouds"),
    ("wind", "trees and grass sway in the wind"),
    ("occlusion", "skips objects that are hidden behind others"),
    (
        "contactshadows",
        "fine shadows where things touch, from what the picture shows",
    ),
    (
        "subsurface",
        "light gets into skin and wax, and comes out next to where it went in",
    ),
    (
        "depthoffield",
        "blur what is out of focus, as the lens of each camera does",
    ),
    ("motionblur", "blur what moves, as in a film"),
    (
        "autoexposure",
        "show dark places brighter and bright ones darker, like an eye that gets used to the light",
    ),
    ("film", "the look of the World tab: glow, tones and colors"),
    (
        "demandprobes",
        "with gi, light the probes that the picture depends on most, with a quarter of the rays",
    ),
    // No shader knows what comes from here on: see `Settings::bits`.
    (
        "rayreflections",
        "with reflections, follow rays to what is not in the picture",
    ),
];

/// Ready-made choices, from the fastest to the best looking.
pub const PRESETS: &[(&str, &str)] = &[
    (
        "low",
        "sun+lights+sky+culling+shadows+lod+clusters+upscaling+film+scale50",
    ),
    (
        "medium",
        "sun+lights+sky+culling+shadows+lod+clusters+gtao+upscaling+film+scale50",
    ),
    (
        "high",
        "sun+lights+sky+culling+shadows+lod+clusters+gtao+upscaling+gi+demandprobes+lampshadows+film+occlusion+impostors+scale67",
    ),
    (
        "ultra",
        "sun+lights+sky+culling+shadows+lod+clusters+gtao+upscaling+gi+demandprobes+lampshadows+film+occlusion+impostors+scale80",
    ),
    (
        "cinematic",
        "sun+lights+sky+culling+shadows+lod+clusters+gtao+upscaling+gi+lampshadows+film+volumetrics+contactshadows+reflections+subsurface+wind+occlusion+impostors+demandprobes+scale80",
    ),
];

/// What earlier versions saved for the presets that are different now. Presets are saved by name
/// since then.
const OLD_PRESETS: &[(&str, &str)] = &[
    (
        "high",
        "none+sun+lights+sky+culling+shadows+lod+clusters+gtao+upscaling+scale67",
    ),
    (
        "ultra",
        "none+sun+lights+sky+culling+shadows+lod+clusters+gtao+upscaling+scale100",
    ),
];

/// The sizes a picture can be drawn at, in percent of its final width and height.
pub const SCALES: std::ops::RangeInclusive<u32> = 33..=100;

/// How many pictures are shown for each one that is drawn. See dlss.rs.
pub const FRAMES: std::ops::RangeInclusive<u32> = 1..=6;

/// The preset the engine uses when nothing else is asked for.
const DEFAULT: &str = "high";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings {
    techniques: u64,
    /// How large the picture is drawn with upscaling, in percent of its final width and height.
    /// See `drawn_at`.
    pub scale: u32,
    /// Lets NVIDIA's DLSS do the upscaling, where it can. No technique, because it changes how
    /// one is done, and belongs to no preset.
    pub dlss: dlss::Use,
    /// How many pictures are shown for each one that is drawn. DLSS makes up the others.
    pub frames: u32,
}

impl Settings {
    pub const NONE: Self = Self {
        techniques: 0,
        scale: 100,
        dlss: dlss::Use::Off,
        frames: 1,
    };

    pub fn bit(name: &str) -> Option<u64> {
        let index = TECHNIQUES.iter().position(|(known, _)| *known == name)?;
        Some(1 << index)
    }

    /// Reads a list such as `high+gtao-sky`. The first name may be a preset, `default` or `none`,
    /// and `scale67` draws at 67% of the final size with upscaling. `dlss` upscales with
    /// DLSS, in the mode that is closest to that size, and `dlssauto` in the one that fits the picture.
    /// `frames4` shows four pictures for each one that is drawn.
    pub fn parse(text: &str) -> Result<Self, String> {
        let preset = |name| PRESETS.iter().find(|(known, _)| *known == name);
        let mut settings = Self::NONE;
        let mut rest = text;
        let mut add = true;
        while !rest.is_empty() {
            let end = rest.find(['+', '-']).unwrap_or(rest.len());
            let name = &rest[..end];
            let scale = name
                .strip_prefix("scale")
                .and_then(|text| text.parse().ok());
            let frames = name
                .strip_prefix("frames")
                .and_then(|text| text.parse().ok())
                .filter(|frames| FRAMES.contains(frames));
            let bits = match name {
                "none" => 0,
                "dlss" | "dlssauto" => {
                    settings.dlss = match name {
                        _ if !add => dlss::Use::Off,
                        "dlss" => dlss::Use::Chosen,
                        _ => dlss::Use::Auto,
                    };
                    0
                }
                _ if frames.is_some() => {
                    settings.frames = frames.filter(|_| add).unwrap_or(1);
                    0
                }
                "default" => {
                    settings.scale = Self::default().scale;
                    Self::default().techniques
                }
                _ if let Some((_, list)) = preset(name) => {
                    let preset = Self::parse(list)?;
                    settings.scale = preset.scale;
                    preset.techniques
                }
                _ if scale.is_some_and(|scale| SCALES.contains(&scale)) => {
                    settings.scale = scale.unwrap_or(100);
                    0
                }
                _ => Self::bit(name).ok_or_else(|| {
                    let names = |list: &[(&'static str, &str)]| {
                        let names: Vec<_> = list.iter().map(|(name, _)| *name).collect();
                        names.join(", ")
                    };
                    format!(
                        "unknown preset or technique: {name:?} (presets: {}, default, none; \
                         techniques: {}, scale33 to scale100, dlss, dlssauto, frames2 to frames6)",
                        names(PRESETS),
                        names(TECHNIQUES)
                    )
                })?,
            };
            settings.techniques = if add {
                settings.techniques | bits
            } else {
                settings.techniques & !bits
            };
            add = rest[end..].starts_with('+');
            rest = rest.get(end + 1..).unwrap_or("");
        }
        Ok(settings)
    }

    /// Reads what an earlier run saved.
    pub fn remembered(text: &str) -> Option<Self> {
        let old = OLD_PRESETS.iter().find(|(_, list)| *list == text);
        let mut settings = Self::parse(old.map_or(text, |(name, _)| name)).ok()?;
        // A list from before this was a technique. Every technique is in the list since then.
        if text.starts_with("none") && !text.contains("film") {
            settings.switch("film", true);
        }
        // Earlier versions drew small without upscaling too. They wrote the size after the techniques.
        let is_old = text.starts_with("none") && !text.starts_with("none+scale");
        if is_old && settings.scale < 100 {
            settings.switch("upscaling", true);
        }
        Some(settings)
    }

    /// How large the picture is drawn, in percent of its final width and height. A small picture is
    /// only drawn to be upscaled. A larger one than the final one has smooth edges.
    pub fn drawn_at(self) -> u32 {
        match self.has("upscaling") {
            true => self.scale,
            false => self.scale.max(100),
        }
    }

    pub fn has(self, name: &str) -> bool {
        self.techniques & Self::bit(name).expect("a known technique") != 0
    }

    /// Switches the technique at a place in `TECHNIQUES`, and returns its name and new state.
    pub fn toggle(&mut self, index: usize) -> Option<(&'static str, bool)> {
        let (name, _) = TECHNIQUES.get(index)?;
        self.techniques ^= 1 << index;
        Some((name, self.has(name)))
    }

    /// Switches the technique with this name.
    pub fn switch(&mut self, name: &str, on: bool) {
        let bit = Self::bit(name).expect("a known technique");
        self.techniques = if on {
            self.techniques | bit
        } else {
            self.techniques & !bit
        };
    }

    /// Only what changes a path-traced picture, which is always drawn at the final size.
    pub fn path_traced(self) -> Self {
        let lights = ["sun", "lights", "sky", "autoexposure", "film"]
            .map(|name| Self::bit(name).expect("a known name"));
        Self {
            techniques: self.techniques & lights.iter().sum::<u64>(),
            ..Self::NONE
        }
    }

    /// The name of the preset that these settings are, if any. DLSS goes with all of them.
    pub fn preset(self) -> Option<&'static str> {
        let plain = Self {
            dlss: dlss::Use::Off,
            frames: 1,
            ..self
        };
        let mut names = PRESETS.iter().map(|(name, _)| *name);
        names.find(|name| Self::parse(name) == Ok(plain))
    }

    /// Changes to a preset, but keeps what is no part of one.
    pub fn choose(&mut self, preset: &str) {
        *self = Self {
            dlss: self.dlss,
            frames: self.frames,
            ..Self::parse(preset).expect("presets name known techniques")
        };
    }

    /// The preset with the fewest differences.
    pub fn nearest_preset(self) -> &'static str {
        let differences = |name: &str| {
            let preset = Self::parse(name).expect("presets name known techniques");
            let techniques = (preset.techniques ^ self.techniques).count_ones();
            (techniques, preset.scale.abs_diff(self.scale))
        };
        let names = PRESETS.iter().map(|(name, _)| *name);
        let nearest = names.min_by_key(|name| differences(name));
        nearest.expect("there are presets")
    }

    /// Changes to the preset after the current one, or to the first, and returns its name.
    pub fn next_preset(&mut self) -> &'static str {
        let current = self.preset();
        let place = PRESETS.iter().position(|(name, _)| Some(*name) == current);
        let (next, _) = PRESETS[place.map_or(0, |index| (index + 1) % PRESETS.len())];
        self.choose(next);
        next
    }

    /// Those that shaders can ask for. They only have room for the first 32.
    pub fn bits(self) -> u32 {
        self.techniques as u32
    }

    /// The same bits as constants for the shaders, such as `const USE_SKY = 4u;`.
    pub fn shader_constants() -> String {
        TECHNIQUES
            .iter()
            .enumerate()
            .take(32)
            .map(|(i, (name, _))| format!("const USE_{} = {}u;\n", name.to_uppercase(), 1u32 << i))
            .collect()
    }
}

/// Writes what `Settings::remembered` reads. A preset is only named, so that it stays that preset
/// when a later version changes it.
impl std::fmt::Display for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if let Some(name) = self.preset() {
            write!(f, "{name}")?;
        } else {
            // The size comes first, which tells `remembered` that it only counts with upscaling.
            write!(f, "none+scale{}", self.scale)?;
            for (name, _) in TECHNIQUES {
                write!(f, "{}{name}", if self.has(name) { '+' } else { '-' })?;
            }
        }
        match self.dlss {
            dlss::Use::Off => {}
            dlss::Use::Chosen => write!(f, "+dlss")?,
            dlss::Use::Auto => write!(f, "+dlssauto")?,
        }
        match self.frames {
            1 => Ok(()),
            frames => write!(f, "+frames{frames}"),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self::parse(DEFAULT).expect("the default names known techniques")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_preset_stays_that_preset() {
        for (name, old) in OLD_PRESETS {
            assert_eq!(Settings::remembered(old), Settings::parse(name).ok());
        }
        for text in ["low", "high", "high-gi", "none+sun+scale40"] {
            let settings = Settings::parse(text).unwrap();
            let saved = settings.to_string();
            assert_eq!(Settings::remembered(&saved), Some(settings), "{saved}");
        }
    }

    #[test]
    fn older_choices_get_the_film_look() {
        let old = Settings::remembered("none+sun-sky+scale40").unwrap();
        assert!(old.has("film") && !old.has("sky"));
        let off = Settings::parse("none+sun-film+scale40").unwrap();
        assert_eq!(Settings::remembered(&off.to_string()), Some(off));
    }

    #[test]
    fn a_small_size_only_counts_with_upscaling() {
        let drawn_at = |text: &str| Settings::parse(text).unwrap().drawn_at();
        assert_eq!(drawn_at("high+scale60"), 60);
        assert_eq!(drawn_at("high-upscaling+scale60"), 100);
        // It is kept for when upscaling is on again.
        let off = Settings::parse("high-upscaling+scale60").unwrap();
        let saved = Settings::remembered(&off.to_string());
        assert_eq!(saved, Some(off));
        // What an earlier version drew small stays that size.
        let old = Settings::remembered("none+sun-upscaling+film+scale60").unwrap();
        assert!(old.has("upscaling") && old.drawn_at() == 60);
        let old = Settings::remembered("none+sun-upscaling+film+scale100").unwrap();
        assert!(!old.has("upscaling"));
    }

    #[test]
    fn techniques_can_be_added_and_removed() {
        let settings = Settings::parse("default-sky").unwrap();
        assert!(settings.has("sun") && !settings.has("sky"));
        assert_eq!(Settings::parse("none").unwrap(), Settings::NONE);
        assert_eq!(Settings::parse("sky").unwrap().bits(), 4);
        assert_eq!(Settings::parse("sky+scale50").unwrap().scale, 50);
        for text in ["none", "ultra", "low-sun+scale40"] {
            let settings = Settings::parse(text).unwrap();
            assert_eq!(Settings::parse(&settings.to_string()), Ok(settings));
        }
    }

    #[test]
    fn presets_follow_each_other() {
        let mut settings = Settings::default();
        let names: Vec<_> = (0..5).map(|_| settings.next_preset()).collect();
        assert_eq!(names, ["ultra", "cinematic", "low", "medium", "high"]);
        // A choice that is no preset starts from the first.
        settings.toggle(0);
        assert_eq!(settings.next_preset(), "low");
        assert!(!Settings::parse("ultra-gtao").unwrap().has("gtao"));
    }

    #[test]
    fn dlss_goes_with_every_preset() {
        let mut settings = Settings::parse("high+dlss+frames4").unwrap();
        assert_eq!((settings.dlss, settings.frames), (dlss::Use::Chosen, 4));
        assert_eq!(settings.preset(), Some("high"));
        for text in [
            "high+dlss+frames4",
            "low-sun+dlss+scale50",
            "ultra+dlssauto+frames2",
        ] {
            let settings = Settings::parse(text).unwrap();
            assert_eq!(Settings::remembered(&settings.to_string()), Some(settings));
        }
        settings.next_preset();
        assert_eq!(settings.to_string(), "ultra+dlss+frames4");
        assert_eq!(settings, Settings::parse("ultra+frames4+dlss").unwrap());
        assert_eq!(Settings::parse("low+dlss-dlss"), Settings::parse("low"));
        assert_eq!(settings.path_traced().frames, 1);
        assert!(Settings::parse("high+frames7").is_err());
    }

    #[test]
    fn unknown_techniques_are_refused() {
        assert!(Settings::parse("default+magic").is_err());
        assert!(Settings::parse("default+scale5").is_err());
    }
}
