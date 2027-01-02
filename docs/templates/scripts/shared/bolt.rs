use crate::effects;
use maximus::*;

projectile! {
    /// What is shot: it flies straight and hurts what it hits. Speed and damage are in the Inspector, so each of them has its own.
    pub struct Bolt {}
}

impl Projectile for Bolt {
    fn flight() -> Flight {
        Flight::new().speed(14.0).damage(8.0).life(3.0)
    }

    fn hit(&mut self, me: Object, hit: Hit) {
        let by = self.flight.shot_by().unwrap_or(me);
        hit.object.hurt(self.flight.damage, by);
        effects::burst("Hit", hit.position + hit.normal * 0.03);
    }
}
