//! The demo and the four scenes that techniques are measured in.

use std::f32::consts::{PI, TAU};

use glam::{Mat4, Quat, Vec3, vec3};

use crate::{
    camera::Camera,
    document::Shape,
    mesh,
    random::Random,
    scene::{Beam, Light, Material, Motion, Scene, Sky},
    sky::{Look, Weather},
};

type Builder = fn() -> Scene;

/// Every scene by name, with what is in it. They are examples in the editor.
pub const SCENES: [(&str, &str, Builder); 5] = [
    ("demo", "A spinning cube", demo),
    ("indoor", "Two rooms and a window", indoor),
    ("outdoor", "Trees, grass and rocks in the evening", outdoor),
    ("night", "160 lamps between houses", night),
    ("stress", "11,910 objects between high walls", stress),
];

/// The scenes to measure techniques in.
pub const TEST_SCENES: [&str; 4] = ["indoor", "outdoor", "night", "stress"];

pub fn exists(name: &str) -> bool {
    SCENES.iter().any(|(known, ..)| *known == name)
}

pub fn by_name(name: &str) -> Option<Scene> {
    let (_, _, build) = SCENES.iter().find(|(known, ..)| *known == name)?;
    Some(build())
}

/// What each mesh of a scene becomes when a copy of it is edited, in the order that the scene adds
/// them. The trunk of a tree comes with its crown.
pub fn shapes(name: &str) -> &'static [Option<Shape>] {
    const PLANE: Option<Shape> = Some(Shape::Plane);
    const CUBE: Option<Shape> = Some(Shape::Cube);
    const BALL: Option<Shape> = Some(Shape::Sphere);
    const RING: Option<Shape> = Some(Shape::Torus);
    const POST: Option<Shape> = Some(Shape::Post);
    const ROCK: Option<Shape> = Some(Shape::Rock);
    const TREE: Option<Shape> = Some(Shape::Tree);
    const GRASS: Option<Shape> = Some(Shape::Grass);
    match name {
        "demo" => &[CUBE, PLANE],
        "indoor" => &[CUBE, BALL, RING],
        "outdoor" => &[
            PLANE, None, TREE, None, TREE, None, TREE, None, TREE, ROCK, GRASS, GRASS, GRASS, GRASS,
        ],
        "night" => &[PLANE, CUBE, BALL, POST],
        "stress" => &[
            PLANE, CUBE, BALL, RING, ROCK, BALL, RING, ROCK, BALL, RING, ROCK, BALL, RING, ROCK,
        ],
        _ => &[],
    }
}

/// The name of a scene as people read it.
pub fn title(name: &str) -> String {
    let (first, rest) = name.split_at(1);
    first.to_uppercase() + rest
}

/// A small picture of a scene, to choose it by.
pub fn picture(name: &str) -> Option<egui::ColorImage> {
    let bytes: &[u8] = match name {
        "v8" => include_bytes!("../assets/examples/v8.png"),
        "demo" => include_bytes!("../assets/examples/demo.png"),
        "indoor" => include_bytes!("../assets/examples/indoor.png"),
        "outdoor" => include_bytes!("../assets/examples/outdoor.png"),
        "night" => include_bytes!("../assets/examples/night.png"),
        "stress" => include_bytes!("../assets/examples/stress.png"),
        _ => return None,
    };
    read_picture(bytes)
}

/// A small picture of a shape, for those that have one. `pictures_of_the_shapes` in renderer.rs
/// makes them.
pub fn shape_picture(shape: Shape) -> Option<egui::ColorImage> {
    let bytes: &[u8] = match shape {
        Shape::Plane => include_bytes!("../assets/shapes/plane.png"),
        Shape::Cube => include_bytes!("../assets/shapes/cube.png"),
        Shape::Sphere => include_bytes!("../assets/shapes/sphere.png"),
        Shape::Torus => include_bytes!("../assets/shapes/torus.png"),
        Shape::Post => include_bytes!("../assets/shapes/post.png"),
        Shape::Rock => include_bytes!("../assets/shapes/rock.png"),
        Shape::Tree => include_bytes!("../assets/shapes/tree.png"),
        Shape::Grass => include_bytes!("../assets/shapes/grass.png"),
        Shape::Lamp => include_bytes!("../assets/shapes/lamp.png"),
        Shape::Water => include_bytes!("../assets/shapes/water.png"),
        _ => return None,
    };
    read_picture(bytes)
}

