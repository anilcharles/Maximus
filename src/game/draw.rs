//! Tells the renderer what the things in a game look like. This is the only place where games and the
//! renderer meet: it gives each entity with a `Model` the components that `simulation` copies.

use std::{collections::HashMap, path::Path};

use bevy_ecs::{prelude::*, schedule::IntoScheduleConfigs};
use glam::{Mat4, Vec3, vec3};

use super::{
    files,
    prefabs::{self, Look, Model, PointLight, Transform},
    steps::Steps,
};
use crate::{
    camera::Camera,
    document::{Library, Object, Shape, World as Sky},
    scene::{Images, Material, Scene},
    simulation::{self, Lamp, Materials, Place, Simulation},
};

/// The first limit for the materials in the list.
const MATERIALS: usize = 4096;

/// A part of something that is drawn.
#[derive(Clone)]
struct Part {
    mesh: usize,
    /// Where it is in there.
    place: Mat4,
    /// Its material if it has its own, and where that is in the list once it was needed.
    own: Option<Material>,
    listed: Option<usize>,
}

impl Part {
    fn new(mesh: usize, place: Mat4, own: Option<Material>) -> Self {
        Self {
            mesh,
            place,
            own,
            listed: None,
        }
    }
}

/// All meshes that the game has used so far, and which of them each model is made of.
#[derive(Resource)]
pub struct Drawer {
    library: Library,
    looks: HashMap<Look, Vec<Part>>,
    materials: HashMap<[u32; 6], usize>,
    /// How many materials there can be before all are made again.
    limit: usize,
    /// They were just cleared.
    cleared: bool,
    /// True if there are meshes that the renderer doesn't know yet.
    pub new_meshes: bool,
}

/// The first part is drawn by the entity itself, and each other one by an entity of its own.
#[derive(Component)]
struct Parts {
    first: Mat4,
    others: Vec<(Entity, Mat4)>,
}

impl Drawer {
    pub fn new() -> Self {
        Self {
            library: Library::new(),
            looks: HashMap::new(),
            materials: HashMap::new(),
            limit: MATERIALS,
            cleared: false,
            new_meshes: true,
        }
    }

    /// The meshes and images, without any objects: those are in the ECS.
    pub fn scene(&self) -> Scene {
        let (meshes, images) = self.library.contents();
        let sky = Sky::default().sky();
        let camera = |_| Camera::new(vec3(3.0, 3.0, 5.0), Vec3::ZERO);
        let mut scene = Scene::new("game", move |_| sky, camera);
        scene.meshes = meshes.to_vec();
        scene.images = images.to_vec();
        scene
    }

    /// The parts of a model, which is read the first time.
    fn parts(&mut self, look: &Look) -> &mut [Part] {
        if !self.looks.contains_key(look) {
            let known = self.library.contents().0.len();
            let parts = load(&mut self.library, look);
            self.new_meshes |= self.library.contents().0.len() != known;
            self.looks.insert(look.clone(), parts);
        }
        self.looks.get_mut(look).expect("it was just added")
    }

    /// Where the material is in the list. Entities that look alike share one.
    fn material(&mut self, material: &prefabs::Material, list: &mut ResMut<Materials>) -> usize {
        let [red, green, blue] = material.color.map(f32::to_bits);
        let metallic = u32::from(material.metallic);
        let rest = [material.roughness, material.glow].map(f32::to_bits);
        let key = [red, green, blue, metallic, rest[0], rest[1]];
        *self.materials.entry(key).or_insert_with(|| {
            list.0.push(Material {
                color: material.color.into(),
                roughness: material.roughness,
                metallic: metallic as f32,
                emission: material.glow,
                images: Images::NONE,
            });
            list.0.len() - 1
        })
    }
}

/// Brings what is drawn up to date with the game.
pub struct Drawing {
    steps: Steps,
    sky: Option<Sky>,
}

impl Drawing {
    pub fn new(simulation: &mut Simulation) -> Self {
        let drawer = Drawer::new();
        simulation.world().insert_resource(drawer);
        let mut steps = Steps::default();
        steps.add(forget_materials.into_configs());
        steps.add(hide_removed.into_configs());
        steps.add(show_changed.into_configs());
        steps.add(place.into_configs());
        steps.add(shine.into_configs());
        steps.add(stop_shining.into_configs());
        Self { steps, sky: None }
    }

