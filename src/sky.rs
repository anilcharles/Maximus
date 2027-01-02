//! The sun and the sky of an edited scene, and what they shine.

use std::{f32::consts::PI, path::PathBuf};

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::{
    document::{Document, Object, Rubble, Shape, World},
    scene::{Sky, SkyMap},
};

/// Where the sky's light comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkySource {
    /// Two colors, straight above and at the horizon.
    #[default]
    Color,
    /// As on a clear day, from how high the sun is.
    Physical,
    /// A picture of everything around.
    Hdri,
}

impl SkySource {
    pub const ALL: [Self; 3] = [Self::Color, Self::Physical, Self::Hdri];

    pub fn name(self) -> &'static str {
        match self {
            Self::Color => "Color",
            Self::Physical => "Physical",
            Self::Hdri => "HDRI",
        }
    }
}

/// The settings of a `Shape::Sky`.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SkySettings {
    pub source: SkySource,
    pub zenith: [f32; 3],
    pub horizon: [f32; 3],
    /// How much of the sun's light the air spreads around it.
    pub haze: f32,
    /// The `.hdr` or `.exr` file of the HDRI.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    /// How far the HDRI is turned around the upright axis, in degrees.
    pub turn: f32,
    pub strength: f32,
    /// Whether the HDRI is seen behind the scene, or only lights it.
    pub background: bool,
}

impl Default for SkySettings {
    fn default() -> Self {
        Self {
            source: SkySource::Color,
            // A neutral gray, so that it doesn't tint what is built in it.
            zenith: [0.1, 0.103, 0.108],
            horizon: [0.13, 0.133, 0.138],
            haze: 0.0,
            file: None,
            turn: 0.0,
            strength: 1.0,
            background: true,
        }
    }
}

impl SkySettings {
    pub fn check(&self) -> Result<(), String> {
        let colors = self.zenith.iter().chain(&self.horizon);
        let mut numbers = colors.chain([&self.haze, &self.turn, &self.strength]);
        match numbers.all(|number| number.is_finite()) && self.strength >= 0.0 {
            true => Ok(()),
            false => Err("has a sky with an impossible number".into()),
        }
    }
}

/// The wind, and what it carries. A part of `World`.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Weather {
    /// How many meters up it takes fog to get about a third as thick. 0 if it is the same everywhere.
    pub fog_height: f32,
    /// How much of the sky is covered, from 0 to 1.
    pub clouds: f32,
    /// Where they start, in meters.
    pub cloud_height: f32,
    /// In meters a second.
    pub wind: f32,
    /// Where it blows to, in degrees: 0 is +z, 90 is +x.
    pub wind_direction: f32,
    /// How wet surfaces below the sky are, from 0 to 1. See weather.rs.
    pub wet: f32,
    /// How much snow lies on them, from 0 to 1.
    pub snow: f32,
}

impl Default for Weather {
    fn default() -> Self {
        Self {
            fog_height: 0.0,
            clouds: 0.0,
            cloud_height: 1200.0,
            wind: 3.0,
            wind_direction: 70.0,
            wet: 0.0,
            snow: 0.0,
        }
    }
}

impl Weather {
    /// How fast the wind blows along x and z.
    pub fn wind(&self) -> Vec2 {
        let (x, z) = self.wind_direction.to_radians().sin_cos();
        Vec2::new(x, z) * self.wind
    }
}

/// What a film camera, its lens and the lab do to a picture. A part of `World`.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// Bright light turns pale slowly, as on film. Otherwise colors stay as they are for longer.
    pub film_tone: bool,
    /// How much bright things glow, from 0 to 1.
    pub bloom: f32,
    pub contrast: f32,
    pub saturation: f32,
    /// From -1 for cold to 1 for warm.
    pub temperature: f32,
    /// From -1 for green to 1 for pink.
    pub tint: f32,
    /// How much darker the corners are, from 0 to 1.
    pub vignette: f32,
    pub grain: f32,
}

impl Default for Look {
    /// Shows the light as it is.
    fn default() -> Self {
        Self {
            film_tone: false,
            bloom: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 0.0,
            tint: 0.0,
            vignette: 0.0,
            grain: 0.0,
        }
    }
}