fn read_picture(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    // Turns a list of colors into the colors themselves.
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let mut rgb = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut rgb).ok()?;
    let size = [info.width as usize, info.height as usize];
    (info.color_type == png::ColorType::Rgb).then(|| egui::ColorImage::from_rgb(size, &rgb))
}

fn place(position: Vec3, size: Vec3) -> Mat4 {
    Mat4::from_scale_rotation_translation(size, Quat::IDENTITY, position)
}

fn turned(position: Vec3, angle: f32, size: Vec3) -> Mat4 {
    Mat4::from_scale_rotation_translation(size, Quat::from_rotation_y(angle), position)
}

/// A cube floating above the ground.
fn demo() -> Scene {
    let sky = |_| Sky {
        sun_direction: vec3(0.5, 0.8, 0.6).normalize(),
        sun_color: Vec3::splat(PI),
        zenith: vec3(0.36, 0.42, 0.50),
        horizon: vec3(0.36, 0.42, 0.50),
        fog: 0.025,
        haze: 0.0,
        exposure: 1.0,
        map: None,
        weather: Weather::default(),
        look: Look::default(),
    };
    // One lap every 10 seconds.
    let path = |time: f32| {
        let (sin, cos) = (time * TAU / 10.0).sin_cos();
        Camera::new(vec3(sin * 5.0, 2.2, cos * 5.0), Vec3::Y)
    };
    let mut scene = Scene::new("demo", sky, path);
    let cube = scene.mesh(mesh::cube());
    let plane = scene.mesh(mesh::plane());
    let orange = scene.material(Material::plain([1.0, 0.195, 0.0], 0.4));
    let earth = scene.material(Material::plain([0.10, 0.085, 0.065], 0.9));
    scene.add(plane, earth, place(Vec3::ZERO, Vec3::splat(200.0)));
    scene
        .add(cube, orange, place(vec3(0.0, 1.2, 0.0), Vec3::ONE))
        .motion = Some(Motion::Spin {
        vertical: 0.6,
        horizontal: 0.25,
    });
    scene.finish()
}

