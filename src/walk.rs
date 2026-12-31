//! Moving through the scene with W A S D and the mouse wheel, without jumps.

use egui::{Key, Vec2};
use glam::Vec3;

use crate::editor::{Editor, Play, Tool};

/// In meters per second.
pub const USUAL_SPEED: f32 = 4.0;
const SLOWEST: f32 = 0.25;
const FASTEST: f32 = 5000.0;
/// The speeds in the menus.
pub const SPEEDS: [f32; 7] = [1.0, 4.0, 15.0, 60.0, 250.0, 1000.0, 4000.0];
const FAST_MULTIPLIER: f32 = 4.0;
/// How long it takes to get most of the way to where the view is going, in seconds.
const SOFTNESS: f32 = 0.07;
/// Letting W go before this chooses the Move tool. After it, W moves the view.
const TAP: f64 = 0.18;

/// What the view is still going to do.
pub struct Walk {
    /// In meters per second.
    pub speed: f32,
    /// The keys that are held: right, up and forward, each from -1 to 1.
    pub way: Vec3,
    pub fast: bool,
    velocity: Vec3,
    /// How much closer it still gets, as the logarithm of the factor.
    zoom: f32,
    turn: Vec2,
    /// When W was pressed, while it can still be for the Move tool.
    tapped: Option<f64>,
}

impl Walk {
    pub fn new(speed: Option<f32>) -> Self {
        let mut walk = Self {
            speed: USUAL_SPEED,
            way: Vec3::ZERO,
            fast: false,
            velocity: Vec3::ZERO,
            zoom: 0.0,
            turn: Vec2::ZERO,
            tapped: None,
        };
        walk.set_speed(speed.unwrap_or(USUAL_SPEED));
        walk
    }

    pub fn set_speed(&mut self, speed: f32) {
        if speed.is_finite() {
            self.speed = speed.clamp(SLOWEST, FASTEST);
        }
    }

    /// Faster or slower, by lines of the mouse wheel.
    pub fn change_speed(&mut self, lines: f32) {
        self.set_speed(self.speed * (lines.clamp(-60.0, 60.0) * 0.18).exp());
    }

    pub fn is_moving(&self) -> bool {
        self.way != Vec3::ZERO
            || self.velocity != Vec3::ZERO
            || self.zoom != 0.0
            || self.turn != Vec2::ZERO
            || self.tapped.is_some()
    }

    /// Stays where it is.
    pub fn halt(&mut self) {
        *self = Self::new(Some(self.speed));
    }

    pub fn zoom(&mut self, amount: f32) {
        self.zoom += amount;
    }

    pub fn turn(&mut self, moved: Vec2) {
        self.turn += moved;
    }
}

/// A speed as the interface shows it.
pub fn speed_text(speed: f32) -> String {
    if speed < 10.0 {
        let text = format!("{speed:.1}");
        format!("{} m/s", text.trim_end_matches(".0"))
    } else {
        format!("{speed:.0} m/s")
    }
}

impl Editor {
    /// Without a button of the mouse, W A S D move the view if nothing else needs them.
    fn can_walk(&self) -> bool {
        !self.flying
            && !self.full_window
            && !self.show_start
            && !self.is_asking()
            && !self.is_tab_open()
            && !(self.game.is_some() && self.play == Play::Playing)
            && self.editing.is_none()
            && self.drag.is_none()
            && self.select_box.is_none()
            && !self.timeline.is_dragging()
    }

