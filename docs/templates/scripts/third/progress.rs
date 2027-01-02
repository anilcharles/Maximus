use crate::{hud, player::Player};
use maximus::*;

/// The name of the saved game. A game where players choose between several ones has more.
const NAME: &str = "checkpoint";

/// Saves what is remembered, such as the last checkpoint and the key cards.
pub fn save() {
    match save_game(NAME) {
        true => hud::say("The game is saved."),
        false => hud::say("The game could not be saved."),
    }
}

/// Starts from the beginning. The saved game goes, because this one was played to its end.
pub fn start_over() {
    delete_game(NAME);
    new_game();
}

game! {
    /// Goes on at the last checkpoint with L, or the small button left of the middle on a controller, also after the game was closed. It runs by itself, without an
    /// object.
    pub struct Progress {
        has_begun: bool = false,
    }
}

impl Game for Progress {
    fn update(&mut self, _dt: f32) {
        if !self.has_begun {
            self.has_begun = true;
            self.begin();
        }
        if (key_pressed(Key::L) || key_pressed(Key::PadBack)) && !load_game(NAME) {
            hud::say("Nothing is saved yet.");
        }
    }
}

impl Progress {
    fn begin(&mut self) {
        if !recall::<bool>("has begun") {
            remember("has begun", true);
            if let Some(saved) = saved_games().first() {
                hud::say(format!(
                    "Press {} to go on where you were on {}.",
                    button_name(if uses_controller() {
                        Key::PadBack
                    } else {
                        Key::L
                    }),
                    saved.when
                ));
            }
        }
        // A level that has just begun has none.
        if !knows("checkpoint") {
            return;
        }
        let place = recall("checkpoint");
        for player in Object::all_with::<Player>() {
            player.with(|player: &mut Player| player.set_home(place));
            player.set_position(place);
        }
    }
}
