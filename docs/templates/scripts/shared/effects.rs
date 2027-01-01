use maximus::*;

/// Brings sparks, smoke or dust to a place for a moment. The name is that of a reusable object, such as
/// `"Spark Burst"`. Every file can use it: `crate::effects::burst("Spark Burst", place)`.
pub fn burst(name: &str, place: Vec3) {
    spawn(name, place);
}

script! {
    /// Goes away by itself after some time. It gets smaller at the end, so that nobody sees it vanish.
    pub struct Effects {
        /// Seconds until it is gone.
        pub life: f32 = 0.5,
        age: f32 = 0.0,
        size: Vec3 = Vec3::ONE,
    }
}

impl Script for Effects {
    fn start(&mut self, me: Object) {
        self.size = me.scale();
    }

    fn update(&mut self, me: Object, dt: f32) {
        self.age += dt;
        let left = (self.life - self.age) / (self.life * 0.4);
        if left <= 0.0 {
            me.remove();
        } else if left < 1.0 {
            me.set_scale(self.size * left.max(0.05));
        }
    }
}
