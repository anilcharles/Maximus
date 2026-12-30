//! Common things that a game can add with one line, and what they are made of.

use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use bevy_ecs::{lifecycle::HookContext, prelude::*, world::DeferredWorld};
use glam::{Mat3, Mat4, Quat, Vec2, Vec3, vec3};

use super::{Time, events::EventWriter, files, input::Input};
use crate::document::Shape;
use maximus_macros::Event;

/// Where something is, which way it is turned and how large it is. 1 is a meter, and y is up.
#[derive(Component, Clone, Copy, PartialEq, Debug)]
pub struct Transform {
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self::from_position(Vec3::ZERO)
    }
}

impl Transform {
    pub fn at(x: f32, y: f32, z: f32) -> Self {
        Self::from_position(vec3(x, y, z))
    }

    pub fn from_position(position: Vec3) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }

    /// The same, but this large along x, y and z.
    pub fn scaled(self, x: f32, y: f32, z: f32) -> Self {
        Self {
            scale: vec3(x, y, z),
            ..self
        }
    }

    /// Turns it around an upright line, by an angle in degrees.
    pub fn turn(&mut self, degrees: f32) {
        self.rotation = Quat::from_rotation_y(degrees.to_radians()) * self.rotation;
    }

    /// Turns it to face a point. It stays upright.
    pub fn face(&mut self, point: Vec3) {
        let along = (point - self.position).with_y(0.0);
        if let Some(along) = along.try_normalize() {
            self.rotation = Quat::from_rotation_y((-along.x).atan2(-along.z));
        }
    }

    /// The direction it faces, which is -z before it is turned.
    pub fn forward(&self) -> Vec3 {
        self.rotation * Vec3::NEG_Z
    }

    pub(super) fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.position)
    }
}

/// What something looks like: a shape, or a 3D model from a file. A sphere, a cube and a plane are
/// 1 wide.
#[derive(Component, Clone, PartialEq, Debug)]
#[require(Transform)]
pub struct Model(pub(super) Look);

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(super) enum Look {
    Shape(Shape),
    /// A shape as large as the editor shows it, where a sphere is 2 wide.
    EditorShape(Shape),
    /// A glTF file, and which of its pieces. Without a number, all of them.
    File(PathBuf, Option<usize>),
}

impl Model {
    /// A `.glb` or `.gltf` file, such as `"assets/soldier.glb"`.
    pub fn load(path: impl Into<PathBuf>) -> Self {
        Self(Look::File(path.into(), None))
    }

    pub fn cube() -> Self {
        Self(Look::Shape(Shape::Cube))
    }

    pub fn sphere() -> Self {
        Self(Look::Shape(Shape::Sphere))
    }

    /// A flat square that faces up. Scale it to make a floor.
    pub fn plane() -> Self {
        Self(Look::Shape(Shape::Plane))
    }

    pub fn torus() -> Self {
        Self(Look::Shape(Shape::Torus))
    }

    /// Upright, 1 high, and standing on its position.
    pub fn post() -> Self {
        Self(Look::Shape(Shape::Post))
    }

    pub fn rock() -> Self {
        Self(Look::Shape(Shape::Rock))
    }

    pub fn tree() -> Self {
        Self(Look::Shape(Shape::Tree))
    }
}

/// The color and surface of a shape. Models from files bring their own. Colors go from 0 to 1.
#[derive(Component, Clone, Copy, PartialEq, Debug)]
#[component(on_remove = show_again)]
pub struct Material {
    pub color: [f32; 3],
    /// From 0, like a mirror, to 1.
    pub roughness: f32,
    pub metallic: bool,
    /// How brightly it glows. This lights nothing else: that takes a `PointLight`.
    pub glow: f32,
}

/// Without its material, something looks different.
fn show_again(mut world: DeferredWorld, context: HookContext) {
    if let Some(mut model) = world.get_mut::<Model>(context.entity) {
        model.set_changed();
    }
}

impl Default for Material {
    fn default() -> Self {
        Self::color(0.6, 0.6, 0.6)
    }
}

impl Material {
    pub fn color(red: f32, green: f32, blue: f32) -> Self {
        Self {
            color: [red, green, blue],
            roughness: 0.6,
            metallic: false,
            glow: 0.0,
        }
    }

    pub fn metal(red: f32, green: f32, blue: f32) -> Self {
        Self {
            roughness: 0.3,
            metallic: true,
            ..Self::color(red, green, blue)
        }
    }

