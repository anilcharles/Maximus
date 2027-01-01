use crate::hud;
use maximus::*;

pickup! {
    /// More shots for the pistol. It comes back after some time.
    pub struct Ammo {
        /// How many shots are in it.
        pub shots: i32 = 36,
        /// Seconds until it is there again. 0 for never.
        pub returns: f32 = 20.0,
        gone: f32 = 0.0,
    }
}

impl Pickup for Ammo {
    fn item() -> Item {
        Item::new().spin(0.0)
    }

    fn update(&mut self, me: Object, dt: f32) {
        if self.gone > 0.0 {
            self.gone -= dt;
            if self.gone <= 0.0 {
                me.show();
            }
        }
    }

    /// Hides instead of being removed, so that it can come back.
    fn touched(&mut self, me: Object, other: Object) {
        if other.name() != self.item.target || self.gone > 0.0 {
            return;
        }
        count("ammo", self.shots);
        hud::say(format!("+{} shots", self.shots));
        if self.returns > 0.0 {
            self.gone = self.returns;
            me.hide();
        } else {
            me.remove();
        }
    }
}
