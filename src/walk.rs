//! Moving through the scene with W A S D and the mouse wheel, without jumps.

use egui::{Key, Vec2};
use glam::Vec3;

use crate::{
    editor::{Editor, Play, Tool},
    widgets::short_number,
};

/// In meters per second.
pub const USUAL_SPEED: f32 = 4.0;
/// The speeds that can be chosen.
pub const SLOWEST: f32 = 0.25;
pub const FASTEST: f32 = 5000.0;
/// The speeds in the menus.
pub const SPEEDS: [f32; 7] = [1.0, 4.0, 15.0, 60.0, 250.0, 1000.0, 4000.0];
/// How much scrolling does, compared with what is usual.
pub const USUAL_SCROLLING: f32 = 1.0;
/// The limits of what can be chosen.
pub const LEAST_SCROLLING: f32 = 0.1;
pub const MOST_SCROLLING: f32 = 10.0;
/// The choices in the menus.
pub const SCROLLING: [f32; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];
const FAST_MULTIPLIER: f32 = 4.0;
/// How long it takes to get most of the way to where the view is going, in seconds.
const SOFTNESS: f32 = 0.07;
/// Letting W go before this chooses the Move tool. After it, W moves the view.
const TAP: f64 = 0.18;

/// The keys that move the view.
pub const KEYS: [Key; 4] = [Key::W, Key::A, Key::S, Key::D];

/// What the view is still going to do.
pub struct Walk {
    /// In meters per second.
    pub speed: f32,
    /// How much the mouse wheel, two fingers on a trackpad and pinching do. 1 is usual.
    pub scrolling: f32,
    /// The keys that are held: right, up and forward, each from -1 to 1.
    pub way: Vec3,
    /// Which of `KEYS` are held without a button of the mouse.
    pub held: [bool; 4],
    pub fast: bool,
    velocity: Vec3,
    /// How far it moved since it last stood still.
    went: f32,
    /// How much closer it still gets, as the logarithm of the factor.
    zoom: f32,
    turn: Vec2,
    /// When W was pressed, while it can still be for the Move tool.
    tapped: Option<f64>,
}

impl Walk {
    pub fn new(speed: Option<f32>, scrolling: Option<f32>) -> Self {
        let mut walk = Self {
            speed: USUAL_SPEED,
            scrolling: USUAL_SCROLLING,
            way: Vec3::ZERO,
            held: [false; 4],
            went: 0.0,
            fast: false,
            velocity: Vec3::ZERO,
            zoom: 0.0,
            turn: Vec2::ZERO,
            tapped: None,
        };
        walk.set_speed(speed.unwrap_or(USUAL_SPEED));
        walk.set_scrolling(scrolling.unwrap_or(USUAL_SCROLLING));
        walk
    }

    pub fn set_speed(&mut self, speed: f32) {
        if speed.is_finite() {
            self.speed = speed.clamp(SLOWEST, FASTEST);
        }
    }