/// Ready-made looks. `Look::default` comes first.
pub const LOOKS: [(&str, Look); 4] = {
    let film = Look {
        film_tone: true,
        bloom: 0.35,
        contrast: 1.2,
        saturation: 1.3,
        temperature: 0.0,
        tint: 0.0,
        vignette: 0.3,
        grain: 0.1,
    };
    let plain = Look {
        film_tone: false,
        bloom: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        vignette: 0.0,
        grain: 0.0,
        ..film
    };
    let warm = Look {
        bloom: 0.5,
        saturation: 1.35,
        temperature: 0.35,
        tint: 0.05,
        ..film
    };
    let bleak = Look {
        contrast: 1.3,
        saturation: 0.8,
        temperature: -0.25,
        vignette: 0.4,
        grain: 0.2,
        ..film
    };
    [
        ("Plain", plain),
        ("Film", film),
        ("Warm", warm),
        ("Bleak", bleak),
    ]
};

impl Look {
    /// The name of the ready-made look that this is.
    pub fn name(&self) -> Option<&'static str> {
        let mut looks = LOOKS.iter();
        looks.find(|(_, look)| look == self).map(|(name, _)| *name)
    }

    /// Whether each number is within the limits in scenery_ui.rs and tools.rs. All have to match.
    pub fn is_possible(&self) -> bool {
        let limits = [
            0.0..=1.0,
            0.5..=2.0,
            0.0..=2.0,
            -1.0..=1.0,
            -1.0..=1.0,
            0.0..=1.0,
            0.0..=1.0,
        ];
        let mut numbers = self.numbers().into_iter().zip(limits);
        numbers.all(|(number, limits)| limits.contains(&number))
    }

    fn numbers(&self) -> [f32; 7] {
        [
            self.bloom,
            self.contrast,
            self.saturation,
            self.temperature,
            self.tint,
            self.vignette,
            self.grain,
        ]
    }

    /// This one with some of another, from 0 to 1.
    pub fn mixed(&self, other: &Self, part: f32) -> Self {
        let (own, others) = (self.numbers(), other.numbers());
        let [
            bloom,
            contrast,
            saturation,
            temperature,
            tint,
            vignette,
            grain,
        ] = std::array::from_fn(|index| match part >= 1.0 {
            true => others[index],
            false => own[index] + (others[index] - own[index]) * part,
        });
        Self {
            film_tone: if part < 0.5 {
                self.film_tone
            } else {
                other.film_tone
            },
            bloom,
            contrast,
            saturation,
            temperature,
            tint,
            vignette,
            grain,
        }
    }

    /// How much stronger red, green and blue get, for the same brightness of gray.
    pub fn balance(&self) -> Vec3 {
        let (warm, pink) = (self.temperature * 0.5, self.tint * 0.25);
        let gains = Vec3::new(warm + pink, -pink, pink - warm).map(f32::exp2);
        gains / gains.dot(Vec3::new(0.2126, 0.7152, 0.0722))
    }
}

/// The sun, the sky, the fog, the weather, the look and the exposure as one list of values. AI tools change them like
/// this, older files have them like this, and so do the examples.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Lighting {
    /// Above the horizon and around it, in degrees.
    pub sun_height: f32,
    pub sun_direction: f32,
    pub sun_strength: f32,
    pub sun_color: [f32; 3],
    /// Only in files from before the sky had a source.
    #[serde(skip_serializing)]
    pub physical_sky: bool,
    pub sky_source: SkySource,
    pub zenith: [f32; 3],
    pub horizon: [f32; 3],
    pub haze: f32,
    /// The file of the HDRI, or `null`.
    pub hdri: Option<PathBuf>,
    pub sky_turn: f32,
    pub sky_strength: f32,
    pub sky_background: bool,
    pub fog: f32,
    pub exposure: f32,
    #[serde(flatten)]
    pub weather: Weather,
    #[serde(flatten)]
    pub look: Look,
    #[serde(flatten)]
    pub rubble: Rubble,
}

