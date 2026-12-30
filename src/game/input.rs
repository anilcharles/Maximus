//! The keyboard and the mouse.

use std::collections::HashSet;

use bevy_ecs::prelude::*;
use glam::{Vec2, Vec3};
use winit::keyboard::KeyCode;

macro_rules! keys {
    ($($key:ident = $code:ident),* $(,)?) => {
        /// A key, by its place on a US keyboard. So `W`, `A`, `S` and `D` are next to each other on
        /// every keyboard.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum Key { $($key),* }

        impl Key {
            pub(super) const ALL: &[Self] = &[$(Self::$key),*];

            pub(super) fn from_code(code: KeyCode) -> Option<Self> {
                match code {
                    $(KeyCode::$code => Some(Self::$key),)*
                    _ => None,
                }
            }
        }
    };
}

keys! {
    A = KeyA, B = KeyB, C = KeyC, D = KeyD, E = KeyE, F = KeyF, G = KeyG, H = KeyH, I = KeyI,
    J = KeyJ, K = KeyK, L = KeyL, M = KeyM, N = KeyN, O = KeyO, P = KeyP, Q = KeyQ, R = KeyR,
    S = KeyS, T = KeyT, U = KeyU, V = KeyV, W = KeyW, X = KeyX, Y = KeyY, Z = KeyZ,
    Num0 = Digit0, Num1 = Digit1, Num2 = Digit2, Num3 = Digit3, Num4 = Digit4,
    Num5 = Digit5, Num6 = Digit6, Num7 = Digit7, Num8 = Digit8, Num9 = Digit9,
    Up = ArrowUp, Down = ArrowDown, Left = ArrowLeft, Right = ArrowRight,
    Space = Space, Enter = Enter, Escape = Escape, Tab = Tab, Backspace = Backspace,
    Shift = ShiftLeft, RightShift = ShiftRight, Control = ControlLeft, Alt = AltLeft,
}

impl std::str::FromStr for Key {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        let known = |key: &&Self| format!("{key:?}").eq_ignore_ascii_case(name);
        Self::ALL.iter().find(known).copied().ok_or_else(|| {
            let names: Vec<_> = Self::ALL.iter().map(|key| format!("{key:?}")).collect();
            format!(
                "there is no key {name:?}. The keys are {}",
                names.join(", ")
            )
        })
    }
}

/// What the player presses. Use it as `Res<Input>`.
///
/// ```
/// # use maximus::prelude::*;
/// fn jump(input: Res<Input>) {
///     if input.just_pressed(Key::Space) {
///         println!("Jump!");
///     }
/// }
/// # Game::new("test").on_update(jump).advance(0.1);
/// ```
#[derive(Resource, Default)]
pub struct Input {
    held: HashSet<Key>,
    just_pressed: HashSet<Key>,
    clicking: bool,
    just_clicked: bool,
    /// Where the mouse points, from the camera and in which direction.
    pub(super) ray: Option<(Vec3, Vec3)>,
}

impl Input {
    /// True while a key is held down.
    pub fn pressed(&self, key: Key) -> bool {
        self.held.contains(&key)
    }

    /// True only in the frame in which a key goes down.
    pub fn just_pressed(&self, key: Key) -> bool {
        self.just_pressed.contains(&key)
    }

    /// True while the left mouse button is held down.
    pub fn clicking(&self) -> bool {
        self.clicking
    }

    /// True only in the frame in which the left mouse button goes down.
    pub fn just_clicked(&self) -> bool {
        self.just_clicked
    }

    /// What W A S D and the arrow keys say: x is right and y is forward. It is never longer than 1.
    pub fn direction(&self) -> Vec2 {
        let held = |keys: [Key; 2]| f32::from(u8::from(keys.iter().any(|key| self.pressed(*key))));
        let x = held([Key::D, Key::Right]) - held([Key::A, Key::Left]);
        let y = held([Key::W, Key::Up]) - held([Key::S, Key::Down]);
        Vec2::new(x, y).clamp_length_max(1.0)
    }

    /// The point at this height that the mouse points at, if there is one.
    pub fn pointer_at_height(&self, height: f32) -> Option<Vec3> {
        let (from, along) = self.ray?;
        let distance = (height - from.y) / along.y;
        (distance.is_finite() && distance > 0.0).then(|| from + along * distance)
    }

    pub(super) fn press(&mut self, key: Key) {
        if self.held.insert(key) {
            self.just_pressed.insert(key);
        }
    }

    pub(super) fn release(&mut self, key: Key) {
        self.held.remove(&key);
    }

    pub(super) fn click(&mut self, down: bool) {
        self.just_clicked |= down && !self.clicking;
        self.clicking = down;
    }

    /// The window lost the keyboard, so nobody will say when keys go up.
    pub(super) fn release_all(&mut self) {
        self.held.clear();
        self.clicking = false;
    }

    pub(super) fn end_frame(&mut self) {
        self.just_pressed.clear();
        self.just_clicked = false;
    }
}
