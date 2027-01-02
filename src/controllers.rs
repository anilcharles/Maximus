//! Game controllers: what is held on all that are connected, as one. They come and go while a game runs,
//! and one that is gone holds nothing.

use std::collections::HashSet;

use gilrs::{Axis, EventType, Gilrs, GilrsBuilder};

/// A button of a controller, by its place. The letters are those of an Xbox controller: on one from Sony, A
/// is the cross, B the circle, X the square and Y the triangle.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Pad {
    A,
    B,
    X,
    Y,
    Up,
    Down,
    Left,
    Right,
    L1,
    R1,
    L2,
    R2,
    L3,
    R3,
    Start,
    Back,
}

const BUTTONS: [(gilrs::Button, Pad); 16] = {
    use gilrs::Button::*;
    [
        (South, Pad::A),
        (East, Pad::B),
        (West, Pad::X),
        (North, Pad::Y),
        (DPadUp, Pad::Up),
        (DPadDown, Pad::Down),
        (DPadLeft, Pad::Left),
        (DPadRight, Pad::Right),
        (LeftTrigger, Pad::L1),
        (RightTrigger, Pad::R1),
        (LeftTrigger2, Pad::L2),
        (RightTrigger2, Pad::R2),
        (LeftThumb, Pad::L3),
        (RightThumb, Pad::R3),
        (Start, Pad::Start),
        (Select, Pad::Back),
    ]
};

/// Who made the controller, since each calls its buttons something else. Scripts get it as a number.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Maker {
    /// Most others name them as Microsoft does.
    #[default]
    Microsoft,
    Sony,
    Nintendo,
}

impl Maker {
    /// By the number that each maker has for everything with a USB plug.
    fn of(number: Option<u16>) -> Self {
        match number {
            Some(0x054c) => Self::Sony,
            Some(0x057e) => Self::Nintendo,
            _ => Self::Microsoft,
        }
    }
}

/// A stick that is let go is never exactly in the middle, and never quite reaches its edge.
const REST: f32 = 0.15;
const EDGE: f32 = 0.95;
/// A trigger that is let go may not say exactly 0 either.
const TRIGGER_REST: f32 = 0.05;
/// A trigger counts as a button from here on, until it is clearly back.
pub const PULLED: f32 = 0.4;
const LET_GO: f32 = 0.25;
/// How far a stick has to be for the menu to go one row on, and how long until it does so again.
const TILTED: f32 = 0.6;
const FIRST_REPEAT: f32 = 0.45;
const NEXT_REPEAT: f32 = 0.13;

/// Where everything is now.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct State {
    pub held: HashSet<Pad>,
    /// The left one and the right one: to the right, and up. Nowhere further than 1 from the middle.
    pub sticks: [[f32; 2]; 2],
    /// From 0 to 1.
    pub triggers: [f32; 2],
}

impl State {
    fn new(held: impl Iterator<Item = Pad>, sticks: [[f32; 2]; 2], triggers: [f32; 2]) -> Self {
        let pulled = |value: f32| ((value - TRIGGER_REST) / (1.0 - TRIGGER_REST)).clamp(0.0, 1.0);
        Self {
            held: held.collect(),
            sticks: sticks.map(steady),
            triggers: triggers.map(pulled),
        }
    }

    /// Adds another controller, so that it doesn't matter which one is used.
    fn add(&mut self, other: State) {
        let length = |[x, y]: [f32; 2]| x.hypot(y);
        self.held.extend(other.held);
        for (known, given) in self.sticks.iter_mut().zip(other.sticks) {
            if length(given) > length(*known) {
                *known = given;
            }
        }
        for (known, given) in self.triggers.iter_mut().zip(other.triggers) {
            *known = known.max(given);
        }
    }

    pub fn is_used(&self) -> bool {
        !self.held.is_empty() || self.sticks != [[0.0; 2]; 2] || self.triggers != [0.0; 2]
    }
}

/// Without the small movements of a stick that nobody touches, and with its full way.
fn steady([x, y]: [f32; 2]) -> [f32; 2] {
    let length = x.hypot(y);
    if !length.is_finite() || length <= REST {
        return [0.0; 2];
    }
    let full = ((length - REST) / (EDGE - REST)).min(1.0);
    [x / length * full, y / length * full]
}

/// What the stick does to the camera: slow close to the middle, to aim, and fast at its edge.
pub fn look_way([x, y]: [f32; 2]) -> [f32; 2] {
    let length = x.hypot(y);
    [x * length, y * length]
}