/// Two rooms with one red wall, a window that lets the sun in, and a moving lamp.
///
/// The second room has no light of its own. Light that shows up there without coming
/// through the doorway has leaked through the wall.
fn indoor() -> Scene {
    let sky = |_| Sky {
        sun_direction: vec3(-0.75, 0.62, 0.35).normalize(),
        sun_color: vec3(1.0, 0.93, 0.82) * 14.0,
        zenith: vec3(0.5, 0.8, 1.4),
        horizon: vec3(1.4, 1.6, 1.8),
        fog: 0.0,
        haze: 0.0,
        exposure: 1.5,
        map: None,
        weather: Weather::default(),
        look: Look::default(),
    };
    let path = |time: f32| {
        let (sin, cos) = (time * TAU / 10.0).sin_cos();
        Camera::new(
            vec3(1.6 + 0.8 * sin, 1.6 + 0.15 * cos, 3.9 - 0.5 * cos),
            vec3(-0.7 + 0.5 * cos, 1.15, -1.2),
        )
    };
    let mut scene = Scene::new("indoor", sky, path);
    let cube = scene.mesh(mesh::cube());
    let ball = scene.mesh(mesh::sphere(32));
    let ring = scene.mesh(mesh::torus(64, 0.25));
    let white = scene.material(Material::plain([0.75, 0.74, 0.71], 0.85));
    let red = scene.material(Material::plain([0.75, 0.06, 0.04], 0.8));
    let floor = scene.material(Material::plain([0.32, 0.20, 0.12], 0.32));
    let blue = scene.material(Material::plain([0.08, 0.17, 0.5], 0.45));
    let steel = scene.material(Material::metal([0.75, 0.76, 0.78], 0.12));
    let gold = scene.material(Material::metal([0.95, 0.66, 0.28], 0.35));

    // The main room is 6 x 3 x 9 around the origin. Walls are 0.2 thick.
    let mut wall = |low: Vec3, high: Vec3, material| {
        scene.add(cube, material, place((low + high) / 2.0, high - low));
    };
    wall(vec3(-3.2, -0.2, -8.7), vec3(3.2, 0.0, 4.7), floor);
    wall(vec3(-3.2, 3.0, -8.7), vec3(3.2, 3.2, 4.7), white);
    wall(vec3(3.0, 0.0, -8.7), vec3(3.2, 3.0, 4.7), red);
    wall(vec3(-3.2, 0.0, 4.5), vec3(3.2, 3.0, 4.7), white);
    wall(vec3(-3.2, 0.0, -8.7), vec3(3.2, 3.0, -8.5), white);
    // The left wall, with a window from z = -1.5 to 1.
    wall(vec3(-3.2, 0.0, 1.0), vec3(-3.0, 3.0, 4.7), white);
    wall(vec3(-3.2, 0.0, -8.7), vec3(-3.0, 3.0, -1.5), white);
    wall(vec3(-3.2, 0.0, -1.5), vec3(-3.0, 0.9, 1.0), white);
    wall(vec3(-3.2, 2.5, -1.5), vec3(-3.0, 3.0, 1.0), white);
    // The wall between the rooms, with a doorway.
    wall(vec3(-3.0, 0.0, -4.5), vec3(-2.1, 3.0, -4.3), white);
    wall(vec3(-1.1, 0.0, -4.5), vec3(3.0, 3.0, -4.3), white);
    wall(vec3(-2.1, 2.1, -4.5), vec3(-1.1, 3.0, -4.3), white);
    // A table with four legs.
    wall(vec3(-0.6, 0.72, -2.2), vec3(1.4, 0.8, -1.0), blue);
    for (x, z) in [(-0.5, -2.1), (1.22, -2.1), (-0.5, -1.18), (1.22, -1.18)] {
        wall(vec3(x, 0.0, z), vec3(x + 0.08, 0.72, z + 0.08), blue);
    }
    wall(vec3(1.9, 0.0, -4.2), vec3(2.9, 1.9, -3.7), white);
    scene.add(ball, steel, place(vec3(0.0, 1.1, -1.6), Vec3::splat(0.3)));
    scene.add(ball, gold, place(vec3(-1.6, 0.4, 0.3), Vec3::splat(0.4)));
    scene.add(
        cube,
        white,
        turned(vec3(1.9, 0.35, 0.6), 0.5, Vec3::splat(0.7)),
    );
    scene
        .add(ring, gold, place(vec3(0.9, 1.15, -1.6), Vec3::splat(0.25)))
        .motion = Some(Motion::Spin {
        vertical: 1.5,
        horizontal: 1.0,
    });

    let circle = Some(Motion::Circle {
        radii: [1.3, 1.6],
        speed: TAU / 10.0,
        phase: 0.0,
    });
    let position = vec3(0.2, 2.35, -0.6);
    let color = vec3(1.0, 0.72, 0.42);
    let bulb = scene.material(Material::glowing(color, 12.0));
    scene
        .add(ball, bulb, place(position, Vec3::splat(0.06)))
        .motion = circle.clone();
    scene.lights.push(Light {
        position,
        color: color * 5.0,
        range: 14.0,
        size: 0.0,
        beam: Beam::AllAround,
        turn: Quat::IDENTITY,
        motion: circle,
        keys: None,
    });
    scene.finish()
}

