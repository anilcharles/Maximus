use maximus::*;

script! {
    /// Walks through the building at the height of a person's eyes: W A S D or the arrow keys, and the mouse to
    /// look around. Shift walks faster.
    pub struct Visitor {
        /// Meters per second.
        pub speed: f32 = 1.6,
        /// Meters per second while Shift is held.
        pub fast: f32 = 3.5,
        /// How high the eyes are above the floor, in meters.
        pub eyes: f32 = 1.65,
        moving: Vec3 = Vec3::ZERO,
        fall: f32 = 0.0,
    }
}

impl Script for Visitor {
    fn start(&mut self, me: Object) {
        // The middle of the visitor is half as high as they are tall.
        camera::follow(me, 0.0, self.eyes - me.scale().y * 0.5);
        show("W A S D to walk, the mouse to look around, L for the lamps");
    }

    fn update(&mut self, me: Object, dt: f32) {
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
        if way != Vec3::ZERO && time() > 4.0 {
            show("");
        }
        let speed = if key(Key::Shift) {
            self.fast
        } else {
            self.speed
        };
        // Slow to start and to stop, as in a film.
        self.moving = self
            .moving
            .lerp(way.normalize() * speed, (6.0 * dt).min(1.0));
        let stands = me.walk(self.moving.with_y(self.fall));
        self.fall = if stands { -2.0 } else { self.fall - 9.8 * dt };
    }
}