    pub fn glowing(red: f32, green: f32, blue: f32) -> Self {
        Self {
            glow: 4.0,
            ..Self::color(red, green, blue)
        }
    }
}

/// A lamp that shines in every direction.
#[derive(Component, Clone, Copy, PartialEq, Debug)]
#[require(Transform = Transform::at(0.0, 3.0, 0.0))]
pub struct PointLight {
    /// 800 is like a bright household bulb.
    pub brightness: f32,
    pub color: [f32; 3],
    /// It lights nothing further away than this.
    pub reach: f32,
}

impl PointLight {
    pub fn new(brightness: f32) -> Self {
        Self {
            brightness,
            color: [1.0, 0.85, 0.65],
            reach: 20.0,
        }
    }

    pub fn color(self, red: f32, green: f32, blue: f32) -> Self {
        Self {
            color: [red, green, blue],
            ..self
        }
    }
}

/// A sound that is heard from where the entity is, louder the closer the camera is. It starts when it
/// is added, and stops when it or its entity is removed. To start it again, insert it again.
///
/// ```
/// # use maximus::prelude::*;
/// fn explode(mut world: Commands) {
///     let bang = Sound::load("assets/bang.ogg").reach(60.0);
///     world.spawn((bang, Transform::at(3.0, 0.0, 0.0), RemoveAfter(2.0)));
/// }
/// # Game::new("test").on_start(explode).advance(0.1);
/// ```
#[derive(Component, Clone, Debug)]
#[require(Transform)]
#[component(on_insert = start_sound)]
pub struct Sound {
    /// From 0 to 1, as loud as the file.
    pub volume: f32,
    /// How far away it can still be heard, in meters.
    pub reach: f32,
    pub(super) file: PathBuf,
    pub(super) repeats: bool,
    /// Different each time that a sound is added.
    pub(super) number: u64,
}

impl Sound {
    /// A `.wav` or `.ogg` file, such as `"assets/bang.ogg"`.
    pub fn load(path: impl Into<PathBuf>) -> Self {
        Self {
            volume: 1.0,
            reach: 20.0,
            file: path.into(),
            repeats: false,
            number: 0,
        }
    }

    pub fn volume(self, volume: f32) -> Self {
        Self { volume, ..self }
    }

    pub fn reach(self, reach: f32) -> Self {
        Self { reach, ..self }
    }

    /// Equally loud wherever the camera is, such as music.
    pub fn everywhere(self) -> Self {
        self.reach(f32::INFINITY)
    }

    /// Starts from the beginning whenever it ends.
    pub fn repeating(self) -> Self {
        Self {
            repeats: true,
            ..self
        }
    }
}

fn start_sound(mut world: DeferredWorld, context: HookContext) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    if let Some(mut sound) = world.get_mut::<Sound>(context.entity) {
        sound.number = NEXT.fetch_add(1, Ordering::Relaxed);
        sound.file = files::find(&sound.file);
    }
}

/// Where the player looks from. Without one, the game is seen from a little above.
#[derive(Component, Clone, Copy, PartialEq, Debug)]
pub struct Camera {
    pub from: Vec3,
    pub to: Vec3,
    /// Stays this far away from the `Player`.
    pub following: Option<Vec3>,
}

impl Default for Camera {
    fn default() -> Self {
        Self::at(3.0, 3.0, 5.0)
    }
}

impl Camera {
    /// Looks at the middle of the world.
    pub fn at(x: f32, y: f32, z: f32) -> Self {
        Self {
            from: vec3(x, y, z),
            to: Vec3::ZERO,
            following: None,
        }
    }

    pub fn looking_at(self, x: f32, y: f32, z: f32) -> Self {
        Self {
            to: vec3(x, y, z),
            ..self
        }
    }

    /// Follows the `Player`, from this far to the right, above and behind.
    pub fn following_player(right: f32, above: f32, behind: f32) -> Self {
        Self {
            following: Some(vec3(right, above, behind)),
            ..Self::at(right, above, behind)
        }
    }
}

/// How fast something moves, in meters per second. The engine moves it.
#[derive(Component, Clone, Copy, PartialEq, Debug, Default)]
#[require(Transform)]
pub struct Velocity(pub Vec3);

/// A ball around the middle of something that bullets can hit.
#[derive(Component, Clone, Copy, PartialEq, Debug)]
#[require(Transform)]
pub struct Collider {
    pub radius: f32,
}

