use crate::hud;
use maximus::*;

pickup! {
    /// Opens the doors that need it. What it counts is in the Inspector, so there can be several kinds.
    pub struct KeyCard {}
}

impl Pickup for KeyCard {
    fn item() -> Item {
        Item::new().counts("key card").stays_taken(true)
    }

    fn taken(&mut self, _me: Object, _by: Object) {
        hud::say(format!("You have the {}.", self.item.counts));
        hud::goal("Open the steel door and get out.");
    }
}
