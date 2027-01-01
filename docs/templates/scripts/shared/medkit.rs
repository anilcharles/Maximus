use crate::hud;
use maximus::*;

pickup! {
    /// Gives health back to the player who walks over it.
    pub struct Medkit {
        /// How much health it gives.
        pub health: f32 = 50.0,
    }
}

impl Pickup for Medkit {
    fn taken(&mut self, _me: Object, by: Object) {
        by.heal(self.health);
        hud::say(format!("+{:.0} health", self.health));
    }
}