    pub fn update(&mut self, simulation: &mut Simulation) {
        self.steps.run(simulation.world());
        let sky = simulation.world().get_resource::<Sky>();
        if sky != self.sky.as_ref() {
            self.sky = sky.cloned();
            simulation.set_sky(self.sky.clone().unwrap_or_default().sky());
        }
    }
}

/// A color that changes in every frame leaves many materials behind. Once there are too many, they
/// are all made again.
fn forget_materials(
    mut drawer: ResMut<Drawer>,
    mut materials: ResMut<Materials>,
    mut models: Query<&mut Model>,
) {
    if materials.0.len() > drawer.limit {
        materials.0.clear();
        drawer.cleared = true;
        drawer.materials.clear();
        for part in drawer.looks.values_mut().flatten() {
            part.listed = None;
        }
        for mut model in &mut models {
            model.set_changed();
        }
    }
}

fn hide_removed(shown: Query<(Entity, &Parts), Without<Model>>, mut world: Commands) {
    for (entity, parts) in &shown {
        for (other, _) in &parts.others {
            world.entity(*other).try_despawn();
        }
        let mut entity = world.entity(entity);
        entity.try_remove::<(Parts, simulation::Shape, simulation::Slot, Place)>();
    }
}

type Looks = (
    Entity,
    &'static Model,
    Option<&'static prefabs::Material>,
    Option<&'static Parts>,
);
type Changes = Or<(Changed<Model>, Changed<prefabs::Material>)>;

fn show_changed(
    mut drawer: ResMut<Drawer>,
    mut materials: ResMut<Materials>,
    models: Query<Looks, Changes>,
    mut world: Commands,
) {
    for (entity, model, material, shown) in &models {
        for (other, _) in shown.iter().flat_map(|parts| &parts.others) {
            world.entity(*other).try_despawn();
        }
        let material = material.copied().unwrap_or_default();
        let mut plain = None;
        let count = drawer.parts(&model.0).len();
        let mut parts = Vec::with_capacity(count);
        for index in 0..count {
            let Part {
                mesh,
                place,
                own,
                listed,
            } = drawer.parts(&model.0)[index].clone();
            let material = match (own, listed) {
                (None, _) => {
                    *plain.get_or_insert_with(|| drawer.material(&material, &mut materials))
                }
                (Some(_), Some(listed)) => listed,
                (Some(own), None) => {
                    materials.0.push(own);
                    let listed = materials.0.len() - 1;
                    drawer.parts(&model.0)[index].listed = Some(listed);
                    listed
                }
            };
            parts.push((simulation::Shape { mesh, material }, place));
        }
        let mut parts = parts.into_iter();
        let Some((shape, first)) = parts.next() else {
            let mut entity = world.entity(entity);
            entity.remove::<(Parts, simulation::Shape, simulation::Slot, Place)>();
            continue;
        };
        let others = parts.map(|(shape, place)| {
            // It goes when the entity goes.
            let part = world.spawn((shape, ChildOf(entity)));
            (part.id(), place)
        });
        let others = others.collect();
        let parts = Parts { first, others };
        world.entity(entity).insert((shape, parts));
    }
    if std::mem::take(&mut drawer.cleared) {
        // What is in use now has to fit, or they would be made again in every frame.
        drawer.limit = MATERIALS.max(materials.0.len() * 2);
    }
}

type Moved = Or<(Changed<Transform>, Changed<Parts>)>;

fn place(
    mut moved: Query<(&Transform, &Parts, &mut Place), Moved>,
    mut others: Query<&mut Place, Without<Parts>>,
) {
    for (transform, parts, mut place) in &mut moved {
        let matrix = transform.matrix();
        place.0 = matrix * parts.first;
        for (other, part) in &parts.others {
            if let Ok(mut place) = others.get_mut(*other) {
                place.0 = matrix * *part;
            }
        }
    }
}

type Relit = Or<(Changed<Transform>, Changed<PointLight>)>;

