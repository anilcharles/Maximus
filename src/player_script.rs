use maximus::*;

script! {
    /// Walks with W A S D or the arrow keys, runs with Shift and jumps with Space. The camera
    /// follows, and the mouse turns it.
    pub struct Player {
        /// Meters per second.
        pub speed: f32 = 4.0,
        /// Meters per second while Shift is held.
        pub run_speed: f32 = 7.5,
        /// How high it jumps, in meters.
        pub jump: f32 = 1.3,
        /// How far the camera is behind, in meters. 0 sees with the eyes of the player.
        pub camera_distance: f32 = 5.0,
        /// How far above its middle the camera looks, in meters.
        pub camera_height: f32 = 0.7,
        /// How much damage the player takes until the game starts again.
        pub health: f32 = 100.0,
        /// Whoever falls below this height starts again.
        pub lowest: f32 = -30.0,
        home: Vec3 = Vec3::ZERO,
        moving: Vec3 = Vec3::ZERO,
        fall: f32 = 0.0,
        on_floor: bool = false,
    }
}

const GRAVITY: f32 = 20.0;

impl Script for Player {
    fn start(&mut self, me: Object) {
        self.home = me.position();
        camera::follow(me, self.camera_distance, self.camera_height);
    }

    fn update(&mut self, me: Object, dt: f32) {
        // Where the keys point to, as the camera sees it.
        let ahead = camera::forward().with_y(0.0).normalize();
        let right = camera::right();
        let mut way = Vec3::ZERO;
        if key(Key::W) || key(Key::Up) {
            way += ahead;
        }
        if key(Key::S) || key(Key::Down) {
            way -= ahead;
        }
        if key(Key::D) || key(Key::Right) {
            way += right;
        }
        if key(Key::A) || key(Key::Left) {
            way -= right;
        }
        let speed = if key(Key::Shift) {
            self.run_speed
        } else {
            self.speed
        };

        // It takes a moment to get fast and to stop.
        let part = (12.0 * dt).min(1.0);
        self.moving = self.moving.lerp(way.normalize() * speed, part);

        if self.on_floor && key_pressed(Key::Space) {
            self.fall = (2.0 * GRAVITY * self.jump).sqrt();
        } else if self.on_floor {
            // Enough to stay on stairs and slopes on the way down.
            self.fall = -2.0;
        } else {
            self.fall -= GRAVITY * dt;
        }
        self.on_floor = me.walk(self.moving.with_y(self.fall));

        if way != Vec3::ZERO {
            me.face(me.position() + self.moving);
        }
        if me.position().y < self.lowest {
            me.set_position(self.home);
            self.fall = 0.0;
        }
    }

    fn hurt(&mut self, _me: Object, damage: f32, _by: Object) {
        self.health -= damage;
        show(format!("Health: {:.0}", self.health.max(0.0)));
        if self.health <= 0.0 {
            restart();
        }
    }
}