impl Collider {
    pub fn ball(radius: f32) -> Self {
        Self { radius }
    }
}

impl Default for Collider {
    fn default() -> Self {
        Self::ball(0.5)
    }
}

/// Moves with W A S D or the arrow keys, as seen from the camera.
#[derive(Component, Clone, Copy, PartialEq, Debug)]
#[require(Transform)]
pub struct Walk {
    /// In meters per second.
    pub speed: f32,
}

/// Whom the player plays. On its own it is a cube that walks with W A S D and can be hit. Change any
/// of that by adding your own next to it, such as `(Player, Model::load("soldier.glb"))`.
#[derive(Component, Clone, Copy, Debug)]
#[require(
    Transform = Transform::at(0.0, 0.5, 0.0),
    Model = Model::cube(),
    Material = Material::color(0.1, 0.35, 0.9),
    Walk { speed: 5.0 },
    Collider
)]
pub struct Player;

/// Removes an entity after this many seconds.
#[derive(Component, Clone, Copy, Debug)]
pub struct RemoveAfter(pub f32);

/// Flies until it hits a `Collider`. Then it sends `Damage` and is gone.
#[derive(Component, Clone, Copy, Debug)]
#[require(
    Model = Model::sphere(),
    Material = Material::glowing(1.0, 0.7, 0.2),
    Velocity,
    RemoveAfter(3.0)
)]
pub struct Bullet {
    pub damage: f32,
    /// Who fired it, whom it never hits.
    pub shooter: Entity,
}

impl Bullet {
    /// A bullet that flies from here at this velocity.
    ///
    /// ```
    /// # use maximus::prelude::*;
    /// fn shoot(input: Res<Input>, players: Query<(Entity, &Transform), With<Player>>, mut world: Commands) {
    ///     for (player, at) in &players {
    ///         if input.just_pressed(Key::Space) {
    ///             world.spawn(Bullet::fire(player, at.position, at.forward() * 30.0, 10.0));
    ///         }
    ///     }
    /// }
    /// # Game::new("test").on_update(shoot).advance(0.1);
    /// ```
    pub fn fire(shooter: Entity, from: Vec3, velocity: Vec3, damage: f32) -> impl Bundle {
        let transform = Transform::from_position(from).scaled(0.2, 0.2, 0.2);
        (Self { damage, shooter }, transform, Velocity(velocity))
    }
}

/// Something was hit. The engine sends this for a `Bullet`, and a game can send it too. What it does
/// is up to the game.
#[derive(Event, Clone, Copy, Debug)]
pub struct Damage {
    pub target: Entity,
    pub amount: f32,
}

/// Where a text is on the screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Place {
    #[default]
    TopLeft,
    Top,
    TopRight,
    Center,
    BottomLeft,
    Bottom,
    BottomRight,
}

/// A text on the screen. Several texts in one place are shown below each other.
///
/// ```
/// # use maximus::prelude::*;
/// # Game::new("test").on_start(|mut world: Commands| {
/// world.spawn(Text::new("You won").at(Place::Center).size(60.0));
/// # }).advance(0.1);
/// ```
#[derive(Component, Clone, PartialEq, Debug)]
pub struct Text {
    pub text: String,
    pub place: Place,
    pub size: f32,
    pub color: [f32; 3],
}

impl Text {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            place: Place::default(),
            size: 24.0,
            color: [1.0; 3],
        }
    }

    pub fn at(self, place: Place) -> Self {
        Self { place, ..self }
    }

    pub fn size(self, size: f32) -> Self {
        Self { size, ..self }
    }

    pub fn color(self, red: f32, green: f32, blue: f32) -> Self {
        Self {
            color: [red, green, blue],
            ..self
        }
    }
}

pub(super) fn walk(
    input: Res<Input>,
    time: Res<Time>,
    cameras: Query<&Camera>,
    mut walkers: Query<(&Walk, &mut Transform)>,
) {
    let Vec2 { x, y } = input.direction();
    if x == 0.0 && y == 0.0 {
        return;
    }
    let forward = cameras.iter().last().map(|camera| camera.to - camera.from);
    let forward = forward.and_then(|along| along.with_y(0.0).try_normalize());
    let forward = forward.unwrap_or(Vec3::NEG_Z);
    let direction = forward.cross(Vec3::Y) * x + forward * y;
    for (walk, mut transform) in &mut walkers {
        transform.position += direction * walk.speed * time.delta();
        transform.rotation = Quat::from_mat3(&Mat3::from_cols(
            direction.normalize().cross(Vec3::Y),
            Vec3::Y,
            -direction.normalize(),
        ));
    }
}

