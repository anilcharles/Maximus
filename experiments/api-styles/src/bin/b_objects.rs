//! Style B: each object has its own update method.

use api_styles::{
    Style, measure,
    objects::{Behaviour, Body, Scene},
    places,
};
use maximus::prelude::*;

struct Hero {
    cooldown: f32,
}

impl Behaviour for Hero {
    fn update(&mut self, me: &mut Body, scene: &mut Scene) {
        if !scene.banner.is_empty() {
            return;
        }
        let direction = scene.input.direction();
        me.position += vec3(direction.x, 0.0, -direction.y) * 5.0 * scene.delta;
        self.cooldown -= scene.delta;
        if scene.input.pressed(Key::Space) && self.cooldown <= 0.0 {
            self.cooldown = 0.15;
            let material = Material::glowing(1.0, 0.7, 0.2);
            let mut body = Body::new("shot", me.position, Model::sphere(), material);
            body.size = 0.2;
            scene.add(
                body,
                Shot {
                    velocity: vec3(0.0, 0.0, -30.0),
                    seconds_left: 3.0,
                },
            );
        }
        if me.health <= 0.0 {
            scene.banner = "You lost".into();
        } else if scene.with_tag("enemy").next().is_none() {
            scene.banner = "You won".into();
        }
    }
}

struct Enemy;

impl Behaviour for Enemy {
    fn update(&mut self, me: &mut Body, scene: &mut Scene) {
        if me.health <= 0.0 {
            me.removed = true;
            let killed: usize = scene.text.parse().unwrap_or(0);
            scene.text = (killed + 1).to_string();
            return;
        }
        if !scene.banner.is_empty() {
            return;
        }
        let delta = scene.delta;
        let Some(hero) = scene.with_tag("hero").next() else {
            return;
        };
        let way = hero.position - me.position;
        if way.length() < 1.0 {
            hero.health -= 10.0 * delta;
        } else {
            me.position += way.normalize() * 1.5 * delta;
        }
    }
}

struct Shot {
    velocity: Vec3,
    seconds_left: f32,
}

impl Behaviour for Shot {
    fn update(&mut self, me: &mut Body, scene: &mut Scene) {
        me.position += self.velocity * scene.delta;
        self.seconds_left -= scene.delta;
        if self.seconds_left <= 0.0 {
            me.removed = true;
            return;
        }
        for enemy in scene.with_tag("enemy") {
            if enemy.position.distance_squared(me.position) < 0.36 {
                enemy.health -= 10.0;
                me.removed = true;
                return;
            }
        }
    }
}

fn game(enemies: usize) -> Scene {
    let mut scene = Scene::new();
    let blue = Material::color(0.1, 0.35, 0.9);
    let mut hero = Body::new("hero", vec3(0.0, 0.5, 0.0), Model::cube(), blue);
    hero.health = 100.0;
    scene.add(hero, Hero { cooldown: 0.0 });
    for place in places(enemies) {
        let red = Material::color(0.9, 0.15, 0.1);
        let mut enemy = Body::new("enemy", place, Model::cube(), red);
        enemy.health = 30.0;
        scene.add(enemy, Enemy);
    }
    scene
}

// End of the game.

struct Objects(Scene, Game);

impl Style for Objects {
    fn new(enemies: usize) -> Self {
        Self(game(enemies), Game::new("Shooter B"))
    }

    fn hold(&mut self, key: Key) {
        self.1.hold(key);
        std::mem::swap(
            &mut self.0.input,
            &mut *self.1.world().resource_mut::<Input>(),
        );
    }

    fn frame(&mut self) {
        self.0.frame(api_styles::FRAME);
    }

    fn result(&mut self) -> (usize, usize) {
        let mut count = |tag| self.0.with_tag(tag).count();
        (count("enemy"), count("shot"))
    }
}

fn main() {
    measure::<Objects>("B objects");
}