    pub fn set_scrolling(&mut self, scrolling: f32) {
        if scrolling.is_finite() {
            self.scrolling = scrolling.clamp(LEAST_SCROLLING, MOST_SCROLLING);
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

    /// Ends what is left of a movement. Keys that are held start a new one.
    pub fn halt(&mut self) {
        (self.velocity, self.went) = (Vec3::ZERO, 0.0);
        (self.zoom, self.turn) = (0.0, Vec2::ZERO);
    }

    pub fn is_zooming(&self) -> bool {
        self.zoom != 0.0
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

/// How much scrolling does, as the interface shows it.
pub fn scrolling_text(scrolling: f32) -> String {
    format!("{}×", short_number(f64::from(scrolling)))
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
        let Some(input) = input.filter(|_| self.can_walk()) else {
            self.walk.held = [false; 4];
            self.walk.way = Vec3::ZERO;
            self.walk.tapped = None;
            return;
        };
        for event in &input.events {
            let (key, letter, pressed, modifiers) = match event {
                // By where they are on the keyboard, as while flying.
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed,
                    repeat: false,
                    modifiers,
                } => (physical_key.unwrap_or(*key), *key, *pressed, *modifiers),
                egui::Event::WindowFocused(false) => {
                    self.walk.held = [false; 4];
                    self.walk.tapped = None;
                    continue;
                }
                _ => continue,
            };
            let Some(place) = KEYS.iter().position(|known| *known == key) else {
                continue;
            };
            let is_first = self.walk.held == [false; 4];
            // With Cmd, it does something else, also after Cmd was let go.
            let is_plain = !modifiers.command && !modifiers.ctrl && !modifiers.alt;
            let was_held = std::mem::replace(&mut self.walk.held[place], pressed && is_plain);
            if (key, letter) != (Key::W, Key::W) {
                continue;
            }
            if !pressed {
                if self.walk.tapped.take().is_some() {
                    self.tool = Tool::Move;
                }
            } else if self.can_edit() && modifiers.is_none() && is_first && !was_held {
                self.walk.tapped = Some(input.time);
            }
        }
        let [w, a, s, d] = self.walk.held.map(f32::from);
        // Another key says that W is for moving too.
        let is_over = |since: f64| input.time - since >= TAP || d != 0.0 || a != 0.0;
        self.walk.tapped = self.walk.tapped.filter(|&since| !is_over(since));
        let w = if self.walk.tapped.is_some() { 0.0 } else { w };
        self.walk.way = Vec3::new(d - a, 0.0, w - s);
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
            (walk.velocity, walk.went) = (Vec3::ZERO, 0.0);
        }
        walk.went += walk.velocity.length() * seconds;
        self.camera.position += walk.velocity * seconds;
        if walk.velocity != Vec3::ZERO && walk.speed > USUAL_SPEED {
            // Far from what was looked at before, the wheel should not go on in the small steps
            // that were right there.
            self.distance = self.distance.max(walk.speed.min(walk.went));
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
    use crate::{
        document::{Object, Shape},
        editor::Command,
        mesh_edit::MeshCommand,
    };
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
        test.key(Key::D, false);
        test.key(Key::D, true);
        test.wait(5);
        assert!(test.editor.walk.is_moving());
        test.frame(vec![Event::WindowFocused(false)]);
        test.wait(60);
        assert!(!test.editor.walk.is_moving());
    }

    #[test]
    fn w_chooses_the_move_tool_while_a_mesh_is_edited() {
        let mut test = Test::new();
        let mut cube = test.editor.document.objects.iter();
        let cube = cube.position(Object::can_be_modelled).unwrap();
        test.editor.run_now(Command::Select(Some(cube)));
        test.editor.run_now(Command::Mesh(MeshCommand::Toggle));
        assert!(test.editor.editing.is_some());
        test.editor.tool = Tool::Rotate;
        test.key(Key::W, true);
        assert!(test.editor.tool == Tool::Move);
        assert!(!test.editor.walk.is_moving());
    }

    #[test]
    fn a_key_of_a_shortcut_does_not_move_the_view() {
        let mut test = Test::new();
        let start = test.editor.camera.position;
        test.frame(vec![Event::Key {
            key: Key::D,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }]);
        test.wait(10);
        assert_eq!(test.editor.camera.position, start);
    }

    #[test]
    fn a_small_step_leaves_the_point_to_turn_around() {
        let mut test = Test::new();
        test.editor.walk.set_speed(15.0);
        let before = test.editor.distance;
        test.key(Key::D, true);
        test.wait(4);
        test.key(Key::D, false);
        test.wait(40);
        assert_eq!(test.editor.distance, before);
        // Hundreds of meters away, it is another place.
        test.editor.walk.set_speed(1000.0);
        test.key(Key::D, true);
        test.wait(60);
        assert!(test.editor.distance > 100.0);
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

    /// How far each of some turns of the wheel moves the view.
    fn turns(test: &mut Test, count: usize) -> Vec<f32> {
        let turns = (0..count).map(|_| {
            let before = test.editor.camera.position;
            test.editor.zoom_softly(0.12);
            while test.editor.walk.is_zooming() {
                test.wait(1);
            }
            before.distance(test.editor.camera.position)
        });
        turns.collect()
    }

    #[test]
    fn the_wheel_always_finds_a_way_forward() {
        let mut test = Test::new();
        let place = Vec3::new(3.0, 1.0, 3.0);
        // At the sky, however close the point to turn around got.
        test.editor
            .look_from(place, place + Vec3::new(0.0, 1.0, -1.0) * 300.0);
        let steps = turns(&mut test, 60);
        assert!(steps.iter().all(|step| *step > 0.3), "{steps:?}");
        // Also if that was already very close.
        test.editor.look_from(place, place + Vec3::Y * 0.2);
        let steps = turns(&mut test, 9);
        assert!(steps.iter().all(|step| *step > 0.3), "{steps:?}");
        // At the ground, from far up: quickly at first, and slowly at the end.
        test.editor
            .look_from(Vec3::new(3.0, 500.0, 3.0), Vec3::new(3.0, 498.0, 2.999));
        let steps = turns(&mut test, 60);
        assert!(steps[2] > 30.0, "{steps:?}");
        assert!(steps[52] < 0.3, "{steps:?}");
        assert!(steps.iter().all(|step| *step > 0.02), "{steps:?}");
        // What is focused on counts, also where the ground is seen through its hole.
        let mut ring = Object::new(Shape::Torus);
        ring.position = Vec3::new(3.0, 40.0, 3.0);
        test.editor.document.objects.push(ring);
        test.editor.selected = vec![test.editor.document.objects.len() - 1];
        test.editor
            .look_from(Vec3::new(3.0, 43.0, 3.0), Vec3::new(3.0, 40.0, 2.999));
        let steps = turns(&mut test, 3);
        assert!(steps[0] < 0.4, "{steps:?}");
        // But not something large that the view is inside of.
        let index = test.editor.selected[0];
        test.editor.document.objects[index].scale = Vec3::splat(900.0);
        test.editor
            .look_from(Vec3::new(3.0, 500.0, 3.0), Vec3::new(3.0, 499.0, 2.999));
        let steps = turns(&mut test, 60);
        assert!(test.editor.camera.position.y < 2.0, "{steps:?}");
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
        let mut walk = Walk::new(Some(f32::NAN), Some(f32::NAN));
        assert_eq!(walk.speed, USUAL_SPEED);
        assert_eq!(walk.scrolling, USUAL_SCROLLING);
        walk.set_scrolling(0.0);
        assert_eq!(walk.scrolling, LEAST_SCROLLING);
        walk.set_scrolling(1e9);
        assert_eq!(walk.scrolling, MOST_SCROLLING);
        assert_eq!(scrolling_text(0.25), "0.25×");
        walk.change_speed(1000.0);
        assert_eq!(walk.speed, FASTEST);
        walk.change_speed(-1000.0);
        assert_eq!(walk.speed, SLOWEST);
        assert_eq!(speed_text(4.0), "4 m/s");
        assert_eq!(speed_text(0.25), "0.2 m/s");
        assert_eq!(speed_text(250.0), "250 m/s");
    }
}
