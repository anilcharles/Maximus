//! What the objects that come with each kind of code look like: see `Start::KINDS` in scripts.rs.

use glam::{Quat, Vec3, vec3};

use crate::{
    document::{Body, Object, Shape},
    scripts::Start,
    solid::{SMOOTH, SharedSolid, Solid},
};

/// How far the middle of a person is above their feet, in meters.
pub const HALF_FIGURE: f32 = 0.9;

/// A person, standing on `floor`.
pub fn person(name: &str, color: [f32; 3], floor: Vec3) -> Object {
    let mut figure = Object::new(Shape::Cube);
    figure.name = name.into();
    figure.mesh = Some(SharedSolid::new(walker()));
    figure.body = Body::Moving;
    figure.mass = 70.0;
    figure.color = color;
    figure.roughness = 0.5;
    figure.position = floor + Vec3::Y * HALF_FIGURE;
    figure
}

/// An object for a kind of code, standing on `floor`. It has no script yet.
pub fn figure(kind: Start, floor: Vec3) -> Object {
    let thing = |name: &str, shape, size: Vec3, color, up: f32| {
        let mut thing = Object::new(shape);
        thing.name = name.into();
        thing.scale = size;
        thing.color = color;
        thing.position = floor + Vec3::Y * up;
        thing
    };
    match kind {
        Start::Enemy => person("Enemy", [0.5, 0.1, 0.07], floor),
        Start::Character => person("Character", [0.16, 0.36, 0.14], floor),
        Start::Pickup => {
            let size = Vec3::splat(0.18);
            let mut coin = thing("Pickup", Shape::Torus, size, [0.9, 0.55, 0.1], 0.7);
            coin.roughness = 0.25;
            coin.metallic = true;
            coin.rotation.x = 90.0;
            coin
        }
        Start::Projectile => {
            let size = vec3(0.05, 0.05, 0.16);
            let mut shot = thing("Projectile", Shape::Sphere, size, [1.0, 0.5, 0.12], 1.0);
            shot.glow = 6.0;
            shot
        }
        Start::Door => {
            let size = vec3(1.4, 2.2, 0.15);
            let mut door = thing("Door", Shape::Cube, size, [0.2, 0.11, 0.05], 1.1);
            door.body = Body::Fixed;
            door
        }
        Start::Trigger | Start::Spawner => {
            let (name, size, color) = match kind {
                Start::Trigger => ("Trigger", vec3(3.0, 2.0, 3.0), [0.05, 0.55, 0.2]),
                _ => (
                    "Spawner",
                    vec3(0.7, 2.0 * HALF_FIGURE, 0.7),
                    [0.7, 0.12, 0.05],
                ),
            };
            let mut edges = thing(name, Shape::Cube, size, color, size.y * 0.5);
            edges.mesh = Some(SharedSolid::new(frame(size)));
            edges.glow = 1.0;
            edges
        }
        // These belong to objects of the person, or to none.
        Start::Script | Start::Game => thing("Object", Shape::Cube, Vec3::ONE, [0.5; 3], 0.5),
    }
}

/// The edges of a box, one meter in each direction. They are equally thick once it has this size.
fn frame(size: Vec3) -> Solid {
    const THICK: f32 = 0.04;
    let thick = Vec3::splat(THICK) / size;
    let mut solid = Solid {
        points: Vec::new(),
        faces: Vec::new(),
        smooth: SMOOTH,
    };
    for along in 0..3 {
        let [a, b] = [(along + 1) % 3, (along + 2) % 3];
        for corner in 0..4 {
            let mut low = Vec3::splat(-0.5);
            let mut high = Vec3::splat(0.5);
            for (axis, side) in [(a, corner % 2), (b, corner / 2)] {
                if side == 0 {
                    high[axis] = low[axis] + thick[axis];
                } else {
                    low[axis] = high[axis] - thick[axis];
                }
            }
            add_box(&mut solid, low, high);
        }
    }
    solid
}

fn add_box(solid: &mut Solid, low: Vec3, high: Vec3) {
    let first = solid.points.len() as u32;
    for z in [low.z, high.z] {
        for (x, y) in [
            (low.x, low.y),
            (high.x, low.y),
            (high.x, high.y),
            (low.x, high.y),
        ] {
            solid.points.push(vec3(x, y, z));
        }
    }
    let sides = [
        [3, 2, 1, 0],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let sides = sides.map(|side| side.map(|point| first + point).to_vec());
    solid.faces.extend(sides);
}

/// A simple figure, as high as a person. Its visor shows which way it looks.
fn walker() -> Solid {
    const SIDES: u32 = 24;
    const RINGS: u32 = 6;
    const RADIUS: f32 = 0.32;
    let mut points = Vec::new();
    let mut faces = Vec::new();
    // From the bottom to the top, both ends as half a ball.
    for ring in 0..=2 * RINGS + 1 {
        let is_top = ring > RINGS;
        let step = if is_top { ring - 1 } else { ring };
        let up = (step as f32 / RINGS as f32 - 1.0) * std::f32::consts::FRAC_PI_2;
        let middle = (HALF_FIGURE - RADIUS) * if is_top { 1.0 } else { -1.0 };
        for side in 0..SIDES {
            let around = side as f32 / SIDES as f32 * std::f32::consts::TAU;
            let out = Quat::from_rotation_y(around) * Vec3::Z * up.cos().max(0.02);
            points.push((out + Vec3::Y * up.sin()) * RADIUS + Vec3::Y * middle);
        }
    }
    let rings = 2 * RINGS + 2;
    for ring in 0..rings - 1 {
        for side in 0..SIDES {
            let next = (side + 1) % SIDES;
            let [a, b] = [side, next].map(|side| ring * SIDES + side);
            faces.push(vec![a, b, b + SIDES, a + SIDES]);
        }
    }
    faces.push((0..SIDES).rev().collect());
    faces.push((0..SIDES).map(|side| (rings - 1) * SIDES + side).collect());
    let mut solid = Solid {
        points,
        faces,
        smooth: SMOOTH,
    };
    // The visor, which reaches a little into the head.
    add_box(&mut solid, vec3(-0.2, 0.5, -0.4), vec3(0.2, 0.68, -0.15));
    solid
}
