use maximus::*;

script! {
    /// Walks with W A S D or the arrow keys, runs with Shift and jumps with Space. The camera
    /// follows, and the mouse turns it. On a controller, the sticks walk and look, A jumps and pressing
    /// the left stick runs. A character with animations stands, walks, runs and jumps with
    /// those that have such names.
    pub struct Player {
        /// Meters per second.
        pub speed: f32 = 4.0,
        /// Meters per second while Shift is held.
        pub run_speed: f32 = 7.5,
        /// How high it jumps, in meters.
        pub jump: f32 = 1.3,
        /// How far the camera is behind, in meters. 0 sees with the eyes of the player.
        pub camera_distance: f32 = 5.0,
        /// How far above its middle the camera looks, in meters.
        pub camera_height: f32 = 0.7,
        /// How much damage the player takes until the game starts again.
        pub health: f32 = 100.0,
        /// Whoever falls below this height starts again.
        pub lowest: f32 = -30.0,
        home: Vec3 = Vec3::ZERO,
        moving: Vec3 = Vec3::ZERO,
        fall: f32 = 0.0,
        on_floor: bool = false,
        runs: bool = false,
        in_air: f32 = 0.0,
        lies: f32 = 0.0,
        idle: String = String::new(),
        walk: String = String::new(),
        run: String = String::new(),
        air: String = String::new(),
        swim: String = String::new(),
    }
}

const GRAVITY: f32 = 20.0;
/// Seconds from one animation to the next.
const FADE: f32 = 0.2;
/// Seconds that a character lies there until the game starts again.
const LIES: f32 = 3.0;

/// The animation with one of these words in its name. The shortest name is the plainest one.
fn animation(all: &[String], words: &[&str]) -> String {
    let fits = |word: &&str| {
        let names = all
            .iter()
            .filter(|name| name.to_lowercase().contains(*word));
        names.min_by_key(|name| name.len()).cloned()
    };
    words.iter().find_map(fits).unwrap_or_default()
}

impl Script for Player {
    fn start(&mut self, me: Object) {
        self.home = me.position();
        camera::follow(me, self.camera_distance, self.camera_height);
        // Bars and texts of screens can show it.
        remember("health", self.health);
        let all = me.animations();
        self.idle = animation(&all, &["idle", "stand", "breath"]);
        self.walk = animation(&all, &["walk"]);
        self.run = animation(&all, &["run", "jog", "sprint"]);
        self.air = animation(&all, &["fall", "jump", "air"]);
        self.swim = animation(&all, &["swim", "tread"]);
    }

    fn update(&mut self, me: Object, dt: f32) {
        if self.lies > 0.0 {
            self.lies -= dt;
            if self.lies <= 0.0 {
                restart();
            }
            return;
        }
        // Where the keys point to, as the camera sees it.
        let ahead = camera::forward().with_y(0.0).normalize();
        let right = camera::right();
        let (x, y) = walk_keys();
        let way = right * x + ahead * y;
        // Pressing the stick runs until it is let go.
        self.runs = way != Vec3::ZERO && (self.runs || key_pressed(Key::PadL3));
        let speed = if key(Key::Shift) || self.runs {
            self.run_speed
        } else {
            self.speed
        };

        // It takes a moment to get fast and to stop.
        let part = (12.0 * dt).min(1.0);
        self.moving = self.moving.lerp(way * speed, part);

        if self.on_floor && (key_pressed(Key::Space) || key_pressed(Key::PadA)) {
            self.fall = (2.0 * GRAVITY * self.jump).sqrt();
        } else if self.on_floor {
            // Enough to stay on stairs and slopes on the way down.
            self.fall = -2.0;
        } else {
            self.fall -= GRAVITY * dt;
        }
        self.on_floor = me.walk(self.moving.with_y(self.fall));

        if way != Vec3::ZERO {
            me.face(me.position() + self.moving);
            // Characters in files look the other way than everything else.
            if !me.animations().is_empty() {
                me.turn(vec3(0.0, 180.0, 0.0));
            }
        }
        self.animate(me, dt);
        if me.position().y < self.lowest {
            me.set_position(self.home);
            self.fall = 0.0;
        }
    }

    fn hurt(&mut self, me: Object, damage: f32, _by: Object) {
        if self.lies > 0.0 {
            return;
        }
        self.health -= damage;
        remember("health", self.health.max(0.0));
        show(format!("Health: {:.0}", self.health.max(0.0)));
        if self.health <= 0.0 {
            if me.collapse() {
                self.lies = LIES;
            } else {
                restart();
            }
        }
    }
}

impl Player {
    fn animate(&mut self, me: Object, dt: f32) {
        if [&self.idle, &self.walk, &self.run, &self.air]
            .iter()
            .all(|name| name.is_empty())
        {
            return;
        }
        if me.swims() && !self.swim.is_empty() {
            me.play_and_stay(&self.swim, FADE);
            return;
        }
        // Small steps down a stair are no jump.
        self.in_air = if self.on_floor { 0.0 } else { self.in_air + dt };
        if self.in_air > 0.15 && !self.air.is_empty() {
            if self.idle.is_empty() {
                // Standing may have stopped it.
                me.set_animation_speed(1.0);
            }
            me.play_and_stay(&self.air, FADE);
            return;
        }
        let all = [
            (&*self.idle, 0.0),
            (&*self.walk, self.speed),
            (&*self.run, self.run_speed),
        ];
        let known: Vec<_> = all
            .into_iter()
            .filter(|(name, _)| !name.is_empty())
            .collect();
        let speed = self.moving.length();
        if self.idle.is_empty() && speed < 0.1 {
            me.set_animation_speed(0.0);
        } else if !known.is_empty() {
            if self.idle.is_empty() {
                me.set_animation_speed(1.0);
            }
            me.mix(&known, speed, FADE);
        }
    }
}