/// A meadow with trees and grass, while the sun goes down.
fn outdoor() -> Scene {
    let sky = |time: f32| {
        // From 50 to 12 degrees above the horizon in 10 seconds, and back.
        let evening = 0.5 - 0.5 * (time * TAU / 20.0).cos();
        let height = (50.0 - 38.0 * evening).to_radians();
        let around = 0.6 + evening;
        Sky {
            sun_direction: vec3(
                around.cos() * height.cos(),
                height.sin(),
                around.sin() * height.cos(),
            ),
            sun_color: vec3(1.0, 0.95, 0.85).lerp(vec3(1.0, 0.62, 0.32), evening) * 3.2,
            zenith: vec3(0.16, 0.32, 0.72),
            horizon: vec3(0.62, 0.74, 0.88).lerp(vec3(0.85, 0.68, 0.52), evening),
            fog: 0.006,
            haze: 0.0,
            exposure: 1.0,
            map: None,
            weather: Weather::default(),
            look: Look::default(),
        }
    };
    let path = |time: f32| {
        let position = vec3(-6.0 + 1.6 * time, 1.8, 14.0 - 0.9 * time);
        let turn = (time * 0.4).sin() * 0.35;
        Camera::new(position, position + vec3(turn.sin(), -0.06, -turn.cos()))
    };
    let mut scene = Scene::new("outdoor", sky, path);
    let mut random = Random::new(2);
    let plane = scene.mesh(mesh::plane());
    let soil = scene.material(Material::plain([0.11, 0.12, 0.05], 0.95));
    let bark = scene.material(Material::plain([0.16, 0.10, 0.065], 0.9));
    let stone = scene.material(Material::plain([0.34, 0.33, 0.31], 0.8));
    let leaves = [[0.10, 0.22, 0.045], [0.15, 0.26, 0.05], [0.24, 0.23, 0.05]]
        .map(|color| scene.material(Material::plain(color, 0.6)));
    let blades = [[0.13, 0.25, 0.05], [0.19, 0.28, 0.07]]
        .map(|color| scene.material(Material::plain(color, 0.7)));
    scene.add(plane, soil, place(Vec3::ZERO, Vec3::splat(400.0)));

    let trees: Vec<_> = (0..4)
        .map(|_| {
            let (wood, crown) = mesh::tree(&mut random, 2200);
            (scene.mesh(wood), scene.mesh(crown))
        })
        .collect();
    let around = |random: &mut Random, half: f32| {
        vec3(
            random.between(-half, half),
            0.0,
            random.between(-half, half),
        )
    };
    // Where the camera walks, nothing may stand in the way.
    let blocks_path = |p: Vec3| {
        let along = ((p.x + 6.0) / 1.6).clamp(0.0, 13.0);
        let nearest = vec3(-6.0 + 1.6 * along, 0.0, 14.0 - 0.9 * along);
        p.distance(nearest) < 3.0
    };
    for _ in 0..900 {
        let position = around(&mut random, 90.0);
        let (angle, size) = (random.between(0.0, TAU), random.between(0.8, 1.6));
        let kind = random.below(trees.len());
        let leaf = leaves[random.below(leaves.len())];
        if blocks_path(position) {
            continue;
        }
        let transform = turned(position, angle, Vec3::splat(size));
        scene.add(trees[kind].0, bark, transform).sway = 1.0;
        scene.add(trees[kind].1, leaf, transform).sway = 1.0;
    }
    let rock = scene.mesh(mesh::bumpy_sphere(24, |d| {
        1.0 + 0.18 * (d.x * 4.0 + 1.0).sin() * (d.z * 3.0).cos() + 0.07 * (d.y * 9.0).sin()
    }));
    for _ in 0..120 {
        let position = around(&mut random, 60.0);
        let size = random.between(0.2, 0.9);
        if !blocks_path(position) {
            let angle = random.between(0.0, TAU);
            let shape = vec3(size, size * 0.65, size * 0.85);
            scene.add(rock, stone, turned(position, angle, shape));
        }
    }
    let tufts: Vec<_> = (0..4)
        .map(|_| scene.mesh(mesh::grass(&mut random, 60)))
        .collect();
    for _ in 0..24_000 {
        let position = around(&mut random, 45.0);
        let (angle, size) = (random.between(0.0, TAU), random.between(0.7, 1.4));
        let tuft = tufts[random.below(tufts.len())];
        let blade = blades[random.below(blades.len())];
        let tuft = scene.add(tuft, blade, turned(position, angle, Vec3::splat(size)));
        tuft.sway = 1.0;
    }
    scene.finish()
}

