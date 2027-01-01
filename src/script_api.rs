//! What scripts can use of Maximus. This file is no part of the engine: it is compiled together with
//! the scripts of a project, as the crate `maximus`. See `scripts.rs`.

use std::{
    any::Any,
    cell::{Cell, RefCell},
    ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign},
    rc::Rc,
};

/// What a script does. Each part can be left out.
pub trait Script: Settings {
    /// When the game starts, or when the object is made while it runs.
    #[allow(unused_variables)]
    fn start(&mut self, me: Object) {}

    /// Sixty times a second. `dt` is how long that is, in seconds.
    #[allow(unused_variables)]
    fn update(&mut self, me: Object, dt: f32) {}

    /// When another object starts to touch this one. An object without a body can be touched too.
    #[allow(unused_variables)]
    fn touched(&mut self, me: Object, other: Object) {}
}

/// Makes a script. The fields with `pub` can be set in the Inspector, for each object.
///
/// ```
/// script! {
///     /// Goes up and down.
///     pub struct Lift {
///         /// In meters.
///         pub height: f32 = 3.0,
///         time: f32 = 0.0,
///     }
/// }
/// ```
#[macro_export]
macro_rules! script {
    ($(# $about:tt)* $seen:vis struct $name:ident { $($fields:tt)* }) => {
        $crate::__fields! { [$(# $about)*] $name [] [] $($fields)* }
    };
}

/// Sorts the fields of a script into those that can be set and the others.
#[doc(hidden)]
#[macro_export]
macro_rules! __fields {
    ($about:tt $name:ident [$($open:tt)*] [$($own:tt)*]
        $(# $text:tt)* pub $field:ident : $kind:ty = $value:expr $(, $($rest:tt)*)?) => {
        $crate::__fields! {
            $about $name [$($open)* { [$(# $text)*] $field ($kind) ($value) }] [$($own)*]
            $($($rest)*)?
        }
    };
    ($about:tt $name:ident [$($open:tt)*] [$($own:tt)*]
        $(# $text:tt)* $field:ident : $kind:ty = $value:expr $(, $($rest:tt)*)?) => {
        $crate::__fields! {
            $about $name [$($open)*] [$($own)* { [$(# $text)*] $field ($kind) ($value) }]
            $($($rest)*)?
        }
    };
    ([$(# $about:tt)*] $name:ident
        [$({ [$(# $text:tt)*] $field:ident ($kind:ty) ($value:expr) })*]
        [$({ [$(# $own_text:tt)*] $own:ident ($own_kind:ty) ($own_value:expr) })*]) => {
        $(# $about)*
        pub struct $name {
            $($(# $text)* pub $field: $kind,)*
            $($(# $own_text)* $own: $own_kind,)*
        }
        impl $crate::Settings for $name {
            fn new() -> Self {
                Self { $($field: $value,)* $($own: $own_value,)* }
            }
            fn settings(&self) -> Vec<$crate::Setting> {
                vec![$($crate::Setting {
                    name: stringify!($field),
                    about: $crate::__about!($(# $text)*),
                    kind: $crate::Value::kind(&self.$field),
                    value: $crate::Value::text(&self.$field),
                },)*]
            }
            #[allow(unused_variables)]
            fn set(&mut self, name: &str, value: &str) {
                $(if name == stringify!($field) {
                    $crate::Value::read(&mut self.$field, value);
                })*
            }
        }
        #[doc(hidden)]
        pub fn __script() -> Option<$crate::Kind> {
            Some($crate::Kind::of::<$name>($crate::__about!($(# $about)*)))
        }
    };
}

/// The text of comments with three slashes.
#[doc(hidden)]
#[macro_export]
macro_rules! __about {
    ($(#[$($text:tt)*])*) => { concat!("" $(, $crate::__about!(@ $($text)*))*) };
    (@ doc = $text:expr) => { concat!($text, "\n") };
    (@ $($other:tt)*) => { "" };
}

/// For files without a script, which only have code for others.
#[doc(hidden)]
pub mod no_script {
    pub fn __script() -> Option<crate::Kind> {
        None
    }
}

// ---------------------------------------------------------------- Vectors

/// A place, a direction or a size: x is to the right, y up and -z ahead.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}

impl Vec3 {
    pub const ZERO: Self = vec3(0.0, 0.0, 0.0);
    pub const ONE: Self = vec3(1.0, 1.0, 1.0);
    pub const X: Self = vec3(1.0, 0.0, 0.0);
    pub const Y: Self = vec3(0.0, 1.0, 0.0);
    pub const Z: Self = vec3(0.0, 0.0, 1.0);

    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        vec3(x, y, z)
    }

    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    pub fn cross(self, other: Self) -> Self {
        vec3(
            self.y * other.z - self.z * other.y,
            self.z * other.x - self.x * other.z,
            self.x * other.y - self.y * other.x,
        )
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    pub fn distance(self, other: Self) -> f32 {
        (self - other).length()
    }

    /// The same direction with a length of 1. Zero stays zero.
    pub fn normalize(self) -> Self {
        match self.length() {
            length if length > 1e-6 => self / length,
            _ => Self::ZERO,
        }
    }

    /// 0 is `self`, 1 is `other`, and in between is in between.
    pub fn lerp(self, other: Self, part: f32) -> Self {
        self + (other - self) * part
    }

    pub fn with_y(self, y: f32) -> Self {
        Self { y, ..self }
    }

    /// The way that an object with this rotation around the upright axis looks, in degrees.
    pub fn from_angle(degrees: f32) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        vec3(-sin, 0.0, -cos)
    }

    /// The other way around: how far an object has to be turned to look this way, in degrees.
    pub fn angle(self) -> f32 {
        (-self.x).atan2(-self.z).to_degrees()
    }
}

impl std::fmt::Display for Vec3 {
    fn fmt(&self, to: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(to, "({}, {}, {})", self.x, self.y, self.z)
    }
}

macro_rules! by_parts {
    ($($trait:ident $call:ident $assign:ident $call_assign:ident $sign:tt)*) => {$(
        impl $trait for Vec3 {
            type Output = Self;
            fn $call(self, other: Self) -> Self {
                vec3(self.x $sign other.x, self.y $sign other.y, self.z $sign other.z)
            }
        }
        impl $trait<f32> for Vec3 {
            type Output = Self;
            fn $call(self, other: f32) -> Self {
                vec3(self.x $sign other, self.y $sign other, self.z $sign other)
            }
        }
        impl $assign for Vec3 {
            fn $call_assign(&mut self, other: Self) {
                *self = *self $sign other;
            }
        }
        impl $assign<f32> for Vec3 {
            fn $call_assign(&mut self, other: f32) {
                *self = *self $sign other;
            }
        }
    )*};
}

by_parts! {
    Add add AddAssign add_assign +
    Sub sub SubAssign sub_assign -
    Mul mul MulAssign mul_assign *
    Div div DivAssign div_assign /
}

impl Mul<Vec3> for f32 {
    type Output = Vec3;
    fn mul(self, other: Vec3) -> Vec3 {
        other * self
    }
}

impl Neg for Vec3 {
    type Output = Self;
    fn neg(self) -> Self {
        self * -1.0
    }
}

// ---------------------------------------------------------------- Objects

/// One of the objects of the scene. What `Procedural Generation` made can be found, but not changed.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Object(u32);

impl Object {
    /// The first object with this name in the hierarchy.
    pub fn find(name: &str) -> Option<Self> {
        find(name, 0)
    }

    /// All objects with this name.
    pub fn find_all(name: &str) -> Vec<Self> {
        let mut found = Vec::new();
        let mut from = 0;
        while let Some(object) = find(name, from) {
            found.push(object);
            from = object.0 + 1;
        }
        found
    }

    pub fn name(self) -> String {
        let mut text = vec![0; 1000];
        let length = unsafe { host::name(self.0, text.as_mut_ptr(), text.len() as u32) };
        text.truncate(length as usize);
        String::from_utf8_lossy(&text).into_owned()
    }

    /// False once it was removed.
    pub fn exists(self) -> bool {
        unsafe { host::is(self.0, 0) != 0 }
    }

    pub fn is_hidden(self) -> bool {
        unsafe { host::is(self.0, 1) != 0 }
    }

    pub fn position(self) -> Vec3 {
        self.get(0)
    }

    /// Puts it somewhere else, whatever is in the way.
    pub fn set_position(self, position: Vec3) {
        self.put(0, position);
    }

    /// Around x, y and z, in degrees.
    pub fn rotation(self) -> Vec3 {
        self.get(1)
    }

    pub fn set_rotation(self, degrees: Vec3) {
        self.put(1, degrees);
    }

    /// Turns it further, in degrees.
    pub fn turn(self, degrees: Vec3) {
        self.set_rotation(self.rotation() + degrees);
    }

    /// Turns it around the upright axis until it looks at a place.
    pub fn face(self, place: Vec3) {
        let way = (place - self.position()).with_y(0.0);
        if way.length() > 1e-4 {
            self.set_rotation(vec3(0.0, way.angle(), 0.0));
        }
    }

    pub fn scale(self) -> Vec3 {
        self.get(2)
    }

    pub fn set_scale(self, scale: Vec3) {
        self.put(2, scale);
    }

    /// In meters per second. Only what physics moves has one.
    pub fn velocity(self) -> Vec3 {
        self.get(3)
    }

    pub fn set_velocity(self, velocity: Vec3) {
        self.put(3, velocity);
    }

    /// Red, green and blue, from 0 to 1.
    pub fn color(self) -> Vec3 {
        self.get(4)
    }

    /// Does nothing for an object that has a material from the assets.
    pub fn set_color(self, color: Vec3) {
        self.put(4, color);
    }

    /// How brightly it glows, or how strong a lamp is.
    pub fn glow(self) -> f32 {
        self.get(5).x
    }

    pub fn set_glow(self, glow: f32) {
        self.put(5, vec3(glow, 0.0, 0.0));
    }

    /// Hits it. The heavier it is, the less that does. Only for what physics moves.
    pub fn push(self, push: Vec3) {
        self.put(6, push);
    }

    /// Moves it with this velocity for one step, in meters per second. It slides along walls, goes up
    /// stairs and pushes loose things. Nothing pulls it down, so give it a velocity downwards too.
    /// Returns if it stands on something. Call it in every `update`.
    pub fn walk(self, velocity: Vec3) -> bool {
        unsafe { host::walk(self.0, velocity.x, velocity.y, velocity.z) != 0 }
    }

    /// The names of its animations. Only a model with a skeleton or with moving parts has some. More of
    /// them can be added from other files under Animation in the Inspector.
    pub fn animations(self) -> Vec<String> {
        let names = self.text_about_animations(0);
        let names = names.split('\u{1}').filter(|name| !name.is_empty());
        names.map(String::from).collect()
    }

    /// Plays an animation over and over. It takes `fade` seconds until only this one is seen. If it
    /// plays already, it goes on, so this can be called in every `update`. Returns false if there is no
    /// such animation.
    ///
    /// ```
    /// me.play("Idle", 0.2);
    /// ```
    pub fn play(self, animation: &str, fade: f32) -> bool {
        self.animate(0, animation, fade, 0.0)
    }

    /// Plays an animation once and stays as it is at its end, such as for lying down. If it
    /// plays already, it goes on, and at its end it stays there. To see it again, play something else
    /// before, or use `play_once`.
    pub fn play_and_stay(self, animation: &str, fade: f32) -> bool {
        self.animate(1, animation, fade, 0.0)
    }

    /// Plays an animation once. After that, what played before is seen again, such as for waving.
    pub fn play_once(self, animation: &str, fade: f32) -> bool {
        self.animate(2, animation, fade, 0.0)
    }

    /// The same for only a bone and all that hangs on it. From `"Spine"`, the arms can do something
    /// while the legs go on walking.
    pub fn play_once_from(self, bone: &str, animation: &str, fade: f32) -> bool {
        self.animate(2, &format!("{animation}\u{1}{bone}"), fade, 0.0)
    }

    /// Mixes animations. Each belongs to a number, and the two next to `value` are seen, as much as they
    /// are close to it. They keep step with each other. Call it in every `update`.
    ///
    /// ```
    /// me.mix(&[("Idle", 0.0), ("Walk", 2.0), ("Run", 6.0)], speed, 0.2);
    /// ```
    pub fn mix(self, animations: &[(&str, f32)], value: f32, fade: f32) -> bool {
        let parts = animations.iter();
        let parts: Vec<_> = parts.map(|(name, at)| format!("{name}\u{1}{at}")).collect();
        self.animate(3, &parts.join("\u{1}"), fade, value)
    }

    /// How fast its animation plays: 1 is as it was made, and 0 stands still. What `play`,
    /// `play_and_stay` and `mix` start later keeps this speed, and `play_once` always has 1. Without this,
    /// it is the speed in the Inspector.
    pub fn set_animation_speed(self, speed: f32) {
        self.animate(4, "", 0.0, speed);
    }

    /// The name of the animation that it plays, or nothing.
    pub fn animation(self) -> String {
        self.text_about_animations(1)
    }

    /// True once an animation that doesn't repeat is over.
    pub fn animation_ended(self) -> bool {
        unsafe { host::is(self.0, 2) != 0 }
    }

    /// Where one of its bones is now, such as `"RightHand"`.
    pub fn bone(self, name: &str) -> Option<Vec3> {
        let mut out = [0.0; 3];
        let found =
            unsafe { host::bone(self.0, name.as_ptr(), name.len() as u32, out.as_mut_ptr()) };
        (found != 0).then(|| vec3(out[0], out[1], out[2]))
    }

    fn animate(self, what: u32, text: &str, fade: f32, value: f32) -> bool {
        let length = text.len() as u32;
        unsafe { host::animate(self.0, what, text.as_ptr(), length, fade, value) != 0 }
    }

    fn text_about_animations(self, what: u32) -> String {
        let mut text = vec![0; 1000];
        loop {
            let most = text.len();
            let length =
                unsafe { host::animations(self.0, what, text.as_mut_ptr(), most as u32) } as usize;
            text.resize(length, 0);
            if length <= most {
                return String::from_utf8_lossy(&text).into_owned();
            }
        }
    }

    /// Nobody sees or touches it then. Its scripts go on.
    pub fn hide(self) {
        unsafe { host::hide(self.0, 1) }
    }

    pub fn show(self) {
        unsafe { host::hide(self.0, 0) }
    }

    /// Takes it out of the game, with its scripts.
    pub fn remove(self) {
        unsafe { host::remove(self.0) }
        SCRIPTS.with_borrow(|all| {
            for script in all.iter().filter(|script| script.object == self) {
                script.gone.set(true);
            }
        });
    }

    /// Another one like it, in the same place, with the same scripts. Hidden objects are good to
    /// copy from: the copy is not hidden.
    pub fn copy(self) -> Self {
        let copy = Self(unsafe { host::copy(self.0) });
        let own = SCRIPTS.with_borrow(|all| {
            let own = all.iter().filter(|script| script.object == self);
            own.cloned().collect::<Vec<_>>()
        });
        for script in own.iter().filter(|script| !script.gone.get()) {
            add(copy, script.kind, script.given.borrow().clone());
        }
        copy
    }

    /// Uses the script `T` of this object, if it has that. Not for the script that calls this.
    ///
    /// ```
    /// other.with(|player: &mut Player| player.coins += 1);
    /// ```
    pub fn with<T: Script, R>(self, act: impl FnOnce(&mut T) -> R) -> Option<R> {
        let own = SCRIPTS.with_borrow(|all| all.clone());
        let mut own = own
            .iter()
            .filter(|script| script.object == self && !script.gone.get());
        let found = own.find(|script| {
            let known = script.script.try_borrow();
            known.is_ok_and(|script| script.as_any().is::<T>())
        })?;
        let mut script = found.script.try_borrow_mut().ok()?;
        script.as_any_mut().downcast_mut().map(act)
    }

    fn get(self, what: u32) -> Vec3 {
        let mut out = [0.0; 3];
        unsafe { host::get(self.0, what, out.as_mut_ptr()) };
        vec3(out[0], out[1], out[2])
    }

    fn put(self, what: u32, value: Vec3) {
        unsafe { host::set(self.0, what, value.x, value.y, value.z) }
    }
}

fn find(name: &str, from: u32) -> Option<Object> {
    let found = unsafe { host::find(name.as_ptr(), name.len() as u32, from) };
    (found != NOTHING).then_some(Object(found))
}

/// What a ray hit.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hit {
    pub object: Object,
    pub position: Vec3,
    /// The way that the surface looks.
    pub normal: Vec3,
    pub distance: f32,
}

/// The first thing from a place in one direction, up to `far` meters away. `without` is not hit,
/// which is usually the object that looks.
pub fn ray(from: Vec3, direction: Vec3, far: f32, without: Option<Object>) -> Option<Hit> {
    let way = direction.normalize();
    let given = [from.x, from.y, from.z, way.x, way.y, way.z, far];
    let mut out = [0.0; 7];
    let without = without.map_or(NOTHING, |object| object.0);
    let hit = unsafe { host::ray(given.as_ptr(), without, out.as_mut_ptr()) };
    (hit != NOTHING).then(|| Hit {
        object: Object(hit),
        position: vec3(out[0], out[1], out[2]),
        normal: vec3(out[3], out[4], out[5]),
        distance: out[6],
    })
}

// ---------------------------------------------------------------- Keys, mouse, camera

/// The keys of the keyboard by where they are on an American one, and the buttons of the mouse.
#[rustfmt::skip]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z,
    Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    Up, Down, Left, Right, Space, Enter, Tab, Backspace, Shift, Control, Alt,
    MouseLeft, MouseRight, MouseMiddle,
}

/// True for as long as a key is held.
pub fn key(key: Key) -> bool {
    unsafe { host::key(key as u32, 0) != 0 }
}

/// True only in the one `update` after a key was pressed.
pub fn key_pressed(key: Key) -> bool {
    unsafe { host::key(key as u32, 1) != 0 }
}

/// How far the mouse moved since the last `update`: to the right and down.
pub fn mouse() -> (f32, f32) {
    let mut out = [0.0; 2];
    unsafe { host::mouse(out.as_mut_ptr()) };
    (out[0], out[1])
}

/// What the game is seen from.
pub mod camera {
    use super::{Object, Vec3, host, vec3};

    /// Stays behind an object. The mouse turns it around, and walls push it closer. It looks at
    /// `height` meters above the middle of the object. A distance of 0 sees with the eyes of the
    /// object. Once is enough.
    pub fn follow(object: Object, distance: f32, height: f32) {
        unsafe { host::follow(object.0, distance, height) }
    }

    /// Stands in a place and looks at another one.
    pub fn place(from: Vec3, at: Vec3) {
        unsafe { host::camera(from.x, from.y, from.z, at.x, at.y, at.z) }
    }

    pub fn position() -> Vec3 {
        get(0)
    }

    /// The way that it looks.
    pub fn forward() -> Vec3 {
        get(1)
    }

    /// To the right in the picture.
    pub fn right() -> Vec3 {
        get(2)
    }

    fn get(what: u32) -> Vec3 {
        let mut out = [0.0; 3];
        unsafe { host::seen(what, out.as_mut_ptr()) };
        vec3(out[0], out[1], out[2])
    }
}

// ---------------------------------------------------------------- Everything else

/// Adds a line to the Console. `log(format!("{} coins", coins))` has values in it.
pub fn log(text: impl std::fmt::Display) {
    say(0, &text.to_string());
}

/// Shows text over the game, until it is something else.
pub fn show(text: impl std::fmt::Display) {
    say(2, &text.to_string());
}

/// Seconds since the game started.
pub fn time() -> f32 {
    unsafe { host::time() }
}

/// Another number each time, from `low` to `high`.
pub fn random(low: f32, high: f32) -> f32 {
    low + (high - low) * unsafe { host::random() }
}

/// Starts the game again from the beginning.
pub fn restart() {
    unsafe { host::restart() }
}

fn say(level: u32, text: &str) {
    unsafe { host::say(level, text.as_ptr(), text.len() as u32) }
}

const NOTHING: u32 = u32::MAX;

mod host {
    #[link(wasm_import_module = "maximus")]
    unsafe extern "C" {
        pub fn is(object: u32, what: u32) -> u32;
        pub fn get(object: u32, what: u32, out: *mut f32);
        pub fn set(object: u32, what: u32, x: f32, y: f32, z: f32);
        pub fn walk(object: u32, x: f32, y: f32, z: f32) -> u32;
        pub fn animate(
            object: u32,
            what: u32,
            text: *const u8,
            length: u32,
            fade: f32,
            value: f32,
        ) -> u32;
        pub fn animations(object: u32, what: u32, out: *mut u8, most: u32) -> u32;
        pub fn bone(object: u32, name: *const u8, length: u32, out: *mut f32) -> u32;
        pub fn hide(object: u32, hidden: u32);
        pub fn remove(object: u32);
        pub fn copy(object: u32) -> u32;
        pub fn find(name: *const u8, length: u32, from: u32) -> u32;
        pub fn name(object: u32, out: *mut u8, most: u32) -> u32;
        pub fn ray(given: *const f32, without: u32, out: *mut f32) -> u32;
        pub fn key(key: u32, pressed: u32) -> u32;
        pub fn mouse(out: *mut f32);
        pub fn follow(object: u32, distance: f32, height: f32);
        pub fn camera(x: f32, y: f32, z: f32, at_x: f32, at_y: f32, at_z: f32);
        pub fn seen(what: u32, out: *mut f32);
        pub fn say(level: u32, text: *const u8, length: u32);
        pub fn time() -> f32;
        pub fn random() -> f32;
        pub fn restart();
        /// Whose script is next, for when it goes wrong.
        pub fn runs(object: u32);
    }
}

// ---------------------------------------------------------------- What the engine calls

/// Something that can be set in the Inspector.
pub trait Value {
    fn kind(&self) -> &'static str;
    fn text(&self) -> String;
    fn read(&mut self, text: &str);
}

macro_rules! plain_values {
    ($($kind:ident)*) => {$(
        impl Value for $kind {
            fn kind(&self) -> &'static str {
                stringify!($kind)
            }
            fn text(&self) -> String {
                self.to_string()
            }
            fn read(&mut self, text: &str) {
                *self = text.parse().unwrap_or_else(|_| self.clone());
            }
        }
    )*};
}

plain_values!(f32 i32 bool String);

impl Value for Vec3 {
    fn kind(&self) -> &'static str {
        "Vec3"
    }
    fn text(&self) -> String {
        format!("{} {} {}", self.x, self.y, self.z)
    }
    fn read(&mut self, text: &str) {
        let mut parts = text.split(' ').map(str::parse);
        if let (Some(Ok(x)), Some(Ok(y)), Some(Ok(z))) = (parts.next(), parts.next(), parts.next())
        {
            *self = vec3(x, y, z);
        }
    }
}

#[doc(hidden)]
pub struct Setting {
    pub name: &'static str,
    pub about: &'static str,
    pub kind: &'static str,
    pub value: String,
}

/// Written by `script!`.
pub trait Settings: 'static {
    fn new() -> Self
    where
        Self: Sized;
    fn settings(&self) -> Vec<Setting>;
    fn set(&mut self, name: &str, value: &str);
}

trait AnyScript: Script {
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T: Script> AnyScript for T {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct Kind {
    about: &'static str,
    make: fn() -> Rc<RefCell<dyn AnyScript>>,
}

impl Kind {
    pub fn of<T: Script>(about: &'static str) -> Self {
        Self {
            about,
            make: || Rc::new(RefCell::new(T::new())),
        }
    }
}

/// A script of an object.
#[derive(Clone)]
struct Running {
    object: Object,
    kind: Kind,
    /// What was set in the Inspector, for copies.
    given: Rc<RefCell<Vec<(String, String)>>>,
    script: Rc<RefCell<dyn AnyScript>>,
    started: Rc<Cell<bool>>,
    gone: Rc<Cell<bool>>,
}

thread_local! {
    static SCRIPTS: RefCell<Vec<Running>> = const { RefCell::new(Vec::new()) };
    static KINDS: RefCell<Vec<Option<Kind>>> = const { RefCell::new(Vec::new()) };
    static TEXT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn add(object: Object, kind: Kind, given: Vec<(String, String)>) {
    let script = (kind.make)();
    for (name, value) in &given {
        script.borrow_mut().set(name, value);
    }
    let running = Running {
        object,
        kind,
        given: Rc::new(RefCell::new(given)),
        script,
        started: Rc::default(),
        gone: Rc::default(),
    };
    SCRIPTS.with_borrow_mut(|all| all.push(running));
}

/// Every script that is there now. Scripts can add and remove others while they run.
fn all() -> Vec<Running> {
    SCRIPTS.with_borrow_mut(|all| {
        all.retain(|script| !script.gone.get());
        all.clone()
    })
}

fn runs(object: Object) {
    unsafe { host::runs(object.0) }
}

fn start_new() {
    for script in all() {
        if !script.gone.get() && !script.started.replace(true) {
            runs(script.object);
            script.script.borrow_mut().start(script.object);
        }
    }
}

/// The first thing that is called, with every file.
#[doc(hidden)]
pub fn begin(kinds: &[fn() -> Option<Kind>]) {
    std::panic::set_hook(Box::new(|info| {
        let (short, long) = (info.payload().downcast_ref::<&str>(), info.payload());
        let long = long.downcast_ref::<String>().map(String::as_str);
        let text = short.copied().or(long).unwrap_or("The script stopped.");
        let place = info.location().map_or(String::new(), |place| {
            format!("{}:{}: ", place.file(), place.line())
        });
        say(1, &format!("{place}{text}"));
    }));
    let kinds = kinds.iter().map(|kind| kind()).collect();
    KINDS.with_borrow_mut(|known| *known = kinds);
}

/// Room for a text that the engine writes.
#[unsafe(no_mangle)]
extern "C" fn maximus_room(length: u32) -> *mut u8 {
    TEXT.with_borrow_mut(|text| {
        *text = vec![0; length as usize];
        text.as_mut_ptr()
    })
}

/// What can be set in a file's script. Parts are separated by characters that no text has.
#[unsafe(no_mangle)]
extern "C" fn maximus_describe(kind: u32) -> u64 {
    let kind = KINDS.with_borrow(|kinds| kinds[kind as usize]);
    let Some(kind) = kind else { return 0 };
    let mut text = kind.about.to_string();
    for setting in (kind.make)().borrow().settings() {
        let Setting {
            name,
            about,
            kind,
            value,
        } = setting;
        text += &format!("\u{1}{name}\u{2}{kind}\u{2}{value}\u{2}{about}");
    }
    TEXT.with_borrow_mut(|room| {
        *room = text.into_bytes();
        (room.as_ptr() as u64) << 32 | room.len() as u64 | 1 << 31
    })
}

/// Gives a script to an object. What is set is in the text from `maximus_room`.
#[unsafe(no_mangle)]
extern "C" fn maximus_add(object: u32, kind: u32) {
    let text = TEXT.with_borrow(|text| String::from_utf8_lossy(text).into_owned());
    let given = text.split('\u{1}').filter_map(|part| {
        let (name, value) = part.split_once('\u{2}')?;
        Some((name.to_string(), value.to_string()))
    });
    if let Some(kind) = KINDS.with_borrow(|kinds| kinds[kind as usize]) {
        add(Object(object), kind, given.collect());
    }
}

#[unsafe(no_mangle)]
extern "C" fn maximus_step(dt: f32) {
    start_new();
    for script in all() {
        // One that was made in this step starts in the next one.
        if !script.gone.get() && script.started.get() {
            runs(script.object);
            script.script.borrow_mut().update(script.object, dt);
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn maximus_touched(one: u32, other: u32) {
    for (me, other) in [(one, other), (other, one)] {
        for script in all().iter().filter(|script| script.object == Object(me)) {
            if !script.gone.get() && script.started.get() && Object(other).exists() {
                runs(script.object);
                script
                    .script
                    .borrow_mut()
                    .touched(Object(me), Object(other));
            }
        }
    }
}
