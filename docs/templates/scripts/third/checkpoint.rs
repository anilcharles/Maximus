use crate::{hud, player::Player};
use maximus::*;

trigger! {
    /// From here on, the player comes back to this place.
    pub struct Checkpoint {
        /// What the player should do next. Empty leaves it as it is.
        pub goal: String = String::new(),
    }
}

impl Trigger for Checkpoint {
    fn zone() -> Zone {
        Zone::new().once(true)
    }

    fn entered(&mut self, _me: Object, who: Object) {
        let place = who.position() + Vec3::Y * 0.1;
        who.with(|player: &mut Player| player.set_home(place));
        if !self.goal.is_empty() {
            hud::goal(&self.goal);
        }
        hud::say("Checkpoint");
    }
}
