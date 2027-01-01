use maximus::*;

/// Says something for a few seconds. Every file can use it: `crate::hud::say("Hello!")`.
pub fn say(text: impl std::fmt::Display) {
    remember("says", text.to_string());
}

/// What the player should do now. It stays until it is something else.
pub fn goal(text: impl std::fmt::Display) {
    remember("goal", text.to_string());
}

game! {
    /// Writes over the game: health, the goal, and what somebody says. It runs by itself, without an object.
    pub struct Hud {
        said: String = String::new(),
        left: f32 = 0.0,
        next: Timer = Timer::new(),
    }
}

impl Game for Hud {
    fn update(&mut self, dt: f32) {
        // Ten times a second is often enough for text.
        if !self.next.every(0.1, dt) {
            return;
        }
        let new: String = recall("says");
        if !new.is_empty() {
            self.said = new;
            self.left = 4.0;
            say("");
        }
        self.left -= 0.1;
        if self.left <= 0.0 {
            self.said.clear();
        }

        let mut line = format!("Health {:.0}", recall::<f32>("health"));
        // Only a game with a weapon counts these.
        if knows("loaded") {
            let (loaded, spare) = (recall::<i32>("loaded"), recall::<i32>("ammo"));
            line += &format!("     Ammo {loaded} / {spare}");
        }
        if knows("points") {
            line += &format!("     Points {}", recall::<i32>("points"));
        }
        for text in [recall::<String>("goal"), self.said.clone()] {
            if !text.is_empty() {
                line += "\n";
                line += &text;
            }
        }
        show(line);
    }
}
