use crate::{hud, player::Player, progress};
use maximus::*;

trigger! {
    /// From here on, the player comes back to this place, also when the game is started again.
    pub struct Checkpoint {
        /// What the player should do next. Empty leaves it as it is.
        pub goal: String = String::new(),
    }
}

impl Trigger for Checkpoint {
    fn zone() -> Zone {
        Zone::new().once(true)
    }

    fn entered(&mut self, me: Object, who: Object) {
        // Walking back doesn't undo a later one, also in a game that was loaded.
        if me.recall("reached") {
            return;
        }
        me.remember("reached", true);
        let place = who.position() + Vec3::Y * 0.1;
        who.with(|player: &mut Player| player.set_home(place));
        if !self.goal.is_empty() {
            hud::goal(&self.goal);
        }
        // Whoever starts in one has done nothing yet, and would lose the game from last time.
        if time() > 1.0 {
            remember("checkpoint", place);
            progress::save();
        }
    }
}
