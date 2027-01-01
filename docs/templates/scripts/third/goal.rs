use crate::hud;
use maximus::*;

trigger! {
    /// The end of the level. With another scene behind this one, it goes on there.
    pub struct Goal {
        /// The name of the next scene. Empty starts this one again.
        pub next: String = String::new(),
        left: f32 = -1.0,
    }
}

impl Trigger for Goal {
    fn update(&mut self, me: Object, dt: f32) {
        if let Looking::Enters(who) = self.zone.look(me) {
            self.entered(me, who);
        }
        if self.left > 0.0 {
            self.left -= dt;
            if self.left <= 0.0 {
                match self.next.is_empty() {
                    true => restart(),
                    false => load_scene(&self.next),
                }
            }
        }
    }

    fn entered(&mut self, _me: Object, _who: Object) {
        let falls = recall::<i32>("falls");
        hud::goal(format!(
            "You made it in {:.0} seconds, with {falls} new starts.",
            time()
        ));
        self.left = 6.0;
    }
}
