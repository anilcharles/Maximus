//! A cube that turns. Run it with `cargo run --example hello_cube`.

use maximus::prelude::*;

fn setup(mut world: Commands) {
    world.spawn((Model::cube(), Material::color(1.0, 0.45, 0.1)));
    world.spawn(PointLight::new(800.0));
}

fn turn(time: Res<Time>, mut cubes: Query<&mut Transform, With<Model>>) {
    for mut cube in &mut cubes {
        cube.turn(45.0 * time.delta());
    }
}

fn main() {
    Game::new("Hello Cube")
        .on_start(setup)
        .on_update(turn)
        .run();
}
