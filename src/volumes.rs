//! Post process volumes: boxes in which the fog, the exposure, the look or the echo is different. They
//! change softly as the camera comes near. As in other engines, it only counts where the camera is.

use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

use crate::{
    procedural::HALF_BOX,
    sky::{LOOKS, Look},
    sounds::{Echo, PART},
};

/// The limits of the numbers. The inspector and the AI tools have the same.
pub const PRIORITY: [f32; 2] = [0.0, 100.0];
pub const BLEND: [f32; 2] = [0.0, 500.0];
pub const WEIGHT: [f32; 2] = [0.0, 1.0];
pub const FOG: [f32; 2] = [0.0, 0.5];
pub const EXPOSURE: [f32; 2] = [0.05, 10.0];

/// What a `Shape::Volume` changes. What is not set stays as the World tab has it.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct VolumeSettings {
    /// It counts everywhere, whatever its box is.
    pub everywhere: bool,
    /// Where volumes overlap, one with more goes over one with less.
    pub priority: f32,
    /// How far outside of its box it begins to count, in meters.
    pub blend: f32,
    /// How much it counts inside, from 0 to 1.
    pub weight: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fog: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exposure: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub look: Option<Look>,
    /// How it gives sounds back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub echo: Option<Echo>,
    /// How much its walls muffle what is heard from outside, from 0 to 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outside: Option<f32>,
}

impl Default for VolumeSettings {
    fn default() -> Self {
        Self {
            everywhere: false,
            priority: 0.0,
            blend: 5.0,
            weight: 1.0,
            fog: None,
            exposure: None,
            // So that a new one can be seen.
            look: Some(LOOKS[2].1),
            echo: None,
            outside: None,
        }
    }
}

impl VolumeSettings {
    /// Says what is wrong with it, if it can't be used.
    pub fn check(&self) -> Result<(), String> {
        let within = |value: f32, [low, high]: [f32; 2]| (low..=high).contains(&value);
        let is_right = within(self.priority, PRIORITY)
            && within(self.blend, BLEND)
            && within(self.weight, WEIGHT)
            && self.fog.is_none_or(|fog| within(fog, FOG))
            && self
                .exposure
                .is_none_or(|exposure| within(exposure, EXPOSURE))
            && self.look.is_none_or(|look| look.is_possible())
            && self.echo.is_none_or(|echo| echo.is_possible())
            && self.outside.is_none_or(|outside| within(outside, PART));
        match is_right {
            true => Ok(()),
            false => Err("has a volume with a number that is too large or too small".into()),
        }
    }
}

/// A volume of a scene.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Volume {
    /// Where its box is, which has sides of 1 before this.
    pub transform: Mat4,
    pub settings: VolumeSettings,
}

impl Volume {
    /// How much it counts for a camera, from 0 to 1.
    pub fn weight_at(&self, camera: Vec3) -> f32 {
        let settings = &self.settings;
        if settings.everywhere {
            return settings.weight;
        }
        let inside = self.transform.inverse().transform_point3(camera);
        let nearest = inside.clamp(HALF_BOX[0], HALF_BOX[1]);
        if nearest == inside {
            return settings.weight;
        }
        // Exact for boxes that lie straight, whatever their sides are.
        let far = camera.distance(self.transform.transform_point3(nearest));
        let part = 1.0 - far / settings.blend.max(1e-3);
        let part = part.clamp(0.0, 1.0);
        settings.weight * part * part * (3.0 - 2.0 * part)
    }

    /// If a place is in its box.
    pub fn holds(&self, place: Vec3) -> bool {
        let inside = self.transform.inverse().transform_point3(place);
        self.settings.everywhere || inside == inside.clamp(HALF_BOX[0], HALF_BOX[1])
    }
}

/// What volumes can change of the picture.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mood {
    pub fog: f32,
    pub exposure: f32,
    pub look: Look,
    /// How much `Look::film_tone` counts, which only here can be in between.
    pub film_tone: f32,
}

impl Mood {
    /// With the volumes around a camera. They have to be in order of their priority.
    pub fn within(mut self, volumes: &[Volume], camera: Vec3) -> Self {
        for volume in volumes {
            let weight = volume.weight_at(camera);
            if weight <= 0.0 {
                continue;
            }
            let mix = |from: f32, to: f32| from + (to - from) * weight;
            let settings = &volume.settings;
            if let Some(fog) = settings.fog {
                self.fog = mix(self.fog, fog);
            }
            if let Some(exposure) = settings.exposure {
                // In even steps for the eye.
                self.exposure = mix(self.exposure.max(1e-4).ln(), exposure.ln()).exp();
            }
            if let Some(look) = settings.look {
                self.film_tone = mix(self.film_tone, f32::from(look.film_tone));
                self.look = self.look.mixed(&look, weight);
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mood() -> Mood {
        Mood {
            fog: 0.0,
            exposure: 1.0,
            look: Look::default(),
            film_tone: 0.0,
        }
    }

    fn volume(settings: VolumeSettings) -> Volume {
        let transform = Mat4::from_scale_rotation_translation(
            Vec3::new(10.0, 4.0, 10.0),
            glam::Quat::IDENTITY,
            Vec3::new(20.0, 2.0, 0.0),
        );
        Volume {
            transform,
            settings,
        }
    }

    #[test]
    fn it_begins_softly_outside_of_its_box() {
        let foggy = volume(VolumeSettings {
            fog: Some(0.2),
            blend: 4.0,
            ..VolumeSettings::default()
        });
        let fog = |x: f32| mood().within(&[foggy], Vec3::new(x, 2.0, 0.0)).fog;
        assert_eq!(fog(20.0), 0.2);
        assert_eq!(fog(15.0), 0.2);
        assert!((fog(13.0) - 0.1).abs() < 1e-5);
        assert_eq!(fog(10.0), 0.0);
        let look = mood().within(&[foggy], Vec3::new(20.0, 2.0, 0.0));
        assert_eq!((look.look, look.film_tone), (LOOKS[2].1, 1.0));
    }

    #[test]
    fn the_last_one_goes_over_the_others_and_only_changes_what_it_sets() {
        let base = volume(VolumeSettings {
            everywhere: true,
            fog: Some(0.1),
            exposure: Some(4.0),
            look: None,
            ..VolumeSettings::default()
        });
        let cave = volume(VolumeSettings {
            exposure: Some(1.0),
            weight: 0.5,
            look: None,
            ..VolumeSettings::default()
        });
        let inside = mood().within(&[base, cave], Vec3::new(20.0, 2.0, 0.0));
        assert!((inside.exposure - 2.0).abs() < 1e-4 && inside.fog == 0.1);
        let outside = mood().within(&[base, cave], Vec3::ZERO);
        assert!((outside.exposure - 4.0).abs() < 1e-4);
        assert_eq!(outside.look, Look::default());
    }

    #[test]
    fn wrong_numbers_are_refused() {
        assert_eq!(VolumeSettings::default().check(), Ok(()));
        let wrong = VolumeSettings {
            exposure: Some(0.0),
            ..VolumeSettings::default()
        };
        assert!(wrong.check().is_err());
    }

    #[test]
    fn impossible_looks_are_refused() {
        let with = |contrast| VolumeSettings {
            look: Some(Look {
                contrast,
                ..Look::default()
            }),
            ..VolumeSettings::default()
        };
        assert!(with(1.2).check().is_ok());
        assert!(with(-1.0).check().is_err() && with(f32::NAN).check().is_err());
    }
}