fn shine(lights: Query<(Entity, &Transform, &PointLight), Relit>, mut world: Commands) {
    for (entity, transform, light) in &lights {
        world.entity(entity).insert(Lamp {
            position: transform.position,
            color: Vec3::from(light.color) * light.brightness / 100.0,
            range: light.reach,
        });
    }
}

fn stop_shining(lights: Query<Entity, (With<Lamp>, Without<PointLight>)>, mut world: Commands) {
    for entity in &lights {
        world.entity(entity).remove::<Lamp>();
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

fn load(library: &mut Library, look: &Look) -> Vec<Part> {
    match look {
        Look::Shape(shape) | Look::EditorShape(shape) => {
            let bark = Material::plain([0.16, 0.10, 0.065], 0.9);
            // In the renderer these have a radius of 1.
            let size = match shape {
                _ if matches!(look, Look::EditorShape(_)) => Vec3::ONE,
                Shape::Sphere | Shape::Lamp | Shape::Rock => Vec3::splat(0.5),
                Shape::Post => vec3(0.5, 1.0, 0.5),
                _ => Vec3::ONE,
            };
            let parts = library.parts(&Object::new(*shape)).iter().enumerate();
            let place = Mat4::from_scale(size);
            parts
                .map(|(index, (mesh, _))| Part::new(*mesh, place, (index > 0).then_some(bark)))
                .collect()
        }
        Look::File(path, piece) => load_file(library, path, *piece).unwrap_or_else(|error| {
            eprintln!(
                "error: could not show {}: {error}\n\
                 help: a pink cube stands in for it. Paths start at the folder with Cargo.toml",
                path.display()
            );
            let pink = Material::plain([1.0, 0.0, 0.6], 0.6);
            let cube = library.parts(&Object::new(Shape::Cube)).iter();
            cube.map(|(mesh, _)| Part::new(*mesh, Mat4::IDENTITY, Some(pink)))
                .collect()
        }),
    }
}

fn load_file(
    library: &mut Library,
    path: &Path,
    piece: Option<usize>,
) -> Result<Vec<Part>, String> {
    let (objects, notes) = library.import(&files::find(path))?;
    for note in notes {
        log::warn!("{}: {note}", path.display());
    }
    let mut found = Vec::new();
    for object in &objects {
        if piece.is_some_and(|piece| object.piece != piece) {
            continue;
        }
        // A piece of its own is where its entity is.
        let place = match piece {
            Some(_) => Mat4::IDENTITY,
            None => object.transform(),
        };
        let parts = library.parts(object).iter();
        found.extend(parts.map(|(mesh, material)| Part::new(*mesh, place, *material)));
    }
    match (found.is_empty(), piece) {
        (false, _) => Ok(found),
        (true, None) => Err("there is nothing in it to draw".into()),
        (true, Some(piece)) => Err(format!("it has no piece {piece} any more")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::Game;

    /// The positions and materials of everything that is drawn.
    fn drawn(game: &mut Game) -> Vec<(Vec3, Material)> {
        game.advance(0.1);
        game.draw();
        let copy = game.simulation.snapshot();
        let objects = copy.objects.iter();
        let mut drawn: Vec<_> = objects
            .map(|object| {
                let place = object.model.w_axis.truncate();
                (place, copy.materials[object.material])
            })
            .collect();
        drawn.sort_by(|(a, _), (b, _)| a.x.total_cmp(&b.x));
        drawn
    }

    fn red() -> prefabs::Material {
        prefabs::Material::color(1.0, 0.0, 0.0)
    }

    #[test]
    fn the_renderer_sees_every_change() {
        let mut game = Game::new("test");
        let cube = (Model::cube(), Transform::at(1.0, 0.0, 0.0));
        let cube = game.world().spawn(cube).id();
        let ball = (Model::sphere(), red(), Transform::at(2.0, 0.0, 0.0));
        let ball = game.world().spawn(ball).id();
        let seen = drawn(&mut game);
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[1].1.color, Vec3::X);

        game.world().get_mut::<Transform>(cube).unwrap().position.x = 3.0;
        game.world().entity_mut(cube).insert(red());
        let seen = drawn(&mut game);
        assert_eq!(seen[1].0, Vec3::X * 3.0);
        assert_eq!(seen[1].1.color, Vec3::X);

        game.world().entity_mut(cube).remove::<Model>();
        assert_eq!(drawn(&mut game).len(), 1);
        game.world().despawn(ball);
        assert_eq!(drawn(&mut game).len(), 0);
        game.world().entity_mut(cube).insert(Model::cube());
        assert_eq!(drawn(&mut game).len(), 1);
    }

    #[test]
    fn without_a_material_it_is_gray_again() {
        let mut game = Game::new("test");
        let cube = game.world().spawn((Model::cube(), red())).id();
        assert_eq!(drawn(&mut game)[0].1.color, Vec3::X);
        game.world().entity_mut(cube).remove::<prefabs::Material>();
        assert_eq!(drawn(&mut game)[0].1.color, Vec3::splat(0.6));
    }

    #[test]
    fn shapes_from_the_editor_keep_their_size() {
        let mut library = Library::new();
        let mut size = |look| load(&mut library, &look)[0].place.x_axis.x;
        assert_eq!(size(Look::Shape(Shape::Sphere)), 0.5);
        assert_eq!(size(Look::EditorShape(Shape::Sphere)), 1.0);
    }

    #[test]
    fn many_materials_are_not_made_again_in_every_frame() {
        let mut game = Game::new("test");
        for index in 0..5_000 {
            let color = prefabs::Material::color(index as f32 / 5_000.0, 0.0, 0.0);
            game.world().spawn((Model::cube(), color));
        }
        // The one that is too much is only noticed in the frame after.
        for _ in 0..3 {
            drawn(&mut game);
        }
        let world = game.simulation.world();
        assert!(world.resource::<Drawer>().limit >= 5_000);
        let before = world.resource_ref::<Materials>().last_changed();
        drawn(&mut game);
        let world = game.simulation.world();
        assert_eq!(world.resource_ref::<Materials>().last_changed(), before);
    }

    #[test]
    fn a_tree_is_drawn_and_removed_as_a_whole() {
        let mut game = Game::new("test");
        let tree = game
            .world()
            .spawn((Model::tree(), Transform::at(4.0, 0.0, 0.0)));
        let tree = tree.id();
        let seen = drawn(&mut game);
        assert_eq!(seen.len(), 2);
        assert!(seen.iter().all(|(place, _)| place.x == 4.0));
        game.world().get_mut::<Transform>(tree).unwrap().position.x = 5.0;
        assert!(drawn(&mut game).iter().all(|(place, _)| place.x == 5.0));
        game.world().entity_mut(tree).insert(Model::cube());
        assert_eq!(drawn(&mut game).len(), 1);
        game.world().entity_mut(tree).insert(Model::tree());
        assert_eq!(drawn(&mut game).len(), 2);
        game.world().despawn(tree);
        assert_eq!(drawn(&mut game).len(), 0);
    }

    #[test]
    fn a_color_that_always_changes_does_not_fill_the_memory() {
        let mut game = Game::new("test");
        let cube = game.world().spawn(Model::cube()).id();
        for step in 0..10_000 {
            let mut material = red();
            material.glow = step as f32;
            game.world().entity_mut(cube).insert(material);
            game.draw();
        }
        assert!(game.simulation.snapshot().materials.len() <= 4097);
        assert_eq!(drawn(&mut game)[0].1.emission, 9999.0);
    }

    #[test]
    fn lights_come_and_go() {
        let mut game = Game::new("test");
        let lamp = game.world().spawn(PointLight::new(800.0)).id();
        drawn(&mut game);
        let lamps = &game.simulation.snapshot().lamps;
        assert_eq!(lamps.len(), 1);
        assert_eq!(lamps[0].position, Vec3::Y * 3.0);
        game.world().entity_mut(lamp).remove::<PointLight>();
        drawn(&mut game);
        assert!(game.simulation.snapshot().lamps.is_empty());
    }

    #[test]
    fn a_missing_model_is_a_pink_cube() {
        let parts = load(&mut Library::new(), &Look::File("nowhere.glb".into(), None));
        assert_eq!(parts.len(), 1);
        assert!(parts[0].own.is_some());
    }
}
