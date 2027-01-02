use crate::hud;
use maximus::*;

game! {
    /// The rules of the game: drones come in waves, and each wave is larger than the one before.
    pub struct Waves {
        wave: i32 = 0,
        left: i32 = 0,
        pause: f32 = 4.0,
        next: Timer = Timer::new(),
        by_controller: bool = false,
    }
}

/// Seconds between two waves.
const PAUSE: f32 = 6.0;
/// The most drones that fly at once.
const MOST: usize = 6;

impl Game for Waves {
    fn start(&mut self) {
        remember("points", 0);
        self.help();
    }

    fn update(&mut self, dt: f32) {
        if self.wave == 0 && self.by_controller != uses_controller() {
            self.help();
        }
        if !self.next.every(0.8, dt) {
            return;
        }
        let flying = Object::find_all("Drone").len() + Object::find_all("Heavy Drone").len();
        if self.left > 0 {
            if flying < MOST {
                self.bring();
            }
        } else if flying == 0 {
            self.pause -= 0.8;
            if self.pause <= 0.0 {
                self.pause = PAUSE;
                self.wave += 1;
                self.left = 2 + self.wave * 2;
                hud::goal(format!("Wave {}", self.wave));
            } else if self.wave > 0 {
                hud::goal(format!("Wave {} is over. Load your pistol.", self.wave));
            }
        }
    }
}

impl Waves {
    /// Says what to press, on what the person uses.
    fn help(&mut self) {
        self.by_controller = uses_controller();
        let (shoot, load) = match self.by_controller {
            true => (Key::PadR2, Key::PadX),
            false => (Key::MouseLeft, Key::R),
        };
        let (shoot, load) = (button_name(shoot), button_name(load));
        hud::goal(format!(
            "{shoot} shoots, {load} loads. The first drones are on their way."
        ));
    }

    /// Sends the next drone from one of the places that are called `Drone Gate`.
    fn bring(&mut self) {
        let gates = Object::find_all("Drone Gate");
        if gates.is_empty() {
            return;
        }
        let gate = gates[random(0.0, gates.len() as f32 - 0.01) as usize];
        // Every fourth one is a heavy one, from the second wave on.
        let kind = match self.wave > 1 && self.left % 4 == 0 {
            true => "Heavy Drone",
            false => "Drone",
        };
        let place = gate.position() + vec3(random(-1.0, 1.0), random(-0.3, 0.3), random(-1.0, 1.0));
        if let Some(drone) = spawn(kind, place) {
            // It knows that the player is here, and comes.
            if let Some(player) = Object::find("Player") {
                let place = player.position();
                drone.with(|drone: &mut crate::drone::Drone| drone.body.notice(place));
            }
        }
        self.left -= 1;
    }
}
