//! Techniques that can't change the picture of a scene, such as fog where there is none. They are left
//! out, so that they cost no time, and the Render tab says why.

use crate::{
    scene::{Material, Scene, Sky},
    settings::Settings,
    sky::Look,
    voxels,
};

/// Rougher surfaces mirror nothing sharp. Must match `ROUGH` in reflections.wgsl.
const TOO_ROUGH: f32 = 0.65;

/// A technique, and what the scene lacks for it.
pub type Idle = (&'static str, &'static str);

/// What decides it and stays the same until the scene is edited. Looking through a large scene takes too
/// long for every frame.
#[derive(Default)]
pub struct Facts {
    has_lamps: bool,
    has_images: bool,
    has_detailed_leaves: bool,
    mirrors: bool,
    scatters: bool,
    pub sways: bool,
    /// Some place has its own fog.
    has_foggy_places: bool,
    /// Some place has its own look.
    has_looks: bool,
}

impl Facts {
    pub fn of(scene: &Scene) -> Self {
        // Nodes, images and keys can make a material anything.
        let may_mirror = |material: &Material| {
            let has_image = material.images.surface.is_some();
            material.graph > 0 || has_image || material.roughness < TOO_ROUGH
        };
        let changes = !scene.changing_materials.is_empty();
        Self {
            has_lamps: !scene.lights.is_empty(),
            has_images: !scene.images.is_empty(),
            has_detailed_leaves: !voxels::leaves(scene).is_empty(),
            // Puddles do.
            mirrors: changes || scene.graphs.weather || scene.materials.iter().any(may_mirror),
            scatters: changes || scene.graphs.scatters,
            sways: scene.objects.iter().any(|object| object.sway > 0.0),
            has_foggy_places: (scene.volumes.iter()).any(|volume| volume.settings.fog > Some(0.0)),
            has_looks: (scene.volumes.iter()).any(|volume| volume.settings.look.is_some()),
        }
    }

    /// The techniques that would do nothing now, whether they are on or off.
    pub fn idle(&self, sky: &Sky, settings: Settings, aperture: f32) -> Vec<Idle> {
        let on = |name| settings.has(name);
        let shines = sky.sun_color.max_element() > 0.0;
        let has_sunlight = on("sun") && shines;
        let has_lamplight = on("lights") && self.has_lamps;
        let has_lamp_maps = on("lampshadows") && !on("manylights");
        let has_maps = has_sunlight && on("shadows") || has_lamplight && has_lamp_maps;
        let no_sun = if shines {
            "Sun is off, so there is no sunlight to block."
        } else {
            "The sun gives no light in this scene now."
        };
        let no_lamps = if self.has_lamps {
            "Lamps is off, so no lamp gives light."
        } else {
            "There is no lamp in this scene. Add one from the Add menu."
        };
        let no_wind = if self.sways {
            "There is no wind in this scene. Raise Wind in the World tab."
        } else {
            "Nothing in this scene sways. Raise Sway of a plant."
        };
        let all = [
            ("sun", shines, no_sun),
            ("lights", self.has_lamps, no_lamps),
            ("shadows", has_sunlight, no_sun),
            ("virtualshadows", has_sunlight, no_sun),
            ("lampshadows", has_lamplight, no_lamps),
            ("manylights", has_lamplight, no_lamps),
            ("clusters", has_lamplight, no_lamps),
            (
                "contactshadows",
                has_maps,
                "It adds to Sun Shadows and Lamp Shadows, and neither has anything to do here.",
            ),
            (
                "gtao",
                on("sky") || on("gi"),
                "It darkens the light of Sky and Bounced Light, and both are off.",
            ),
            (
                "simpleleaves",
                self.has_detailed_leaves && !(on("manylights") && has_lamplight),
                if self.has_detailed_leaves {
                    "Many Lights is on, and its shadows need the real leaves."
                } else {
                    "No plant in this scene has leaves with holes or very many triangles."
                },
            ),
            (
                "reflections",
                self.mirrors,
                "Everything in this scene is too rough to mirror. Lower the Roughness of a material.",
            ),
            (
                "rayreflections",
                self.mirrors && on("reflections"),
                "It adds to Reflections, which are off or find nothing smooth in this scene.",
            ),
            (
                "subsurface",
                self.scatters,
                "Nothing in this scene is like skin or wax. Raise Scatter Radius of an object, or choose \
             the Shading Model Subsurface for a material.",
            ),
            (
                "volumetrics",
                sky.fog > 0.0 || self.has_foggy_places || sky.weather.clouds > 0.0,
                "This scene has no fog and no clouds. Raise Fog or Clouds in the World tab.",
            ),
            ("wind", self.sways && sky.weather.wind > 0.0, no_wind),
            (
                "depthoffield",
                aperture > 0.0,
                "The Aperture of this camera is 0, so everything is sharp.",
            ),
            (
                "film",
                sky.look != Look::default() || self.has_looks,
                "The Look of this scene is Plain. Choose Film, Warm or Bleak in the World tab.",
            ),
            (
                "virtualtexturing",
                self.has_images,
                "No material in this scene has an image.",
            ),
        ];
        (all.into_iter())
            .filter(|(_, works, _)| !works)
            .map(|(name, _, why)| (name, why))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        animation::Moves,
        document::{Document, Library, Object, Shape},
        scenes,
    };

    fn names(scene: &Scene, settings: &str) -> Vec<&'static str> {
        let (sky, _) = scene.sky_around(0.0, glam::Vec3::ZERO);
        let settings = Settings::parse(settings).unwrap();
        let idle = Facts::of(scene).idle(&sky, settings, 0.0);
        idle.into_iter().map(|(name, _)| name).collect()
    }

    #[test]
    fn what_a_scene_lacks_makes_techniques_idle() {
        let mut document = Document::default();
        document.world.fog = 0.0;
        document.objects.retain(|object| object.shape == Shape::Sun);
        document.add(vec![Object {
            roughness: 0.9,
            ..Object::new(Shape::Cube)
        }]);
        let idle = |document: &Document, settings: &str| {
            let scene = Library::new().scene(document, Moves::Nothing);
            names(&scene, settings)
        };
        let found = idle(&document, "cinematic");
        let lacking = [
            "lights",
            "lampshadows",
            "clusters",
            "reflections",
            "subsurface",
            "volumetrics",
            "wind",
            "film",
        ];
        for name in lacking {
            assert!(found.contains(&name), "{name}");
        }
        for name in ["sun", "shadows", "contactshadows", "gtao", "gi", "sky"] {
            assert!(!found.contains(&name), "{name}");
        }
        for name in ["shadows", "virtualshadows", "contactshadows"] {
            assert!(idle(&document, "cinematic-sun").contains(&name), "{name}");
        }
        assert!(idle(&document, "high-sky-gi").contains(&"gtao"));

        document.world.fog = 0.02;
        document.world.look.bloom = 0.3;
        document.add(vec![
            Object::new(Shape::Lamp),
            Object::new(Shape::Tree),
            Object {
                subsurface: 4.0,
                roughness: 0.2,
                ..Object::new(Shape::Sphere)
            },
        ]);
        let found = idle(&document, "cinematic");
        for name in lacking {
            assert!(!found.contains(&name), "{name}");
        }
    }

    #[test]
    fn every_idle_technique_is_known() {
        let scene = scenes::by_name("demo").unwrap();
        for name in names(&scene, "none") {
            assert!(Settings::bit(name).is_some(), "{name}");
        }
    }
}
