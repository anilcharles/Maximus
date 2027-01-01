use maximus::*;

script! {
    /// Moves back and forth. The player stands on it and comes along: see `floor_moves` in player.rs.
    pub struct Platform {
        /// Where it goes, seen from where it starts, in meters.
        pub way: Vec3 = vec3(0.0, 0.0, -6.0),
        /// Seconds from one end to the other.
        pub seconds: f32 = 3.5,
        /// Seconds that it stands at each end.
        pub waits: f32 = 1.0,
        home: Vec3 = Vec3::ZERO,
        time: f32 = 0.0,
    }
}

impl Script for Platform {
    fn start(&mut self, me: Object) {
        self.home = me.position();
    }

    fn update(&mut self, me: Object, dt: f32) {
        self.time += dt;
        let half = self.seconds + self.waits;
        let time = self.time % (2.0 * half);
        let part = match time < half {
            true => (time / self.seconds).min(1.0),
            false => 1.0 - ((time - half) / self.seconds).min(1.0),
        };
        // Slow at both ends.
        let part = part * part * (3.0 - 2.0 * part);
        me.set_position(self.home + self.way * part);
    }
}