/// What changed since the last time.
#[derive(Default, Debug)]
pub struct News {
    /// The buttons that were pressed or let go, in this order.
    pub buttons: Vec<(Pad, bool)>,
    /// One of them was pulled out, or has no power left.
    pub is_gone: bool,
}

/// The direction in which a menu goes on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Default)]
pub struct Controllers {
    /// Nothing if this system can't tell. The mouse and the keyboard still work then.
    gilrs: Option<Gilrs>,
    pub state: State,
    /// Of the one that was used last.
    pub maker: Maker,
    /// The menu is closed, or what was held when it opened still is.
    waits: bool,
    /// Where a menu is led to, and when it goes on by itself.
    way: Option<(Way, f32)>,
}

impl Controllers {
    /// The ones of this computer.
    pub fn open() -> Self {
        // Its own filters leave a cross in the middle of each stick, where `steady` leaves a circle.
        let gilrs = GilrsBuilder::new().with_default_filters(false).build();
        let gilrs = gilrs
            .inspect_err(|error| log::warn!("no controllers can be used: {error}"))
            .ok();
        Self {
            gilrs,
            ..Self::default()
        }
    }

    pub fn is_connected(&self) -> bool {
        let all = self.gilrs.as_ref().map(Gilrs::gamepads);
        all.is_some_and(|mut all| all.next().is_some())
    }

    /// Call for every frame.
    pub fn read(&mut self) -> News {
        let Some(gilrs) = &mut self.gilrs else {
            return News::default();
        };
        let (mut tapped, mut is_gone) = (Vec::new(), false);
        while let Some(event) = gilrs.next_event() {
            match event.event {
                EventType::ButtonPressed(button, _) => {
                    tapped.extend(BUTTONS.iter().find(|known| known.0 == button));
                }
                EventType::Connected => {
                    log::info!("{} is connected", gilrs.gamepad(event.id).name());
                }
                EventType::Disconnected => {
                    log::info!("{} is gone", gilrs.gamepad(event.id).name());
                    is_gone = true;
                }
                _ => {}
            }
        }
        let mut now = State::default();
        for (_, pad) in gilrs.gamepads() {
            let held = BUTTONS.iter().filter(|(button, _)| pad.is_pressed(*button));
            // The cross of many controllers is no buttons, but two axes.
            let value = |axis| pad.value(axis);
            let [x, y] = [Axis::DPadX, Axis::DPadY].map(value);
            let cross = [
                (Pad::Left, x < -0.5),
                (Pad::Right, x > 0.5),
                (Pad::Down, y < -0.5),
                (Pad::Up, y > 0.5),
            ];
            let cross = cross.into_iter().filter(|(_, held)| *held);
            let held = held.map(|(_, pad)| *pad).chain(cross.map(|(pad, _)| pad));
            let held = held.filter(|pad| ![Pad::L2, Pad::R2].contains(pad));
            let at = |axis| pad.value(axis);
            let sticks = [
                [at(Axis::LeftStickX), at(Axis::LeftStickY)],
                [at(Axis::RightStickX), at(Axis::RightStickY)],
            ];
            // Those of some controllers are only buttons, and say nothing in between.
            let pulled = |button| {
                let value = pad.button_data(button).map_or(0.0, |data| data.value());
                value.max(f32::from(pad.is_pressed(button) && value == 0.0))
            };
            let triggers = [
                pulled(gilrs::Button::LeftTrigger2),
                pulled(gilrs::Button::RightTrigger2),
            ];
            let own = State::new(held, sticks, triggers);
            if own.is_used() {
                self.maker = Maker::of(pad.vendor_id());
            }
            now.add(own);
        }
        let tapped = tapped.into_iter().map(|(_, pad)| pad);
        News {
            buttons: self.change(now, tapped),
            is_gone,
        }
    }

    /// Takes over where everything is, and says which buttons are different. Those that were `tapped` may
    /// have been let go already.
    fn change(&mut self, mut now: State, tapped: impl Iterator<Item = Pad>) -> Vec<(Pad, bool)> {
        for (pad, value) in [Pad::L2, Pad::R2].into_iter().zip(now.triggers) {
            let least = match self.state.held.contains(&pad) {
                true => LET_GO,
                false => PULLED,
            };
            if value > least {
                now.held.insert(pad);
            }
        }
        let before = std::mem::replace(&mut self.state, now);
        let held = &self.state.held;
        let mut changes: Vec<_> = before
            .held
            .difference(held)
            .map(|pad| (*pad, false))
            .collect();
        changes.extend(held.difference(&before.held).map(|pad| (*pad, true)));
        for pad in tapped.filter(|pad| ![Pad::L2, Pad::R2].contains(pad)) {
            if !held.contains(&pad) && !before.held.contains(&pad) {
                changes.extend([(pad, true), (pad, false)]);
            }
        }
        changes
    }