/// Moves bullets, and looks for what is on their way, so that a fast one doesn't skip anything.
pub(super) fn fly(
    time: Res<Time>,
    mut bullets: Query<(Entity, &Bullet, &Velocity, &mut Transform)>,
    targets: Query<(Entity, &Transform, &Collider), Without<Bullet>>,
    mut damage: EventWriter<Damage>,
    mut world: Commands,
) {
    for (entity, bullet, velocity, mut transform) in &mut bullets {
        let from = transform.position;
        let way = velocity.0 * time.delta();
        let size = transform.scale.max_element() / 2.0;
        let mut nearest = None;
        for (target, place, collider) in &targets {
            let reach = collider.radius + size;
            let Some(part) = first_touch(from - place.position, way, reach) else {
                continue;
            };
            if target != bullet.shooter && nearest.is_none_or(|(known, _)| part < known) {
                nearest = Some((part, target));
            }
        }
        transform.position += way * nearest.map_or(1.0, |(part, _)| part);
        if let Some((_, target)) = nearest {
            let amount = bullet.damage;
            damage.send(Damage { target, amount });
            world.entity(entity).despawn();
        }
    }
}

/// How much of `way` something can go, from 0 to 1, until it is `reach` away from the middle.
fn first_touch(from: Vec3, way: Vec3, reach: f32) -> Option<f32> {
    let outside = from.length_squared() - reach * reach;
    if outside <= 0.0 {
        return Some(0.0);
    }
    let towards = -from.dot(way);
    let length = way.length_squared();
    let inside = towards * towards - length * outside;
    if towards <= 0.0 || inside < 0.0 {
        return None;
    }
    let part = (towards - inside.sqrt()) / length;
    (part <= 1.0).then_some(part)
}

pub(super) fn drift(
    time: Res<Time>,
    mut moving: Query<(&Velocity, &mut Transform), Without<Bullet>>,
) {
    for (velocity, mut transform) in &mut moving {
        transform.position += velocity.0 * time.delta();
    }
}

pub(super) fn remove_old(
    time: Res<Time>,
    mut old: Query<(Entity, &mut RemoveAfter)>,
    mut world: Commands,
) {
    for (entity, mut left) in &mut old {
        left.0 -= time.delta();
        if left.0 <= 0.0 {
            world.entity(entity).try_despawn();
        }
    }
}

pub(super) fn follow(players: Query<&Transform, With<Player>>, mut cameras: Query<&mut Camera>) {
    let Some(player) = players.iter().next() else {
        return;
    };
    for mut camera in &mut cameras {
        if let Some(offset) = camera.following {
            camera.from = player.position + offset;
            camera.to = player.position;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Game;

    #[test]
    fn a_fast_bullet_skips_nothing() {
        let touch = |from, way| first_touch(from, way, 0.5);
        assert_eq!(touch(Vec3::X * 10.0, Vec3::X * -100.0), Some(0.095));
        assert_eq!(touch(Vec3::X * 10.0, Vec3::X * 100.0), None);
        assert_eq!(touch(Vec3::X * 10.0, Vec3::X * -5.0), None);
        assert_eq!(touch(Vec3::X * 0.1, Vec3::X), Some(0.0));
        assert_eq!(touch(Vec3::new(10.0, 1.0, 0.0), Vec3::X * -100.0), None);
    }

    #[test]
    fn a_sound_that_is_added_again_starts_again() {
        let mut game = Game::new("test");
        let world = game.world();
        let entity = world.spawn(Sound::load("a.ogg")).id();
        let number = |world: &World| world.get::<Sound>(entity).unwrap().number;
        let first = number(world);
        world.get_mut::<Sound>(entity).unwrap().volume = 0.5;
        assert_eq!(number(world), first);
        world.entity_mut(entity).insert(Sound::load("a.ogg"));
        assert_ne!(number(world), first);
    }

    #[test]
    fn it_faces_what_it_should() {
        let mut transform = Transform::default();
        for point in [Vec3::X, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Z] {
            transform.face(point);
            assert!(transform.forward().abs_diff_eq(point, 1e-5), "{point}");
        }
        transform.rotation = Quat::IDENTITY;
        transform.turn(90.0);
        assert!(transform.forward().abs_diff_eq(Vec3::NEG_X, 1e-5));
    }
}