/// Streets between houses at night, lit by 160 lamps in many colors. Some of them move.
fn night() -> Scene {
    let sky = |_| Sky {
        sun_direction: vec3(-0.4, 0.75, 0.5).normalize(),
        sun_color: vec3(0.55, 0.7, 1.0) * 0.06,
        zenith: vec3(0.004, 0.006, 0.014),
        horizon: vec3(0.014, 0.017, 0.03),
        fog: 0.004,
        haze: 0.0,
        exposure: 2.2,
        map: None,
        weather: Weather::default(),
        look: Look::default(),
    };
    let path = |time: f32| {
        let position = vec3(1.2 * (time * 0.5).sin(), 2.4, 26.0 - 2.2 * time);
        let turn = (time * 0.6).sin() * 0.3;
        Camera::new(position, position + vec3(turn.sin(), -0.1, -turn.cos()))
    };
    let mut scene = Scene::new("night", sky, path);
    let mut random = Random::new(3);
    let plane = scene.mesh(mesh::plane());
    let cube = scene.mesh(mesh::cube());
    let ball = scene.mesh(mesh::sphere(12));
    let post = scene.mesh(mesh::post(10));
    let asphalt = scene.material(Material::plain([0.09, 0.09, 0.10], 0.38));
    let iron = scene.material(Material::metal([0.35, 0.35, 0.37], 0.5));
    let walls = [
        [0.52, 0.42, 0.33],
        [0.40, 0.40, 0.42],
        [0.55, 0.30, 0.22],
        [0.60, 0.57, 0.48],
    ]
    .map(|color| scene.material(Material::plain(color, 0.8)));
    scene.add(plane, asphalt, place(Vec3::ZERO, Vec3::splat(300.0)));

    // Blocks of houses every 12 m, with 5 m wide streets between them.
    for x in -5..5 {
        for z in -6..6 {
            let center = vec3(x as f32 * 12.0 + 6.0, 0.0, z as f32 * 12.0 + 6.0);
            let height = random.between(3.0, 11.0);
            let wall = walls[random.below(walls.len())];
            let size = vec3(7.0, height, 7.0);
            scene.add(cube, wall, place(center + Vec3::Y * height / 2.0, size));
            // Steps and crates, so that there are small things to cast shadows.
            for _ in 0..3 {
                let size = random.between(0.3, 0.8);
                let side = vec3(
                    random.between(-3.4, 3.4),
                    size / 2.0,
                    if random.unit() < 0.5 { -3.9 } else { 3.9 },
                );
                let angle = random.between(0.0, TAU);
                scene.add(
                    cube,
                    walls[random.below(walls.len())],
                    turned(center + side, angle, Vec3::splat(size)),
                );
            }
        }
    }
    let colors = [
        vec3(1.0, 0.62, 0.28),
        vec3(1.0, 0.75, 0.45),
        vec3(0.35, 0.75, 1.0),
        vec3(1.0, 0.25, 0.45),
        vec3(0.45, 1.0, 0.55),
    ];
    let bulbs = colors.map(|color| scene.material(Material::glowing(color, 9.0)));
    // Lamp posts at the corners of the streets.
    for i in 0..160 {
        let (column, row) = (i % 10, i / 10);
        let kind = random.below(colors.len());
        let mut position = vec3(
            (column as f32 - 4.5) * 12.0 + if row % 2 == 0 { -4.2 } else { -7.8 },
            3.2,
            (row as f32 - 7.5) * 8.0,
        );
        let moving = i % 4 == 3;
        let motion = moving.then(|| Motion::Circle {
            radii: [0.8, 2.5],
            speed: random.between(0.5, 1.2),
            phase: random.between(0.0, TAU),
        });
        if moving {
            position.x = (column as f32 - 4.5) * 12.0 - 6.0;
            position.y = random.between(1.2, 2.6);
        } else {
            let foot = position.with_y(0.0);
            scene.add(post, iron, place(foot, vec3(0.05, 3.1, 0.05)));
        }
        let size = Vec3::splat(0.12);
        scene.add(ball, bulbs[kind], place(position, size)).motion = motion.clone();
        scene.lights.push(Light {
            position,
            color: colors[kind] * 7.0,
            range: 16.0,
            size: 0.0,
            beam: Beam::AllAround,
            turn: Quat::IDENTITY,
            motion,
            keys: None,
        });
    }
    scene.finish()
}

