use crate::{effects, hud};
use maximus::*;

script! {
    /// The pistol in the player's hand. The left mouse button or E shoots, and R loads. On a
    /// controller these are the right trigger and X. And a red dot shows where it
    /// hits. This goes on the object of the weapon, which follows the camera.
    pub struct Weapon {
        /// Shots until it has to be loaded.
        pub magazine: i32 = 12,
        /// Shots that the player starts with, besides those in the magazine.
        pub ammo: i32 = 48,
        /// Seconds between two shots.
        pub pause: f32 = 0.16,
        /// Seconds that loading takes.
        pub loading: f32 = 1.1,
        /// Where it is held, seen from the eyes, in meters: to the right, up, and ahead.
        pub held: Vec3 = vec3(0.14, -0.17, 0.44),
        /// How far it kicks back, in meters.
        pub recoil: f32 = 0.06,
        wait: f32 = 0.0,
        kick: f32 = 0.0,
        loads: f32 = 0.0,
        walked: f32 = 0.0,
        last: Vec3 = Vec3::ZERO,
    }
}

impl Script for Weapon {
    fn start(&mut self, _me: Object) {
        remember("loaded", self.magazine);
        remember("ammo", self.ammo);
        self.last = camera::position();
    }

    fn update(&mut self, me: Object, dt: f32) {
        self.wait -= dt;
        self.kick = (self.kick - dt * 6.0).max(0.0);
        self.load(dt);
        let (eye, ahead) = (camera::position(), camera::forward());
        let player = Object::find("Player");
        let hit = ray(eye, ahead, 80.0, player);
        self.hold(me, eye, ahead, dt);
        if let Some(dot) = Object::find("Aim Dot") {
            // A little in front of what it hits, and as large from far away as from close by.
            let far = hit.map_or(80.0, |hit| hit.distance);
            dot.set_position(eye + ahead * (far - 0.05).max(0.3));
            dot.set_scale(Vec3::ONE * (far * 0.003).clamp(0.002, 0.1));
        }

        let pulls = key(Key::MouseLeft) || key(Key::E) || key(Key::PadR2);
        if !pulls || self.wait > 0.0 || self.loads > 0.0 {
            return;
        }
        self.wait = self.pause;
        if recall::<i32>("loaded") == 0 {
            self.start_loading();
            return;
        }
        count("loaded", -1);
        self.kick = 1.0;
        let muzzle = me.position() + ahead * 0.2 + Vec3::Y * 0.06;
        let goal = hit.map_or(eye + ahead * 80.0, |hit| hit.position);
        effects::burst("Muzzle Flash", muzzle);
        if let Some(player) = player {
            shoot("Bullet", player, muzzle, goal - muzzle);
        }
    }
}

impl Weapon {
    /// Keeps it in the hand: it swings while walking, kicks back after a shot and goes down for loading.
    fn hold(&mut self, me: Object, eye: Vec3, ahead: Vec3, dt: f32) {
        let speed = (eye - self.last).with_y(0.0).length() / dt;
        self.last = eye;
        if speed < 15.0 {
            self.walked += speed * dt;
        }
        let swing = (speed / 4.0).min(1.0) * 0.008;
        let (side, up) = (
            (self.walked * 3.2).sin() * swing,
            (self.walked * 6.4).cos() * swing * 0.6,
        );
        // 0 at the start and the end of loading, and 1 in the middle.
        let down = (self.loads / self.loading * std::f32::consts::PI)
            .sin()
            .max(0.0);

        let right = camera::right();
        let above = right.cross(ahead);
        let back = self.kick * self.recoil;
        me.look_along(ahead + above * (self.kick * 0.12 - down * 0.9));
        me.set_position(
            eye + right * (self.held.x + side)
                + above * (self.held.y + up - down * 0.12)
                + ahead * (self.held.z - back),
        );
    }

    fn start_loading(&mut self) {
        let (loaded, spare) = (recall::<i32>("loaded"), recall::<i32>("ammo"));
        if loaded < self.magazine && spare > 0 {
            self.loads = self.loading;
        } else if spare == 0 {
            hud::say("No ammo. Look for a green box.");
        }
    }

    fn load(&mut self, dt: f32) {
        if self.loads <= 0.0 {
            if key_pressed(Key::R) || key_pressed(Key::PadX) {
                self.start_loading();
            }
            return;
        }
        self.loads -= dt;
        if self.loads <= 0.0 {
            let missing = self.magazine - recall::<i32>("loaded");
            let taken = missing.min(recall("ammo"));
            count("loaded", taken);
            count("ammo", -taken);
        }
    }
}