impl Default for Lighting {
    fn default() -> Self {
        let sky = SkySettings::default();
        let world = World::default();
        Self {
            sun_height: 45.0,
            sun_direction: 40.0,
            sun_strength: 0.45,
            sun_color: [1.0; 3],
            physical_sky: false,
            sky_source: sky.source,
            zenith: sky.zenith,
            horizon: sky.horizon,
            haze: sky.haze,
            hdri: sky.file,
            sky_turn: sky.turn,
            sky_strength: sky.strength,
            sky_background: sky.background,
            fog: world.fog,
            exposure: world.exposure,
            weather: world.weather,
            look: world.look,
            rubble: world.rubble,
        }
    }
}

impl Lighting {
    /// The other way around from `scene_sky`, without an HDRI.
    pub fn from_sky(sky: &Sky) -> Self {
        let sun = sky.sun_direction;
        let strength = sky.sun_color.max_element();
        Self {
            sun_height: sun.y.asin().to_degrees(),
            sun_direction: sun.x.atan2(sun.z).to_degrees().rem_euclid(360.0),
            sun_strength: strength / PI,
            sun_color: (sky.sun_color / strength.max(f32::MIN_POSITIVE)).to_array(),
            zenith: sky.zenith.to_array(),
            horizon: sky.horizon.to_array(),
            haze: sky.haze,
            fog: sky.fog,
            exposure: sky.exposure,
            weather: sky.weather,
            look: sky.look,
            ..Self::default()
        }
    }

    pub fn world(&self) -> World {
        World {
            fog: self.fog,
            exposure: self.exposure,
            weather: self.weather,
            look: self.look,
            rubble: self.rubble,
        }
    }

    /// A sun and a sky with these values.
    pub fn objects(&self) -> [Object; 2] {
        let mut sun = Object::new(Shape::Sun);
        sun.set_sun(self.sun_height, self.sun_direction);
        sun.color = self.sun_color;
        sun.power = self.sun_strength;
        let mut sky = Object::new(Shape::Sky);
        sky.sky = Some(self.sky());
        [sun, sky]
    }

    pub fn sky(&self) -> SkySettings {
        SkySettings {
            source: match self.physical_sky {
                true => SkySource::Physical,
                false => self.sky_source,
            },
            zenith: self.zenith,
            horizon: self.horizon,
            haze: self.haze,
            file: self.hdri.clone(),
            turn: self.sky_turn,
            strength: self.sky_strength,
            background: self.sky_background,
        }
    }
}

impl Document {
    /// The sun, the sky, the fog, the weather, the look and the exposure as one list of values.
    pub fn lighting(&self) -> Lighting {
        let mut lighting = Lighting {
            fog: self.world.fog,
            exposure: self.world.exposure,
            weather: self.world.weather,
            look: self.world.look,
            rubble: self.world.rubble,
            ..Lighting::default()
        };
        if let Some(sun) = self.objects.iter().find(|o| o.shape == Shape::Sun) {
            (lighting.sun_height, lighting.sun_direction) = sun.sun();
            lighting.sun_color = sun.color;
            lighting.sun_strength = sun.power;
        }
        let mut objects = self.objects.iter();
        if let Some(sky) = objects.find_map(|object| object.sky.as_ref()) {
            lighting.sky_source = sky.source;
            lighting.zenith = sky.zenith;
            lighting.horizon = sky.horizon;
            lighting.haze = sky.haze;
            lighting.hdri.clone_from(&sky.file);
            lighting.sky_turn = sky.turn;
            lighting.sky_strength = sky.strength;
            lighting.sky_background = sky.background;
        }
        lighting
    }

    /// Takes over the values that `named` says were changed, adding a sun or a sky for them if
    /// there is none.
    pub fn set_lighting(&mut self, lighting: &Lighting, named: impl Fn(&str) -> bool) {
        self.world = lighting.world();
        let [new_sun, new_sky] = lighting.objects();
        let sun_values = ["sun_height", "sun_direction", "sun_color", "sun_strength"];
        if sun_values.into_iter().any(&named) {
            let index = self.far(Shape::Sun, new_sun);
            let sun = &mut self.objects[index];
            if named("sun_height") || named("sun_direction") {
                sun.set_sun(lighting.sun_height, lighting.sun_direction);
                sun.daylight = None;
            }
            sun.color = lighting.sun_color;
            sun.power = lighting.sun_strength;
        }
        let sky_values = [
            "sky_source",
            "zenith",
            "horizon",
            "haze",
            "hdri",
            "sky_turn",
            "sky_strength",
            "sky_background",
        ];
        if sky_values.into_iter().any(&named) {
            let index = self.far(Shape::Sky, new_sky);
            let mut sky = lighting.sky();
            // Naming a file is enough to show it.
            if named("hdri") && !named("sky_source") && sky.file.is_some() {
                sky.source = SkySource::Hdri;
            }
            self.objects[index].sky = Some(sky);
        }
    }

