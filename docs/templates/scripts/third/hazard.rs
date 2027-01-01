use maximus::*;

trigger! {
    /// Hurts the player for as long as they are inside, such as steam, fire or electricity. It can go on and off.
    pub struct Hazard {
        /// Health that it takes each second.
        pub damage: f32 = 60.0,
        /// Seconds that it is on, and then off. With 0 off, it is always on.
        pub on: f32 = 2.0,
        pub off: f32 = 2.0,
        /// The name of the objects that are only seen while it is on.
        pub shows: String = "Steam".into(),
        time: f32 = 0.0,
        next: Timer = Timer::new(),
        is_on: bool = true,
    }
}

impl Trigger for Hazard {
    fn update(&mut self, me: Object, dt: f32) {
        self.time += dt;
        let is_on = self.off <= 0.0 || self.time % (self.on + self.off) < self.on;
        if is_on != self.is_on {
            self.is_on = is_on;
            for object in Object::find_all(&self.shows) {
                if is_on { object.show() } else { object.hide() }
            }
        }
        // Five small hits each second.
        if is_on && self.next.every(0.2, dt) {
            let player = Object::find("Player").filter(|player| me.has_inside(player.position()));
            if let Some(player) = player {
                player.hurt(self.damage * 0.2, me);
            }
        }
    }
}