    /// No menu is open. What is held when one opens, such as the stick for walking, doesn't lead through it.
    pub fn lead_nowhere(&mut self) {
        self.waits = true;
    }

    /// Where a menu goes now: once when the left stick or the cross is pressed, and again and again while it
    /// is held.
    pub fn lead(&mut self, dt: f32) -> Option<Way> {
        let [x, y] = self.state.sticks[0];
        let held = |pad| self.state.held.contains(&pad);
        let upright = y.abs() >= x.abs();
        let way = if held(Pad::Up) || upright && y > TILTED {
            Way::Up
        } else if held(Pad::Down) || upright && y < -TILTED {
            Way::Down
        } else if held(Pad::Left) || !upright && x < -TILTED {
            Way::Left
        } else if held(Pad::Right) || !upright && x > TILTED {
            Way::Right
        } else {
            (self.way, self.waits) = (None, false);
            return None;
        };
        if self.waits {
            return None;
        }
        match &mut self.way {
            Some((known, left)) if *known == way => {
                *left -= dt;
                if *left > 0.0 {
                    return None;
                }
                *left = NEXT_REPEAT;
            }
            _ => self.way = Some((way, FIRST_REPEAT)),
        }
        Some(way)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(held: &[Pad], left: [f32; 2], triggers: [f32; 2]) -> State {
        State::new(held.iter().copied(), [left, [0.0; 2]], triggers)
    }

    #[test]
    fn a_stick_rests_in_a_circle_and_reaches_its_edge() {
        assert_eq!(steady([0.1, -0.1]), [0.0, 0.0]);
        assert_eq!(steady([0.0, 0.97]), [0.0, 1.0]);
        // A square one goes further into the corners.
        let [x, y] = steady([1.0, 1.0]);
        assert!((x.hypot(y) - 1.0).abs() < 1e-5, "{x} {y}");
        let [x, _] = steady([REST + 0.01, 0.0]);
        assert!(x > 0.0 && x < 0.05, "{x}");
        assert_eq!(steady([f32::NAN, 0.0]), [0.0, 0.0]);
    }

    #[test]
    fn a_controller_that_is_gone_holds_nothing() {
        let mut all = Controllers::default();
        let none = || std::iter::empty();
        let now = state(&[Pad::A], [0.0, 1.0], [0.0, 1.0]);
        let mut pressed = all.change(now, none());
        pressed.sort_by_key(|(pad, _)| *pad as u8);
        assert_eq!(pressed, [(Pad::A, true), (Pad::R2, true)]);
        // Between the two limits it stays as it was.
        let now = state(&[Pad::A], [0.0, 1.0], [0.3, 0.3]);
        assert_eq!(all.change(now, none()), []);
        let mut pressed = all.change(State::default(), none());
        pressed.sort_by_key(|(pad, _)| *pad as u8);
        assert_eq!(pressed, [(Pad::A, false), (Pad::R2, false)]);
        assert!(!all.state.is_used());
    }

    #[test]
    fn a_short_tap_is_not_lost() {
        let mut all = Controllers::default();
        let pressed = all.change(State::default(), [Pad::B].into_iter());
        assert_eq!(pressed, [(Pad::B, true), (Pad::B, false)]);
    }

    #[test]
    fn a_stick_leads_through_a_menu() {
        let mut all = Controllers {
            state: state(&[], [0.1, -1.0], [0.0; 2]),
            ..Controllers::default()
        };
        let steps = (0..60)
            .filter_map(|_| all.lead(1.0 / 60.0))
            .collect::<Vec<_>>();
        assert!((4..=6).contains(&steps.len()), "{steps:?}");
        assert!(steps.iter().all(|way| *way == Way::Down));
        all.state = State::default();
        assert_eq!(all.lead(0.1), None);
        all.state = state(&[Pad::Left], [0.0; 2], [0.0; 2]);
        assert_eq!(all.lead(0.1), Some(Way::Left));

        // Whoever still walks when the menu opens stays in its first row.
        all.state = state(&[], [0.0, 1.0], [0.0; 2]);
        all.lead_nowhere();
        assert!((0..60).all(|_| all.lead(0.1).is_none()));
        all.state = State::default();
        assert_eq!(all.lead(0.1), None);
        all.state = state(&[], [0.0, 1.0], [0.0; 2]);
        assert_eq!(all.lead(0.1), Some(Way::Up));
    }
}