    /// The place of the sun or the sky, which is added if there is none.
    fn far(&mut self, shape: Shape, new: Object) -> usize {
        let known = self.objects.iter().position(|object| object.shape == shape);
        known.unwrap_or_else(|| {
            self.add(vec![new]);
            self.objects.len() - 1
        })
    }
}

/// What a scene is lit by. Without a sun there is no sunlight, and without a sky it is black all
/// around. `has_map` says that the sky's HDRI could be read.
pub fn scene_sky(
    world: &World,
    sun: Option<&Object>,
    sky: Option<&SkySettings>,
    has_map: bool,
) -> Sky {
    let toward = sun.map_or(Vec3::Y, Object::toward_sun);
    let height = sun.map_or(45.0, |sun| sun.sun().0);
    let source = sky.map(|sky| sky.source);
    let physical = (source == Some(SkySource::Physical)).then(|| clear_sky(height));
    // A clear day decides the sun's light too.
    let sun_color = sun.map_or(Vec3::ZERO, |sun| match &physical {
        Some(clear) => clear.sun_color,
        None => Vec3::from_array(sun.color) * sun.power * PI,
    });
    let strength = sky.map_or(0.0, |sky| sky.strength);
    let (zenith, horizon, haze) = match (&physical, sky) {
        (Some(clear), _) => (clear.zenith, clear.horizon, clear.haze),
        (None, Some(sky)) => (sky.zenith.into(), sky.horizon.into(), sky.haze),
        (None, None) => (Vec3::ZERO, Vec3::ZERO, 0.0),
    };
    let map = sky.filter(|_| has_map).map(|sky| SkyMap {
        turn: sky.turn.to_radians(),
        strength,
        background: sky.background,
    });
    // With an HDRI, the colors are only seen where it is hidden, and its strength counts there too.
    Sky {
        sun_direction: toward,
        sun_color,
        zenith: zenith * strength,
        horizon: horizon * strength,
        // An HDRI has its own glow.
        haze: if map.is_some() { 0.0 } else { haze },
        fog: world.fog,
        exposure: world.exposure,
        map,
        weather: world.weather,
        look: world.look,
    }
}

/// The sun and the sky of a clear day with a little dust in the air. Each row has how high the sun is
/// in degrees, the light on a surface that faces it, divided by pi, the sky above and at the horizon,
/// and the haze. They were fitted to the sky of Blender 5.3, "multiple scattering" with twice its usual
/// aerosols. A level surface gets the same light from them, to within 7%. The evening is brighter than
/// it really is, as for eyes that got used to it.
#[rustfmt::skip]
const CLEAR_SKY: [(f32, Vec3, Vec3, Vec3, f32); 10] = [
    (-10.0, Vec3::new(0.000, 0.000, 0.000), Vec3::new(0.000, 0.023, 0.159), Vec3::new(0.050, 0.226, 0.738), 0.000),
    (-5.0, Vec3::new(0.000, 0.000, 0.000), Vec3::new(0.003, 0.048, 0.282), Vec3::new(0.194, 0.440, 1.275), 0.000),
    (0.0, Vec3::new(0.399, 0.042, 0.000), Vec3::new(0.134, 0.268, 0.518), Vec3::new(1.601, 1.221, 1.349), 0.300),
    (3.0, Vec3::new(6.732, 2.515, 0.176), Vec3::new(0.000, 0.209, 0.569), Vec3::new(0.962, 1.623, 1.845), 0.300),
    (8.0, Vec3::new(7.565, 4.606, 1.682), Vec3::new(0.000, 0.124, 0.490), Vec3::new(0.621, 1.513, 2.061), 0.200),
    (15.0, Vec3::new(6.348, 4.644, 2.580), Vec3::new(0.000, 0.105, 0.415), Vec3::new(0.682, 1.375, 1.958), 0.130),
    (24.0, Vec3::new(5.254, 4.171, 2.773), Vec3::new(0.000, 0.106, 0.373), Vec3::new(0.743, 1.249, 1.759), 0.085),
    (40.0, Vec3::new(4.204, 3.519, 2.626), Vec3::new(0.000, 0.109, 0.358), Vec3::new(0.692, 1.065, 1.472), 0.060),
    (60.0, Vec3::new(3.595, 3.082, 2.421), Vec3::new(0.000, 0.114, 0.379), Vec3::new(0.634, 0.940, 1.216), 0.050),
    (90.0, Vec3::new(3.334, 2.884, 2.312), Vec3::new(0.000, 0.128, 0.430), Vec3::new(0.618, 0.852, 0.971), 0.045),
];

