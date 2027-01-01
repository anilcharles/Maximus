use crate::hud;
use maximus::*;

door! {
    /// Opens when the player comes close. Write what it needs in the Inspector, such as `key card`, and it stays
    /// shut until the player has one.
    pub struct SlidingDoor {}
}

impl Door for SlidingDoor {
    fn leaf() -> Leaf {
        Leaf::new().opens(vec3(0.0, 2.9, 0.0)).speed(3.0).near(3.5)
    }

    fn refused(&mut self, _me: Object, _who: Object) {
        hud::say(format!("Locked. It needs a {}.", self.leaf.needs));
    }
}
