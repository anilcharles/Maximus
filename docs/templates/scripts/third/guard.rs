use crate::effects;
use maximus::*;

enemy! {
    /// Walks back and forth until it sees the player. Then it runs there and pushes. It gives up when it has not
    /// seen the player for some seconds.
    pub struct Guard {
        /// Where it walks to and back, seen from where it starts, in meters: to the right, up, and back.
        pub patrol: Vec3 = vec3(6.0, 0.0, 0.0),
        /// Meters per second while nobody is seen.
        pub patrol_speed: f32 = 1.4,
        /// Seconds that it looks around at each end.
        pub waits: f32 = 2.0,
        home: Vec3 = Vec3::ZERO,
        goes_out: bool = true,
        rest: f32 = 0.0,
        alarm: f32 = 0.0,
        last: Vec3 = Vec3::ZERO,
        pace: f32 = 0.0,
    }
}

impl Enemy for Guard {
    fn body() -> Body {
        Body::new()
            .speed(4.4)
            .sight(11.0)
            .reach(1.3)
            .damage(20.0)
            .pause(1.0)
    }

    fn start(&mut self, me: Object) {
        self.home = me.position();
        self.last = self.home;
    }

    fn update(&mut self, me: Object, dt: f32) {
        // Someone who is seen, or was seen a moment ago.
        self.alarm = if self.body.sees() {
            4.0
        } else {
            self.alarm - dt
        };
        if self.alarm > 0.0 {
            if let Some(target) = self.body.hunt(me, dt) {
                self.attack(me, target);
            }
        } else {
            self.look_out(me, dt);
            self.walk_around(me, dt);
        }

        // Its legs are as fast as it really is.
        let now = me.position();
        let speed = (now - self.last).with_y(0.0).length() / dt;
        self.pace += (speed - self.pace) * (8.0 * dt).min(1.0);
        self.last = now;
        me.mix(
            &[("Idle", 0.0), ("Walk", 1.4), ("Run", 4.4)],
            self.pace,
            0.2,
        );
    }

    fn attack(&mut self, me: Object, target: Object) {
        target.hurt(self.body.damage, me);
        effects::burst("Hit", target.position() + Vec3::Y * 0.3);
    }
}

impl Guard {
    /// Sees only what is in front of it, so the player can sneak past.
    fn look_out(&mut self, me: Object, _dt: f32) {
        let Some(player) = Object::find("Player") else {
            return;
        };
        let (eyes, to) = (
            me.position() + Vec3::Y * 0.6,
            player.position() - me.position(),
        );
        // Characters in files look the other way than everything else.
        let ahead = me.forward() * -1.0;
        let is_in_front = to.normalize().dot(ahead) > 0.35 || to.length() < 2.0;
        if to.length() > self.body.sight || !is_in_front {
            return;
        }
        let goal = player.position() + Vec3::Y * 0.4;
        let hit = ray(eyes, goal - eyes, 30.0, Some(me));
        if hit.is_some_and(|hit| hit.object == player) {
            self.alarm = 4.0;
            self.body.notice(player.position());
        }
    }

    fn walk_around(&mut self, me: Object, dt: f32) {
        self.rest -= dt;
        let goal = if self.goes_out {
            self.home + self.patrol
        } else {
            self.home
        };
        let way = (goal - me.position()).with_y(0.0);
        if self.rest > 0.0 || way.length() < 0.3 {
            if self.rest <= 0.0 {
                self.goes_out = !self.goes_out;
                self.rest = self.waits;
            }
            self.body.go(me, Vec3::ZERO, dt);
            return;
        }
        me.face(me.position() - way);
        self.body.go(me, way.normalize() * self.patrol_speed, dt);
    }
}