/// Without the sun's direction, and with no fog.
fn clear_sky(sun_height: f32) -> Sky {
    let next = CLEAR_SKY.partition_point(|row| row.0 < sun_height);
    let next = next.clamp(1, CLEAR_SKY.len() - 1);
    let (a, b) = (CLEAR_SKY[next - 1], CLEAR_SKY[next]);
    let t = ((sun_height - a.0) / (b.0 - a.0)).clamp(0.0, 1.0);
    Sky {
        sun_direction: Vec3::Y,
        sun_color: a.1.lerp(b.1, t) * PI,
        zenith: a.2.lerp(b.2, t),
        horizon: a.3.lerp(b.3, t),
        haze: a.4 + (b.4 - a.4) * t,
        fog: 0.0,
        exposure: 1.0,
        map: None,
        weather: Weather::default(),
        look: Look::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_have_names_and_keep_gray_as_bright_as_it_is() {
        assert_eq!(LOOKS[0].1, Look::default());
        for (name, look) in LOOKS {
            assert_eq!(look.name(), Some(name));
            let gray = look.balance().dot(Vec3::new(0.2126, 0.7152, 0.0722));
            assert!((gray - 1.0).abs() < 1e-5);
        }
        assert_eq!(Look::default().balance(), Vec3::ONE);
    }

    #[test]
    fn a_physical_sky_follows_the_sun() {
        let level = |height: f32| {
            let mut sun = Object::new(Shape::Sun);
            sun.set_sun(height, 40.0);
            let settings = SkySettings {
                source: SkySource::Physical,
                ..SkySettings::default()
            };
            let sky = scene_sky(&World::default(), Some(&sun), Some(&settings), false);
            let light = sky.sun_color * sky.sun_direction.y.max(0.0);
            (light, sky.irradiance()[2] + light * sky.haze)
        };
        let ((day, day_sky), (evening, evening_sky)) = (level(50.0), level(4.0));
        // By day the sun gives far more light than the sky, and in the evening less, and redder.
        assert!(day.y > 4.0 * day_sky.y && evening.y < evening_sky.y);
        assert_eq!(clear_sky(-20.0).zenith, clear_sky(-10.0).zenith);
        assert_eq!(clear_sky(95.0).zenith, clear_sky(90.0).zenith);
    }

    #[test]
    fn without_a_sun_or_a_sky_there_is_no_light_from_them() {
        let sky = scene_sky(&World::default(), None, None, false);
        assert_eq!([sky.sun_color, sky.zenith, sky.horizon], [Vec3::ZERO; 3]);
    }

    #[test]
    fn a_sun_points_where_it_is_told_to() {
        let mut sun = Object::new(Shape::Sun);
        for (height, around) in [(45.0, 40.0), (-10.0, 300.0), (80.0, 0.5)] {
            sun.set_sun(height, around);
            let (up, turned) = sun.sun();
            assert!((up - height).abs() < 0.01 && (turned - around).abs() < 0.01);
        }
    }

    #[test]
    fn lighting_becomes_a_sun_and_a_sky_and_back() {
        let lighting = Lighting {
            sun_height: 20.0,
            sun_strength: 2.0,
            ..Lighting::default()
        };
        let [sun, sky] = lighting.objects();
        let found = scene_sky(&lighting.world(), Some(&sun), sky.sky.as_ref(), false);
        let back = Lighting::from_sky(&found);
        assert!((back.sun_height - 20.0).abs() < 0.01 && (back.sun_strength - 2.0).abs() < 0.01);
    }
}
