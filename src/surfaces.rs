//! What surfaces do to sounds that hit them.

use serde::{Deserialize, Serialize};

use crate::{
    document::{Document, Object, Shape},
    steam_audio::Surface,
};

/// What an object sounds like when a sound comes back from it.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoundsLike {
    /// What the names of its material and the object say.
    #[default]
    Automatic,
    Ordinary,
    Concrete,
    Brick,
    Rock,
    Tiles,
    Glass,
    Metal,
    Wood,
    Plaster,
    Carpet,
    Ground,
}

impl SoundsLike {
    pub const ALL: [(&'static str, Self); 12] = [
        ("Automatic", Self::Automatic),
        ("Ordinary", Self::Ordinary),
        ("Concrete", Self::Concrete),
        ("Brick", Self::Brick),
        ("Rock", Self::Rock),
        ("Tiles", Self::Tiles),
        ("Glass", Self::Glass),
        ("Metal", Self::Metal),
        ("Wood", Self::Wood),
        ("Plaster", Self::Plaster),
        ("Carpet", Self::Carpet),
        ("Soft Ground", Self::Ground),
    ];

    pub fn is_automatic(&self) -> bool {
        *self == Self::Automatic
    }

    /// What a name says, if it says something.
    fn named(name: &str) -> Option<Self> {
        const WORDS: [(&str, SoundsLike); 46] = [
            // The more special ones first: a wood floor tile is rather a tile than wood.
            ("carpet", SoundsLike::Carpet),
            ("rug", SoundsLike::Carpet),
            ("curtain", SoundsLike::Carpet),
            ("fabric", SoundsLike::Carpet),
            ("cloth", SoundsLike::Carpet),
            ("sofa", SoundsLike::Carpet),
            ("glass", SoundsLike::Glass),
            ("window", SoundsLike::Glass),
            ("tile", SoundsLike::Tiles),
            ("tiles", SoundsLike::Tiles),
            ("ceramic", SoundsLike::Tiles),
            ("marble", SoundsLike::Tiles),
            ("brick", SoundsLike::Brick),
            ("bricks", SoundsLike::Brick),
            ("concrete", SoundsLike::Concrete),
            ("cement", SoundsLike::Concrete),
            ("asphalt", SoundsLike::Concrete),
            ("plaster", SoundsLike::Plaster),
            ("paint", SoundsLike::Plaster),
            ("wallpaper", SoundsLike::Plaster),
            ("metal", SoundsLike::Metal),
            ("steel", SoundsLike::Metal),
            ("iron", SoundsLike::Metal),
            ("copper", SoundsLike::Metal),
            ("gold", SoundsLike::Metal),
            ("aluminium", SoundsLike::Metal),
            ("aluminum", SoundsLike::Metal),
            ("wood", SoundsLike::Wood),
            ("wooden", SoundsLike::Wood),
            ("planks", SoundsLike::Wood),
            ("plank", SoundsLike::Wood),
            ("oak", SoundsLike::Wood),
            ("bark", SoundsLike::Wood),
            ("parquet", SoundsLike::Wood),
            ("rock", SoundsLike::Rock),
            ("rocks", SoundsLike::Rock),
            ("stone", SoundsLike::Rock),
            ("cliff", SoundsLike::Rock),
            ("cave", SoundsLike::Rock),
            ("grass", SoundsLike::Ground),
            ("snow", SoundsLike::Ground),
            ("sand", SoundsLike::Ground),
            ("gravel", SoundsLike::Ground),
            ("dirt", SoundsLike::Ground),
            ("soil", SoundsLike::Ground),
            ("moss", SoundsLike::Ground),
        ];
        let name = name.to_lowercase();
        let words = name.split(|letter: char| !letter.is_alphabetic());
        let words: Vec<_> = words.collect();
        let known = WORDS.iter().find(|(word, _)| words.contains(word));
        known.map(|(_, like)| *like)
    }

    /// What an object sounds like, if it is only known by its name.
    pub fn of(document: &Document, object: &Object) -> Self {
        if object.sounds_like != Self::Automatic {
            return object.sounds_like;
        }
        let material = object.material.and_then(|id| {
            let mut all = document.materials.iter();
            all.find(|material| material.id == id)
        });
        let by_name = material.and_then(|material| Self::named(&material.name));
        let by_name = by_name.or_else(|| Self::named(&object.name));
        by_name.unwrap_or(match object.shape {
            Shape::Terrain => Self::Ground,
            Shape::Rock => Self::Rock,
            Shape::Tree | Shape::Post => Self::Wood,
            _ if object.metallic => Self::Metal,
            _ => Self::Ordinary,
        })
    }

    /// The numbers come from the guide of Steam Audio.
    pub fn surface(self) -> Surface {
        let (swallows, lets_through) = match self {
            Self::Automatic | Self::Ordinary => ([0.1, 0.2, 0.3], [0.1, 0.05, 0.03]),
            Self::Concrete => ([0.05, 0.07, 0.08], [0.015, 0.002, 0.001]),
            Self::Brick => ([0.03, 0.04, 0.07], [0.015, 0.015, 0.015]),
            Self::Rock => ([0.13, 0.2, 0.24], [0.015, 0.002, 0.001]),
            Self::Tiles => ([0.01, 0.02, 0.02], [0.06, 0.044, 0.011]),
            Self::Glass => ([0.06, 0.03, 0.02], [0.06, 0.044, 0.011]),
            Self::Metal => ([0.2, 0.07, 0.06], [0.2, 0.025, 0.01]),
            Self::Wood => ([0.11, 0.07, 0.06], [0.07, 0.014, 0.005]),
            Self::Plaster => ([0.12, 0.06, 0.04], [0.056, 0.056, 0.004]),
            Self::Carpet => ([0.24, 0.69, 0.73], [0.02, 0.005, 0.003]),
            Self::Ground => ([0.6, 0.7, 0.8], [0.031, 0.012, 0.008]),
        };
        Surface {
            swallows,
            scatters: 0.05,
            lets_through,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_what_something_sounds_like() {
        let mut document = Document::default();
        let mut object = Object::new(Shape::Cube);
        let named = |document: &Document, object: &Object, name: &str| {
            let object = Object {
                name: name.into(),
                ..object.clone()
            };
            SoundsLike::of(document, &object)
        };
        assert_eq!(named(&document, &object, "Brick Wall 2"), SoundsLike::Brick);
        assert_eq!(named(&document, &object, "Old_oak-Door"), SoundsLike::Wood);
        // Only whole words: a drug store is no rug.
        assert_eq!(named(&document, &object, "Drugstore"), SoundsLike::Ordinary);
        object.metallic = true;
        assert_eq!(named(&document, &object, "Box"), SoundsLike::Metal);
        // The material knows better than the object.
        let material = crate::materials::MaterialAsset {
            id: 1,
            name: "Blue Carpet".into(),
            source: crate::materials::Source::Instance {
                parent: 2,
                values: Default::default(),
            },
            folder: None,
            shared: false,
        };
        document.materials.push(material.into());
        object.material = Some(1);
        assert_eq!(named(&document, &object, "Brick Wall"), SoundsLike::Carpet);
        object.sounds_like = SoundsLike::Glass;
        assert_eq!(named(&document, &object, "Brick Wall"), SoundsLike::Glass);
    }
}
