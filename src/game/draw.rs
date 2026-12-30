//! Turns what is in the ECS into a scene for the renderer. This is the only place where games and the
//! renderer meet.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::{Mat4, Vec3, vec3};

use super::{
    files,
    prefabs::{self, Look, Model, PointLight, Transform},
};
use crate::{
    camera::Camera,
    document::{Library, Object, Shape, World as Sky},
    scene::{Images, Light, Material, Scene},
};

/// The least room for objects with the same mesh, and for lamps.
const ROOM: usize = 16;

/// A part of something that is drawn: a mesh, where it is in there, and its material if it has its own.
type Part = (usize, Mat4, Option<Material>);

pub struct Drawer {
    library: Library,
    looks: HashMap<Look, Vec<Part>>,
    /// How many objects there is room for, for each mesh. Making more room takes longer than to move
    /// what is there, so it is kept.
    room: Vec<usize>,
    lamps: usize,
}

impl Drawer {
    pub fn new() -> Self {
        Self {
            library: Library::new(),
            looks: HashMap::new(),
            room: Vec::new(),
            lamps: ROOM,
        }
    }

    /// Everything that can be seen right now.
    pub fn scene(&mut self, world: &mut World) -> Scene {
        let mut models = world.query::<(&Transform, &Model, Option<&prefabs::Material>)>();
        for (_, model, _) in models.iter(world) {
            if !self.looks.contains_key(&model.0) {
                let parts = load(&mut self.library, &model.0);
                self.looks.insert(model.0.clone(), parts);
            }
        }
        let (meshes, images) = self.library.contents();
        let mut objects = vec![Vec::new(); meshes.len()];
        for (transform, model, material) in models.iter(world) {
            let (matrix, material) = (transform.matrix(), plain(material));
            for (mesh, place, own) in &self.looks[&model.0] {
                objects[*mesh].push((matrix * *place, own.unwrap_or(material)));
            }
        }

        let sky = world.get_resource::<Sky>().cloned().unwrap_or_default();
        let camera = |_| Camera::new(vec3(3.0, 3.0, 5.0), Vec3::ZERO);
        let mut scene = Scene::new("game", move |_| sky.sky(), camera);
        scene.meshes = meshes.to_vec();
        scene.images = images.to_vec();
        self.room.resize(meshes.len(), 0);
        for (mesh, (mut objects, room)) in objects.into_iter().zip(&mut self.room).enumerate() {
            if objects.len() > *room {
                *room = objects.len().next_power_of_two().max(ROOM);
            }
            // What is not needed has no size, so nothing of it is drawn.
            objects.resize(*room, (Mat4::from_scale(Vec3::ZERO), plain(None)));
            for (matrix, material) in objects {
                let material = scene.material(material);
                scene.add(mesh, material, matrix);
            }
        }

        let mut lights = world.query::<(&Transform, &PointLight)>();
        let lights = lights.iter(world).map(|(transform, light)| Light {
            position: transform.position,
            color: Vec3::from(light.color) * light.brightness / 100.0,
            range: light.reach,
            motion: None,
            keys: None,
        });
        scene.lights = lights.collect();
        if scene.lights.len() > self.lamps {
            self.lamps = scene.lights.len().next_power_of_two();
        }
        let off = Light {
            position: Vec3::ZERO,
            color: Vec3::ZERO,
            range: 0.001,
            motion: None,
            keys: None,
        };
        scene.lights.resize(self.lamps, off);
        scene
    }
}

/// Where the game is seen from. The newest camera counts.
pub fn camera(world: &mut World) -> Camera {
    let mut cameras = world.query::<&prefabs::Camera>();
    let camera = cameras.iter(world).last().copied().unwrap_or_default();
    let along = camera.to - camera.from;
    // The renderer can't look at the point where it is.
    let to = if along.length_squared() > 1e-6 {
        camera.to
    } else {
        camera.from + Vec3::NEG_Z
    };
    Camera::new(camera.from, to)
}

fn plain(material: Option<&prefabs::Material>) -> Material {
    let material = material.copied().unwrap_or_default();
    Material {
        color: material.color.into(),
        roughness: material.roughness,
        metallic: f32::from(u8::from(material.metallic)),
        emission: material.glow,
        images: Images::NONE,
    }
}

fn load(library: &mut Library, look: &Look) -> Vec<Part> {
    match look {
        Look::Shape(shape) => {
            let bark = Material::plain([0.16, 0.10, 0.065], 0.9);
            // In the renderer these have a radius of 1.
            let size = match shape {
                Shape::Sphere | Shape::Lamp | Shape::Rock => Vec3::splat(0.5),
                Shape::Post => vec3(0.5, 1.0, 0.5),
                _ => Vec3::ONE,
            };
            let parts = library.parts(&Object::new(*shape)).iter().enumerate();
            parts
                .map(|(index, (mesh, _))| {
                    (*mesh, Mat4::from_scale(size), (index > 0).then_some(bark))
                })
                .collect()
        }
        Look::File(path, piece) => match library.import(&files::find(path)) {
            Ok((objects, notes)) => {
                for note in notes {
                    log::warn!("{}: {note}", path.display());
                }
                let wanted = objects
                    .iter()
                    .filter(|object| piece.is_none_or(|piece| object.piece == piece));
                let parts = wanted.flat_map(|object| {
                    // A piece of its own is where its entity is.
                    let place = match piece {
                        Some(_) => Mat4::IDENTITY,
                        None => object.transform(),
                    };
                    let parts = library.parts(object).iter();
                    parts.map(move |(mesh, material)| (*mesh, place, *material))
                });
                parts.collect()
            }
            Err(error) => {
                eprintln!(
                    "error: could not show {}: {error}\n\
                     help: a pink cube stands in for it. Paths start at the folder with Cargo.toml",
                    path.display()
                );
                let pink = Material::plain([1.0, 0.0, 0.6], 0.6);
                let cube = library.parts(&Object::new(Shape::Cube));
                cube.iter()
                    .map(|(mesh, _)| (*mesh, Mat4::IDENTITY, Some(pink)))
                    .collect()
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::Game;

    #[test]
    fn coming_and_going_needs_no_new_room() {
        let mut game = Game::new("test");
        let mut drawer = Drawer::new();
        let size = |scene: &Scene| {
            (
                scene.objects.len(),
                scene.materials.len(),
                scene.lights.len(),
            )
        };
        let cube = game.world().spawn(Model::cube()).id();
        let before = drawer.scene(game.world());
        game.world().spawn((Model::cube(), PointLight::new(800.0)));
        let more = drawer.scene(game.world());
        game.world().despawn(cube);
        let less = drawer.scene(game.world());
        assert_eq!(size(&before), size(&more));
        assert_eq!(size(&before), size(&less));
        let seen = |scene: &Scene| {
            let objects = scene.objects.iter();
            objects
                .filter(|object| object.transform.determinant() != 0.0)
                .count()
        };
        assert_eq!([seen(&before), seen(&more), seen(&less)], [1, 2, 1]);
    }

    #[test]
    fn a_missing_model_is_a_pink_cube() {
        let parts = load(&mut Library::new(), &Look::File("nowhere.glb".into(), None));
        assert_eq!(parts.len(), 1);
        assert!(parts[0].2.is_some());
    }
}
