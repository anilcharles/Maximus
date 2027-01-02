use crate::{effects, hud};
use maximus::*;

script! {
    /// Walks, runs and jumps. W A S D or the arrow keys walk, Shift runs, Space jumps, and the mouse looks around. On
    /// a controller, the sticks walk and look, A jumps and pressing the left stick runs. A
    /// character stands, walks, runs and jumps with the animations that have such names.
    pub struct Player {
        /// Meters per second.
        pub speed: f32 = 3.2,
        /// Meters per second while Shift is held.
        pub run_speed: f32 = 6.0,
        /// How high it jumps, in meters.
        pub jump: f32 = 1.2,
        /// How far the camera is behind, in meters. 0 sees with the eyes of the player.
        pub camera_distance: f32 = 3.4,
        /// How far above the middle of the player the camera looks, in meters.
        pub camera_height: f32 = 0.75,
        /// How much damage the player takes before starting again at the last checkpoint.
        pub health: f32 = 100.0,
        /// Health that comes back each second, some time after the last hit. 0 for none.
        pub heals: f32 = 6.0,
        /// Whoever falls below this height starts again at the last checkpoint.
        pub lowest: f32 = -6.0,
        full: f32 = 100.0,
        home: Vec3 = Vec3::ZERO,
        moving: Vec3 = Vec3::ZERO,
        fall: f32 = 0.0,
        on_floor: bool = false,
        runs: bool = false,
        floor: Option<Object> = None,
        floor_at: Vec3 = Vec3::ZERO,
        in_air: f32 = 0.0,
        since_hit: f32 = 99.0,
        idle: String = String::new(),
        walk: String = String::new(),
        run: String = String::new(),
        air: String = String::new(),
    }
}

/// How fast everything falls. More than on earth, which feels better in a game.
const GRAVITY: f32 = 20.0;
/// Seconds from one animation to the next.
const FADE: f32 = 0.2;
/// Seconds without a hit until health comes back.
const REST: f32 = 4.0;

impl Script for Player {
    fn start(&mut self, me: Object) {
        self.home = me.position();
        self.full = self.health;
        // The camera starts behind the player. Characters in files look the other way than everything else.
        let back = if me.animations().is_empty() {
            0.0
        } else {
            180.0
        };
        me.turn(vec3(0.0, back, 0.0));
        camera::follow(me, self.camera_distance, self.camera_height);
        me.turn(vec3(0.0, -back, 0.0));
        let all = me.animations();
        self.idle = animation(&all, "idle");
        self.walk = animation(&all, "walk");
        self.run = animation(&all, "run");
        self.air = animation(&all, "jump");
    }

    fn update(&mut self, me: Object, dt: f32) {
        self.step(me, dt);
        self.animate(me, dt);
        if me.position().y < self.lowest {
            self.start_again(me);
        }
        self.since_hit += dt;
        if self.since_hit > REST {
            self.health = (self.health + self.heals * dt).min(self.full.max(self.health));
        }
        remember("health", self.health.max(0.0));
    }

    /// Others call `player.hurt(10.0, me)`. A medkit calls `player.heal(50.0)`, which is damage below 0.
    fn hurt(&mut self, me: Object, damage: f32, _by: Object) {
        self.health = (self.health - damage).min(self.full);
        if damage > 0.0 {
            self.since_hit = 0.0;
        }
        if self.health <= 0.0 {
            effects::burst("Dust Burst", me.position());
            self.start_again(me);
        }
    }
}

impl Player {
    /// A checkpoint calls this. From now on, the player comes back here.
    pub fn set_home(&mut self, place: Vec3) {
        self.home = place;
    }

    fn start_again(&mut self, me: Object) {
        me.set_position(self.home);
        self.health = self.full;
        self.moving = Vec3::ZERO;
        self.fall = 0.0;
        count("falls", 1);
        hud::say("Back at the last checkpoint.");
    }

    /// Walks, runs, jumps and falls for one step.
    fn step(&mut self, me: Object, dt: f32) {
        // Where the keys point to, as the camera sees it.
        let ahead = camera::forward().with_y(0.0).normalize();
        let right = camera::right();
        let (x, y) = walk_keys();
        let way = right * x + ahead * y;
        // Pressing the stick runs until it is let go.
        self.runs = way != Vec3::ZERO && (self.runs || key_pressed(Key::PadL3));
        let speed = if key(Key::Shift) || self.runs {
            self.run_speed
        } else {
            self.speed
        };

        // It takes a moment to get fast and to stop.
        let part = (12.0 * dt).min(1.0);
        self.moving = self.moving.lerp(way * speed, part);

        if self.on_floor && (key_pressed(Key::Space) || key_pressed(Key::PadA)) {
            self.fall = (2.0 * GRAVITY * self.jump).sqrt();
        } else if self.on_floor {
            // Enough to stay on stairs and slopes on the way down.
            self.fall = -2.0;
        } else {
            self.fall -= GRAVITY * dt;
        }
        let carried = self.floor_moves(me) / dt;
        self.on_floor = me.walk(self.moving.with_y(self.fall) + carried);

        // With the eyes of the player, the body looks where the camera looks.
        let looks = if self.camera_distance > 0.0 {
            self.moving
        } else {
            ahead
        };
        if way != Vec3::ZERO || self.camera_distance <= 0.0 {
            // Characters in files look the other way than everything else.
            let side = if me.animations().is_empty() {
                1.0
            } else {
                -1.0
            };
            me.face(me.position() + looks * side);
        }
    }

    /// How far what the player stands on has moved since the last step, such as a platform.
    fn floor_moves(&mut self, me: Object) -> Vec3 {
        let below = ray(me.position(), -Vec3::Y, 1.3, Some(me)).filter(|_| self.on_floor);
        let floor = below.map(|hit| hit.object);
        let at = floor.map_or(Vec3::ZERO, |floor| floor.position());
        let moved = if floor.is_some() && floor == self.floor {
            at - self.floor_at
        } else {
            Vec3::ZERO
        };
        (self.floor, self.floor_at) = (floor, at);
        moved
    }

    fn animate(&mut self, me: Object, dt: f32) {
        // Small steps down a stair are no jump.
        self.in_air = if self.on_floor { 0.0 } else { self.in_air + dt };
        if self.in_air > 0.12 && !self.air.is_empty() {
            me.play_and_stay(&self.air, FADE);
        } else if !self.idle.is_empty() {
            let all = [
                (&*self.idle, 0.0),
                (&*self.walk, 1.4),
                (&*self.run, self.run_speed),
            ];
            me.mix(&all, self.moving.length(), FADE);
        }
    }
}

/// The animation with this word in its name.
fn animation(all: &[String], word: &str) -> String {
    let mut names = all.iter();
    let name = names.find(|name| name.to_lowercase().contains(word));
    name.cloned().unwrap_or_default()
}
