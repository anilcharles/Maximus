use crate::effects;
use maximus::*;

script! {
    /// Explodes when it was shot, and hurts everything close to it, also other barrels.
    pub struct Barrel {
        pub health: f32 = 20.0,
        /// How much damage it does right beside it.
        pub damage: f32 = 120.0,
        /// How far it reaches, in meters.
        pub reach: f32 = 5.0,
        /// Seconds from the shot to the explosion.
        pub fuse: f32 = 0.15,
        burns: f32 = -1.0,
    }
}

impl Script for Barrel {
    fn hurt(&mut self, _me: Object, damage: f32, _by: Object) {
        self.health -= damage;
        if self.health <= 0.0 && self.burns < 0.0 {
            self.burns = self.fuse;
        }
    }

    fn update(&mut self, me: Object, dt: f32) {
        if self.burns < 0.0 {
            return;
        }
        self.burns -= dt;
        if self.burns >= 0.0 {
            return;
        }
        let middle = me.position() + Vec3::Y * 0.5;
        for name in ["Blast", "Blast Fire", "Smoke Burst"] {
            effects::burst(name, middle);
        }
        for other in me.nearby(self.reach) {
            let far = other.position().distance(middle);
            other.hurt(self.damage * (1.0 - far / self.reach).max(0.1), me);
            other.push((other.position() - middle).normalize() * 200.0);
        }
        me.remove();
    }
}