    /// Follows the keys that are held. Without `input`, somebody else has them.
    pub fn walk_keys(&mut self, input: Option<&egui::InputState>) {
        let input = input.filter(|_| self.can_walk());
        let Some(input) = input.filter(|input| {
            let modifiers = input.modifiers;
            !modifiers.command && !modifiers.ctrl && !modifiers.alt
        }) else {
            self.walk.way = Vec3::ZERO;
            self.walk.tapped = None;
            return;
        };
        let axis = |positive, negative| {
            f32::from(input.key_down(positive)) - f32::from(input.key_down(negative))
        };
        let (right, mut forward) = (axis(Key::D, Key::A), axis(Key::W, Key::S));
        for event in &input.events {
            let egui::Event::Key {
                key: Key::W,
                pressed,
                repeat: false,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            if !pressed {
                if self.walk.tapped.take().is_some() {
                    self.tool = Tool::Move;
                }
            } else if self.can_edit() && modifiers.is_none() && self.walk.way == Vec3::ZERO {
                self.walk.tapped = Some(input.time);
            }
        }
        // Another key says that W is for moving too.
        let is_over = |since: f64| input.time - since >= TAP || right != 0.0;
        self.walk.tapped = self.walk.tapped.filter(|&since| !is_over(since));
        if self.walk.tapped.is_some() {
            forward = 0.0;
        }
        self.walk.way = Vec3::new(right, 0.0, forward);
        self.walk.fast = input.modifiers.shift;
    }

    /// Moves the view on, towards where the keys and the mouse wheel want it.
    pub fn move_view(&mut self, seconds: f32) {
        let part = 1.0 - (-seconds / SOFTNESS).exp();
        let walk = &mut self.walk;
        let speed = walk.speed * if walk.fast { FAST_MULTIPLIER } else { 1.0 };
        let wanted = self.camera.way(walk.way) * speed;
        walk.velocity = walk.velocity.lerp(wanted, part);
        if wanted == Vec3::ZERO && walk.velocity.length() < walk.speed * 0.01 {
            walk.velocity = Vec3::ZERO;
        }
        self.camera.position += walk.velocity * seconds;
        if walk.velocity != Vec3::ZERO && walk.speed > USUAL_SPEED {
            // In a large landscape, the wheel should not go on in the small steps of what was
            // looked at before.
            self.distance = self.distance.max(walk.speed);
        }
        // What is left at the end is too little to see.
        let zoom = if walk.zoom.abs() < 0.002 { 1.0 } else { part } * walk.zoom;
        let turn = if walk.turn.length() < 0.1 { 1.0 } else { part } * walk.turn;
        walk.zoom -= zoom;
        walk.turn -= turn;
        if zoom != 0.0 {
            self.zoom(zoom.exp());
        }
        if turn != Vec2::ZERO {
            self.orbit(turn);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Command;
    use egui::{Event, Modifiers, RawInput};

    const FRAME: f32 = 1.0 / 60.0;

    struct Test {
        editor: Editor,
        context: egui::Context,
        time: f64,
    }

    impl Test {
        fn new() -> Self {
            let mut editor = Editor::new(None, None);
            editor.run_now(Command::New);
            let context = egui::Context::default();
            Self {
                editor,
                context,
                time: 0.0,
            }
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += f64::from(FRAME);
            let input = RawInput {
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let editor = &mut self.editor;
            let mut output = self.context.run_ui(input, |ui| {
                ui.input(|input| {
                    editor.shortcuts(input);
                    editor.walk_keys(Some(input));
                });
            });
            output.textures_delta.clear();
            editor.move_view(FRAME);
        }

        fn key(&mut self, key: Key, pressed: bool) {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
        }

        fn wait(&mut self, frames: usize) {
            for _ in 0..frames {
                self.frame(Vec::new());
            }
        }

        fn went(&self, start: Vec3) -> Vec3 {
            let moved = self.editor.camera.position - start;
            let [right, _] = self.editor.camera.sides();
            Vec3::new(
                moved.dot(right),
                0.0,
                moved.dot(self.editor.camera.forward()),
            )
        }
    }

    #[test]
    fn holding_a_key_moves_the_view_and_letting_go_stops_it() {
        for (key, way) in [
            (Key::W, Vec3::Z),
            (Key::S, Vec3::NEG_Z),
            (Key::A, Vec3::NEG_X),
            (Key::D, Vec3::X),
        ] {
            let mut test = Test::new();
            test.editor.tool = Tool::Rotate;
            let start = test.editor.camera.position;
            test.key(key, true);
            test.wait(60);
            assert!(test.went(start).dot(way) > 2.0, "{key:?}");
            test.key(key, false);
            test.wait(40);
            assert!(!test.editor.walk.is_moving());
            assert!(test.editor.tool == Tool::Rotate);
        }
    }

    #[test]
    fn a_short_press_of_w_only_chooses_the_move_tool() {
        let mut test = Test::new();
        test.editor.tool = Tool::Rotate;
        let start = test.editor.camera.position;
        test.key(Key::W, true);
        test.wait(4);
        test.key(Key::W, false);
        assert!(test.editor.tool == Tool::Move);
        test.wait(10);
        assert_eq!(test.editor.camera.position, start);
    }

    #[test]
    fn keys_do_not_move_the_view_behind_something_else() {
        let mut test = Test::new();
        let start = test.editor.camera.position;
        test.editor.show_about = true;
        test.key(Key::D, true);
        test.wait(20);
        assert_eq!(test.editor.camera.position, start);
        // Losing the window ends it too.
        test.editor.show_about = false;
        test.wait(5);
        assert!(test.editor.walk.is_moving());
        test.frame(vec![Event::WindowFocused(false)]);
        test.wait(60);
        assert!(!test.editor.walk.is_moving());
    }

    #[test]
    fn the_wheel_is_spread_over_frames_and_arrives() {
        let mut test = Test::new();
        let before = test.editor.distance;
        test.editor.walk.zoom(0.5);
        let mut steps = Vec::new();
        while test.editor.walk.is_moving() {
            let last = test.editor.distance;
            test.wait(1);
            steps.push(last - test.editor.distance);
        }
        assert!((10..60).contains(&steps.len()), "{}", steps.len());
        assert!(steps[0] < before * 0.12, "{steps:?}");
        assert!((test.editor.distance - before / 0.5f32.exp()).abs() < 1e-3 * before);
    }

    #[test]
    fn it_is_as_fast_at_any_frame_rate() {
        let went = |frames: usize| {
            let mut editor = Editor::new(None, None);
            let start = editor.camera.position;
            editor.walk.way = Vec3::Z;
            for _ in 0..frames {
                editor.move_view(2.0 / frames as f32);
            }
            editor.camera.position.distance(start)
        };
        assert!((went(30) - went(240)).abs() < 0.2);
    }

    #[test]
    fn the_speed_has_limits() {
        let mut walk = Walk::new(Some(f32::NAN));
        assert_eq!(walk.speed, USUAL_SPEED);
        walk.change_speed(1000.0);
        assert_eq!(walk.speed, FASTEST);
        walk.change_speed(-1000.0);
        assert_eq!(walk.speed, SLOWEST);
        assert_eq!(speed_text(4.0), "4 m/s");
        assert_eq!(speed_text(0.25), "0.2 m/s");
        assert_eq!(speed_text(250.0), "250 m/s");
    }
}