/// 12,000 detailed objects between high walls, most of them hidden at any moment.
fn stress() -> Scene {
    let sky = |_| Sky {
        sun_direction: vec3(0.45, 0.7, 0.4).normalize(),
        sun_color: vec3(1.0, 0.95, 0.88) * 3.2,
        zenith: vec3(0.22, 0.38, 0.7),
        horizon: vec3(0.65, 0.74, 0.85),
        fog: 0.004,
        haze: 0.0,
        exposure: 1.0,
        map: None,
        weather: Weather::default(),
        look: Look::default(),
    };
    let path = |time: f32| {
        let position = vec3(-40.0 + 5.0 * time, 3.0 + 0.5 * (time * 0.7).sin(), 2.0);
        let turn = 0.5 * (time * 0.5).sin();
        Camera::new(position, position + vec3(turn.cos(), -0.08, turn.sin()))
    };
    let mut scene = Scene::new("stress", sky, path);
    let mut random = Random::new(4);
    let plane = scene.mesh(mesh::plane());
    let cube = scene.mesh(mesh::cube());
    let mut shapes = Vec::new();
    for i in 0..12 {
        let bumps = 3.0 + i as f32;
        shapes.push(scene.mesh(match i % 3 {
            0 => mesh::sphere(40),
            1 => mesh::torus(80, 0.2 + 0.02 * i as f32),
            _ => mesh::bumpy_sphere(40, |d| {
                1.0 + 0.15 * (d.x * bumps).sin() * (d.y * bumps).cos() * (d.z * bumps).sin()
            }),
        }));
    }
    let ground = scene.material(Material::plain([0.30, 0.29, 0.27], 0.85));
    let concrete = scene.material(Material::plain([0.55, 0.54, 0.52], 0.8));
    let paints: Vec<_> = (0..24)
        .map(|i| {
            let hue = i as f32 / 24.0 * TAU;
            let color = [0.0, 2.1, 4.2].map(|shift| 0.4 + 0.33 * (hue + shift).cos());
            scene.material(if i % 4 == 0 {
                Material::metal(color, 0.25)
            } else {
                Material::plain(color, random.between(0.3, 0.9))
            })
        })
        .collect();
    scene.add(plane, ground, place(Vec3::ZERO, Vec3::splat(400.0)));
    // Walls along the way, with gaps.
    for row in -5..=5 {
        for column in -9..9 {
            if row != 0 && (column + row) % 4 != 0 {
                let position = vec3(column as f32 * 10.0 + 5.0, 3.0, row as f32 * 12.0 + 2.0);
                scene.add(cube, concrete, place(position, vec3(10.0, 6.0, 0.4)));
            }
        }
    }
    for i in 0..12_000 {
        let size = random.between(0.12, 0.5);
        let position = vec3(
            random.between(-90.0, 90.0),
            size + random.unit().powi(4) * 5.0,
            random.between(-62.0, 66.0),
        );
        // Keep the camera's way free.
        if (position.z - 2.0).abs() < 1.2 {
            continue;
        }
        let object = scene.add(
            shapes[random.below(shapes.len())],
            paints[random.below(paints.len())],
            turned(position, random.between(0.0, TAU), Vec3::splat(size)),
        );
        if i % 20 == 0 {
            object.motion = Some(Motion::Spin {
                vertical: random.between(-2.0, 2.0),
                horizontal: random.between(-2.0, 2.0),
            });
        }
    }
    scene.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenes_are_as_large_as_the_tests_need() {
        assert!(by_name("night").unwrap().lights.len() >= 100);
        assert!(by_name("stress").unwrap().objects.len() >= 10_000);
        assert!(by_name("nowhere").is_none());
        for name in TEST_SCENES {
            assert!(exists(name));
        }
    }

    #[test]
    fn every_scene_is_valid() {
        for (name, _, build) in SCENES {
            let scene = build();
            assert_eq!(scene.name, name);
            assert!(picture(name).is_some());
            assert!(scene.objects.is_sorted_by_key(|object| object.mesh));
            for object in &scene.objects {
                assert!(object.mesh < scene.meshes.len());
                assert!(object.material < scene.materials.len());
            }
        }
    }
}
