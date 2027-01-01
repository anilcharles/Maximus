use crate::effects;
use maximus::*;

enemy! {
    /// Flies to the player, keeps some distance and shoots. Its health, speed and sight are in the Inspector.
    pub struct Drone {
        /// How far it goes up and down while it flies, in meters.
        pub hover: f32 = 0.12,
        /// How many points the player gets for it.
        pub worth: i32 = 10,
        height: f32 = 0.0,
        time: f32 = 0.0,
        side: f32 = 1.0,
        turns: Timer = Timer::new(),
    }
}

impl Enemy for Drone {
    fn body() -> Body {
        Body::new()
            .flies()
            .health(50.0)
            .speed(3.0)
            .sight(22.0)
            .reach(10.0)
            .pause(1.6)
    }

    fn start(&mut self, me: Object) {
        self.height = me.position().y;
        self.time = random(0.0, 6.0);
    }

    fn update(&mut self, me: Object, dt: f32) {
        if let Some(target) = self.body.hunt(me, dt) {
            self.attack(me, target);
        }
        // Circles around the player, so that it is harder to hit.
        if self.turns.every(2.5, dt) && random(0.0, 1.0) < 0.5 {
            self.side = -self.side;
        }
        if self.body.sees() {
            let across = me.forward().cross(Vec3::Y) * self.side;
            let way = ray(me.position(), across, 1.5, Some(me));
            if way.is_none() {
                me.set_position(me.position() + across * self.body.speed * 0.4 * dt);
            }
        }
        // Up and down, as if the air carried it.
        self.time += dt;
        let high = self.height + (self.time * 2.2).sin() * self.hover;
        me.set_position(me.position().with_y(high));
    }

    fn attack(&mut self, me: Object, target: Object) {
        let muzzle = me.position() + me.forward() * 0.5 - Vec3::Y * 0.12;
        // Not every shot hits.
        let miss = vec3(random(-0.4, 0.4), random(-0.3, 0.3), random(-0.4, 0.4));
        shoot(
            "Drone Bolt",
            me,
            muzzle,
            target.position() + Vec3::Y * 0.3 + miss - muzzle,
        );
    }

    fn died(&mut self, me: Object) {
        effects::burst("Spark Burst", me.position());
        effects::burst("Smoke Burst", me.position());
        count("points", self.worth);
    }
}
