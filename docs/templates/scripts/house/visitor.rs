use maximus::*;

script! {
    /// Walks through the building at the height of a person's eyes: W A S D or the arrow keys, and the mouse to
    /// look around. Shift walks faster. A controller does the same with its sticks.
    pub struct Visitor {
        /// Meters per second.
        pub speed: f32 = 1.6,
        /// Meters per second while Shift is held.
        pub fast: f32 = 3.5,
        /// How high the eyes are above the floor, in meters.
        pub eyes: f32 = 1.65,
        moving: Vec3 = Vec3::ZERO,
        fall: f32 = 0.0,
        runs: bool = false,
        helps: bool = true,
        by_controller: bool = false,
    }
}

impl Script for Visitor {
    fn start(&mut self, me: Object) {
        // The middle of the visitor is half as high as they are tall.
        camera::follow(me, 0.0, self.eyes - me.scale().y * 0.5);
        self.help();
    }

    fn update(&mut self, me: Object, dt: f32) {
        let ahead = camera::forward().with_y(0.0).normalize();
        let right = camera::right();
        let (x, y) = walk_keys();
        let way = right * x + ahead * y;
        // Pressing the stick runs until it is let go.
        self.runs = way != Vec3::ZERO && (self.runs || key_pressed(Key::PadL3));
        if self.helps && way != Vec3::ZERO && time() > 4.0 {
            self.helps = false;
            show("");
        } else if self.helps && self.by_controller != uses_controller() {
            self.help();
        }
        let speed = if key(Key::Shift) || self.runs {
            self.fast
        } else {
            self.speed
        };
        // Slow to start and to stop, as in a film.
        self.moving = self.moving.lerp(way * speed, (6.0 * dt).min(1.0));
        let stands = me.walk(self.moving.with_y(self.fall));
        self.fall = if stands { -2.0 } else { self.fall - 9.8 * dt };
    }
}

impl Visitor {
    /// Says what to press, on what the person uses.
    fn help(&mut self) {
        self.by_controller = uses_controller();
        show(match self.by_controller {
            true => format!(
                "The left stick to walk, the right one to look around, {} for the lamps",
                button_name(Key::PadY)
            ),
            false => "W A S D to walk, the mouse to look around, L for the lamps".into(),
        });
    }
}
