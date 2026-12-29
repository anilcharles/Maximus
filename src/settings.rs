//! Which rendering techniques are on. They can be changed while the engine runs.

/// Every technique that can be switched, with the name used on the command line.
/// A technique's bit in `Settings` is its place in this list.
pub const TECHNIQUES: &[(&str, &str)] = &[
    ("sun", "direct light from the sun"),
    ("lights", "direct light from lamps"),
    ("sky", "light from the sky, without anything blocking it"),
    ("culling", "only draw what is in view"),
    ("shadows", "cascaded shadow maps for the sun"),
    ("lod", "draw simpler meshes where nobody can tell"),
    (
        "clusters",
        "only light a pixel with the lamps that reach it",
    ),
    (
        "gtao",
        "darken the sky's light where nearby things block it",
    ),
];

/// What the engine draws when nothing else is asked for.
const DEFAULT: &str = "sun+lights+sky+culling+shadows+lod+clusters+gtao";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings(u32);

impl Settings {
    pub const NONE: Self = Self(0);

    fn bit(name: &str) -> Option<u32> {
        let index = TECHNIQUES.iter().position(|(known, _)| *known == name)?;
        Some(1 << index)
    }

    /// Reads a list such as `default+gtao-sky`. The first name may be `none` or `default`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut settings = Self::NONE;
        let mut rest = text;
        let mut add = true;
        while !rest.is_empty() {
            let end = rest.find(['+', '-']).unwrap_or(rest.len());
            let bits = match &rest[..end] {
                "none" => 0,
                "default" => Self::default().0,
                name => Self::bit(name).ok_or_else(|| {
                    let known: Vec<_> = TECHNIQUES.iter().map(|(name, _)| *name).collect();
                    format!("unknown technique: {name:?} (known: {})", known.join(", "))
                })?,
            };
            settings.0 = if add {
                settings.0 | bits
            } else {
                settings.0 & !bits
            };
            add = rest[end..].starts_with('+');
            rest = rest.get(end + 1..).unwrap_or("");
        }
        Ok(settings)
    }

    pub fn has(self, name: &str) -> bool {
        self.0 & Self::bit(name).expect("a known technique") != 0
    }

    /// Switches the technique at a place in `TECHNIQUES`, and returns its name and new state.
    pub fn toggle(&mut self, index: usize) -> Option<(&'static str, bool)> {
        let (name, _) = TECHNIQUES.get(index)?;
        self.0 ^= 1 << index;
        Some((name, self.has(name)))
    }

    pub fn bits(self) -> u32 {
        self.0
    }

    /// The same bits as constants for the shaders, such as `const USE_SKY = 4u;`.
    pub fn shader_constants() -> String {
        TECHNIQUES
            .iter()
            .enumerate()
            .map(|(i, (name, _))| format!("const USE_{} = {}u;\n", name.to_uppercase(), 1 << i))
            .collect()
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
    fn techniques_can_be_added_and_removed() {
        let settings = Settings::parse("default-sky").unwrap();
        assert!(settings.has("sun") && !settings.has("sky"));
        assert_eq!(Settings::parse("none").unwrap(), Settings::NONE);
        assert_eq!(Settings::parse("sky").unwrap().bits(), 4);
    }

    #[test]
    fn unknown_techniques_are_refused() {
        assert!(Settings::parse("default+magic").is_err());
    }
}
