//! What scripts can use of Maximus. This file is no part of the engine: it is compiled together with
//! the scripts of a project, as the crate `maximus`. See `scripts.rs`.

use std::{
    any::{Any, TypeId},
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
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

    /// When something called `hurt` for this object. It comes at the end of the same moment.
    #[allow(unused_variables)]
    fn hurt(&mut self, me: Object, damage: f32, by: Object) {}

    /// For `Game`.
    #[doc(hidden)]
    fn __died(&mut self, _who: Object) {}

    #[doc(hidden)]
    fn __is_game() -> bool
    where
        Self: Sized,
    {
        false
    }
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
                #[allow(unused_mut)]
                let mut all = Vec::new();
                $($crate::Value::list(
                    &self.$field,
                    stringify!($field),
                    $crate::__about!($(# $text)*),
                    &mut all,
                );)*
                all
            }
            #[allow(unused_variables)]
            fn set(&mut self, name: &str, value: &str) {
                $($crate::Value::take(&mut self.$field, stringify!($field), name, value);)*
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

// ---------------------------------------------------------------- Enemies and the game

/// Makes an enemy. It has a `Body`, so it already sees, chases and attacks. Write only what is
/// different in `impl Enemy`.
///
/// ```
/// enemy! {
///     /// Fast and weak.
///     pub struct Wolf {}
/// }
///
/// impl Enemy for Wolf {
///     fn body() -> Body {
///         Body::new().speed(6.0).health(20.0)
///     }
/// }
/// ```
#[macro_export]
macro_rules! enemy {
    ($(# $about:tt)* $seen:vis struct $name:ident { $($fields:tt)* }) => {
        $crate::__fields! {
            [$(# $about)*] $name
            [{ [] body ($crate::Body) (<$name as $crate::Enemy>::body()) }] []
            $($fields)*
        }
        impl $crate::HasBody for $name {
            fn own_body(&mut self) -> &mut $crate::Body {
                &mut self.body
            }
        }
        impl $crate::Script for $name {
            fn start(&mut self, me: $crate::Object) {
                $crate::Enemy::start(self, me);
            }
            fn update(&mut self, me: $crate::Object, dt: f32) {
                // One that is hidden waits to be copied.
                if !me.is_hidden() {
                    $crate::Enemy::update(self, me, dt);
                }
            }
            fn touched(&mut self, me: $crate::Object, other: $crate::Object) {
                $crate::Enemy::touched(self, me, other);
            }
            fn hurt(&mut self, me: $crate::Object, damage: f32, by: $crate::Object) {
                $crate::Enemy::hurt(self, me, damage, by);
            }
        }
    };
}

/// Written by `enemy!`.
pub trait HasBody {
    fn own_body(&mut self) -> &mut Body;
}

/// What an enemy does. All of it is there already, and each part can be written differently.
pub trait Enemy: HasBody {
    /// How strong and how fast this kind is. The Inspector can change it for each object. In the
    /// other functions it is `self.body`.
    fn body() -> Body
    where
        Self: Sized,
    {
        Body::new()
    }

    /// When the game starts, or when it is made while the game runs.
    #[allow(unused_variables)]
    fn start(&mut self, me: Object) {}

    /// Sixty times a second. It hunts, unless you write something else.
    fn update(&mut self, me: Object, dt: f32) {
        if let Some(target) = self.own_body().hunt(me, dt) {
            self.attack(me, target);
        }
    }

    /// When it is close enough, as often as its body says.
    fn attack(&mut self, me: Object, target: Object) {
        target.hurt(self.own_body().damage, me);
    }

    /// When something called `hurt` for it. It looks where that came from, and dies without health.
    fn hurt(&mut self, me: Object, damage: f32, by: Object) {
        // A bullet may be gone by now, and then it has no place.
        if by.exists() {
            self.own_body().notice(by.position());
        }
        if self.own_body().lose(damage) {
            self.died(me);
            me.die();
        }
    }

    /// Just before it is gone.
    #[allow(unused_variables)]
    fn died(&mut self, me: Object) {}

    #[allow(unused_variables)]
    fn touched(&mut self, me: Object, other: Object) {}
}

/// Health, legs and eyes. Every enemy has one, and any script can: `pub body: Body = Body::new()`.
#[derive(Clone, PartialEq, Debug)]
pub struct Body {
    pub health: f32,
    /// Meters per second.
    pub speed: f32,
    /// How far it sees, in meters. Walls are in the way.
    pub sight: f32,
    /// How close it has to be to attack, in meters.
    pub reach: f32,
    /// How much health one attack takes.
    pub damage: f32,
    /// Seconds between two attacks.
    pub pause: f32,
    /// It stays as high as it is, instead of walking on the floor.
    pub flies: bool,
    /// The name of the object that it hunts.
    pub target: String,
    found: Option<Object>,
    /// Where it saw its target last.
    last: Vec3,
    fall: f32,
    on_floor: bool,
    /// Seconds until it looks if the floor is still there.
    stands: f32,
    is_dead: bool,
    sees: bool,
    /// Seconds until it forgets what it saw, looks again and can attack again.
    knows: f32,
    look: f32,
    wait: f32,
    joined: bool,
    /// Characters in files look the other way than everything else.
    is_character: bool,
}

/// How long an enemy still follows someone that it no longer sees.
const MEMORY: f32 = 3.0;
/// How much room enemies leave each other, in meters.
const ROOM: f32 = 1.2;

impl Body {
    pub fn new() -> Self {
        Self {
            health: 100.0,
            speed: 3.0,
            sight: 20.0,
            reach: 1.5,
            damage: 10.0,
            pause: 1.0,
            flies: false,
            target: "Player".into(),
            found: None,
            last: Vec3::ZERO,
            fall: 0.0,
            on_floor: false,
            stands: 0.0,
            is_dead: false,
            sees: false,
            knows: 0.0,
            look: 0.0,
            wait: 0.0,
            joined: false,
            is_character: false,
        }
    }

    pub fn health(self, health: f32) -> Self {
        Self { health, ..self }
    }

    pub fn speed(self, speed: f32) -> Self {
        Self { speed, ..self }
    }

    pub fn sight(self, sight: f32) -> Self {
        Self { sight, ..self }
    }

    pub fn reach(self, reach: f32) -> Self {
        Self { reach, ..self }
    }

    pub fn damage(self, damage: f32) -> Self {
        Self { damage, ..self }
    }

    pub fn pause(self, pause: f32) -> Self {
        Self { pause, ..self }
    }

    pub fn flies(self) -> Self {
        Self {
            flies: true,
            ..self
        }
    }

    pub fn target(self, name: &str) -> Self {
        Self {
            target: name.into(),
            ..self
        }
    }

    /// Takes health. True in the one moment when none is left.
    pub fn lose(&mut self, damage: f32) -> bool {
        self.health -= damage;
        let was_dead = std::mem::replace(&mut self.is_dead, self.health <= 0.0);
        self.is_dead && !was_dead
    }

    /// Goes to a place for a few seconds, as if it had seen its target there.
    pub fn notice(&mut self, place: Vec3) {
        self.last = place;
        self.knows = MEMORY;
    }

    /// If it sees its target now.
    pub fn sees(&self) -> bool {
        self.sees
    }

    /// Looks for the target, goes there and stays away from other enemies. Returns the target when
    /// it is time to attack. Call it in every `update`.
    pub fn hunt(&mut self, me: Object, dt: f32) -> Option<Object> {
        self.wait -= dt;
        self.look -= dt;
        self.knows -= dt;
        if self.found.is_none_or(|target| !target.exists()) {
            self.found = match self.look <= 0.0 {
                true => Object::find(&self.target),
                false => None,
            };
        }
        let at = me.position();
        let there = self.found.map(|target| target.position());
        let to = there.map_or(Vec3::ZERO, |there| there - at);
        // One that flies looks down on its target.
        let far = match self.flies {
            true => to.with_y(0.0).length(),
            false => to.length(),
        };
        if self.look <= 0.0 {
            // Not all of them in the same moment.
            self.look = random(0.2, 0.3);
            let target = self.found.filter(|_| far <= self.sight);
            self.sees = target.is_some_and(|target| is_free(me, at, to, target));
            if self.sees {
                self.knows = MEMORY;
            }
        }
        let is_close = self.sees && far <= self.reach;
        if let Some(there) = there.filter(|_| self.sees) {
            self.last = there;
        }
        // Behind a wall, it goes to where the target was.
        let to = self.last - at;
        let hunts = self.found.is_some() && self.knows > 0.0 && to.with_y(0.0).length() > 0.3;
        let way = match hunts && !is_close {
            true => to.with_y(0.0).normalize() * self.speed,
            false => Vec3::ZERO,
        };
        self.go(me, way, dt);
        if hunts && way == Vec3::ZERO || self.sees {
            self.look_to(me, at + to);
        } else if way != Vec3::ZERO {
            self.look_to(me, at + way);
        }
        if is_close && self.wait <= 0.0 {
            self.wait = self.pause;
            return self.found;
        }
        None
    }

    fn look_to(&self, me: Object, place: Vec3) {
        let place = match self.is_character {
            true => me.position() * 2.0 - place,
            false => place,
        };
        me.face(place);
    }

    /// Walks or flies with this velocity for one step, and stays away from other enemies.
    pub fn go(&mut self, me: Object, velocity: Vec3, dt: f32) {
        if !self.joined {
            self.joined = true;
            self.is_character = !me.animations().is_empty();
            ENEMIES.with_borrow_mut(|all| all.insert(me.0));
            unsafe { host::join(me.0, 1) };
        }
        let mut out = [0.0; 3];
        unsafe { host::apart(me.0, ROOM, out.as_mut_ptr()) };
        let velocity = velocity.with_y(0.0) + vec3(out[0], 0.0, out[2]) * self.speed.max(1.0);
        if self.flies {
            // Also when it stays where it is, because physics would let it fall.
            me.walk(velocity);
            return;
        }
        // One that stands only looks now and then if the floor is still there.
        self.stands -= dt;
        if self.on_floor && velocity == Vec3::ZERO && self.stands > 0.0 {
            return;
        }
        self.stands = random(0.2, 0.3);
        self.fall = match self.on_floor {
            true => -2.0,
            false => self.fall - 20.0 * dt,
        };
        self.on_floor = me.walk(velocity.with_y(self.fall));
    }
}

impl Default for Body {
    fn default() -> Self {
        Self::new()
    }
}

/// If nothing but other enemies is between them.
fn is_free(me: Object, at: Vec3, to: Vec3, target: Object) -> bool {
    let goal = at + to;
    let (mut from, mut without) = (at, me);
    // From one enemy to the next in line. With too many in front, it sees nothing.
    for _ in 0..MOST_IN_LINE {
        let way = goal - from;
        let Some(hit) = ray(from, way, way.length(), Some(without)) else {
            return true;
        };
        if hit.object == target {
            return true;
        }
        if !ENEMIES.with_borrow(|all| all.contains(&hit.object.0)) {
            return false;
        }
        (from, without) = (hit.object.position(), hit.object);
    }
    false
}

/// How many enemies one looks past.
const MOST_IN_LINE: usize = 8;

macro_rules! body_settings {
    ($($name:ident $about:literal)*) => {
        impl Value for Body {
            fn kind(&self) -> &'static str {
                "Body"
            }
            fn text(&self) -> String {
                String::new()
            }
            fn read(&mut self, _text: &str) {}
            fn list(&self, _name: &'static str, _about: &'static str, all: &mut Vec<Setting>) {
                $(self.$name.list(stringify!($name), $about, all);)*
            }
            fn take(&mut self, _own: &str, name: &str, value: &str) {
                $(self.$name.take(stringify!($name), name, value);)*
            }
        }
    };
}

body_settings! {
    health "How much damage it takes until it is gone."
    speed "Meters per second."
    sight "How far it sees, in meters. Walls are in the way."
    reach "How close it has to be to attack, in meters."
    damage "How much health one attack takes."
    pause "Seconds between two attacks."
    flies "It stays as high as it is, instead of walking on the floor."
    target "The name of the object that it hunts."
}

/// Makes the rules of the game: what belongs to no object, such as points and when new enemies come.
/// It runs by itself as soon as the scene has the file.
///
/// ```
/// game! {
///     pub struct Rules {
///         points: i32 = 0,
///     }
/// }
///
/// impl Game for Rules {
///     fn died(&mut self, who: Object) {
///         self.points += 1;
///         show(format!("Points: {}", self.points));
///     }
/// }
/// ```
#[macro_export]
macro_rules! game {
    ($(# $about:tt)* $seen:vis struct $name:ident { $($fields:tt)* }) => {
        $crate::__fields! { [$(# $about)*] $name [] [] $($fields)* }
        impl $crate::Script for $name {
            fn start(&mut self, _me: $crate::Object) {
                $crate::Game::start(self);
            }
            fn update(&mut self, _me: $crate::Object, dt: f32) {
                $crate::Game::update(self, dt);
            }
            fn __died(&mut self, who: $crate::Object) {
                $crate::Game::died(self, who);
            }
            fn __is_game() -> bool {
                true
            }
        }
    };
}

/// What the rules of the game do. Each part can be left out.
pub trait Game {
    /// When the game starts.
    fn start(&mut self) {}

    /// Sixty times a second. `dt` is how long that is, in seconds.
    #[allow(unused_variables)]
    fn update(&mut self, dt: f32) {}

    /// When an object dies, just before it is gone.
    #[allow(unused_variables)]
    fn died(&mut self, who: Object) {}
}

/// Makes a copy of the object with this name, in a place. Hide the one that it is copied from:
/// enemies that are hidden do nothing.
pub fn spawn(name: &str, place: Vec3) -> Option<Object> {
    let Some(model) = Object::find(name) else {
        say(1, &format!("There is no object called {name} to spawn."));
        return None;
    };
    let new = model.copy();
    new.set_position(place);
    Some(new)
}

/// Says when some time is over, again and again.
///
/// ```
/// if self.next.every(5.0, dt) { spawn("Wolf", vec3(0.0, 1.0, 0.0)); }
/// ```
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Timer {
    gone: f32,
}

impl Timer {
    pub const fn new() -> Self {
        Self { gone: 0.0 }
    }

    /// True once every so many seconds. Call it in every `update`.
    pub fn every(&mut self, seconds: f32, dt: f32) -> bool {
        self.gone += dt;
        let is_over = self.gone >= seconds;
        if is_over {
            self.gone = (self.gone - seconds).min(seconds);
        }
        is_over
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
        let own = OWN.with_borrow_mut(|own| own.remove(&self.0));
        for script in own.iter().flatten() {
            script.gone.set(true);
        }
    }

    /// Takes health from it. What that does is up to its script, in `hurt`.
    pub fn hurt(self, damage: f32, by: Self) {
        LATER.with_borrow_mut(|later| later.push(Later::Hurt(self, damage, by)));
    }

    /// Tells the rules of the game that it died, and then takes it out.
    pub fn die(self) {
        LATER.with_borrow_mut(|later| later.push(Later::Died(self)));
    }

    /// Other objects with a script, up to `far` meters away, the closest first.
    pub fn nearby(self, far: f32) -> Vec<Self> {
        let count = unsafe { host::nearby(self.0, far) };
        let mut found = vec![0; count as usize];
        unsafe { host::take_nearby(found.as_mut_ptr(), count) };
        found.into_iter().map(Self).collect()
    }

    /// All objects that have the script `T`. Hidden ones too.
    pub fn all_with<T: Script>() -> Vec<Self> {
        let all = all().into_iter();
        let all = all.filter(|script| (script.kind.is)() == TypeId::of::<T>());
        all.map(|script| script.object).collect()
    }

    /// Another one like it, in the same place, with the same scripts. Hidden objects are good to
    /// copy from: the copy is not hidden.
    pub fn copy(self) -> Self {
        let copy = Self(unsafe { host::copy(self.0) });
        for script in own(self) {
            add(copy, script.kind, script.given.clone());
        }
        copy
    }

    /// Uses the script `T` of this object, if it has that. Not for the script that calls this.
    ///
    /// ```
    /// other.with(|player: &mut Player| player.coins += 1);
    /// ```
    pub fn with<T: Script, R>(self, act: impl FnOnce(&mut T) -> R) -> Option<R> {
        let found =
            (own(self).into_iter()).find(|script| (script.kind.is)() == TypeId::of::<T>())?;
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

// ---------------------------------------------------------------- Sounds

/// A sound that plays. It can be forgotten, or kept to change it later.
///
/// ```
/// sound("Click");
/// me.sound("Steps").volume(0.5).pitch(random(0.9, 1.1));
/// self.music = Some(sound("Theme").repeat());
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Sound(u32);

/// Plays a sound of the assets, equally loud everywhere, such as music or a click.
pub fn sound(name: &str) -> Sound {
    play_sound(name, 0, 0, Vec3::ZERO)
}

/// Plays a sound of the assets in a place. It gets quieter with the distance, as its Attenuation in
/// the assets says.
pub fn sound_at(name: &str, place: Vec3) -> Sound {
    play_sound(name, 2, 0, place)
}

fn play_sound(name: &str, what: u32, object: u32, place: Vec3) -> Sound {
    let place = [place.x, place.y, place.z];
    let length = name.len() as u32;
    Sound(unsafe { host::sound(name.as_ptr(), length, what, object, place.as_ptr()) })
}

impl Object {
    /// Plays a sound of the assets where this object is, and moves along with it.
    pub fn sound(self, name: &str) -> Sound {
        play_sound(name, 1, self.0, Vec3::ZERO)
    }

    /// The sound that it has in the Inspector, such as the engine of a car. It can be changed also
    /// before it starts.
    pub fn own_sound(self) -> Sound {
        Sound(OWN_SOUND | self.0)
    }

    /// Plays the sound that it has in the Inspector from its start.
    pub fn start_sound(self) -> Sound {
        let own = self.own_sound();
        own.change(0, 0.0, 0.0);
        own
    }

    pub fn stop_sound(self) {
        self.own_sound().stop();
    }
}

impl Sound {
    /// 1 is as loud as in the assets, and 0 is silent.
    pub fn volume(self, volume: f32) -> Self {
        self.fade(volume, 0.0)
    }

    /// Changes its volume slowly, in this many seconds.
    pub fn fade(self, volume: f32, seconds: f32) -> Self {
        self.change(1, volume, seconds)
    }

    /// 2 is twice as fast and an octave higher, and 0.5 the other way around.
    pub fn pitch(self, pitch: f32) -> Self {
        self.change(2, pitch, 0.0)
    }

    /// Plays it again and again until it is stopped.
    pub fn repeat(self) -> Self {
        self.change(3, 1.0, 0.0)
    }

    pub fn stop(self) {
        self.fade_out(0.0);
    }

    /// Gets quieter for this many seconds, and stops then.
    pub fn fade_out(self, seconds: f32) {
        self.change(4, 0.0, seconds);
    }

    /// False once it is over.
    pub fn is_playing(self) -> bool {
        unsafe { host::is_sounding(self.0) != 0 }
    }

    fn change(self, what: u32, value: f32, seconds: f32) -> Self {
        unsafe { host::change_sound(self.0, what, value, seconds) };
        self
    }
}

/// `OWN` in hearing.rs.
const OWN_SOUND: u32 = 1 << 31;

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
        pub fn sound(
            name: *const u8,
            length: u32,
            what: u32,
            object: u32,
            place: *const f32,
        ) -> u32;
        pub fn change_sound(sound: u32, what: u32, value: f32, seconds: f32);
        pub fn is_sounding(sound: u32) -> u32;
        /// 0 for something with a script, and 1 for what stays apart from others.
        pub fn join(object: u32, what: u32);
        pub fn apart(object: u32, room: f32, out: *mut f32);
        pub fn nearby(object: u32, far: f32) -> u32;
        pub fn take_nearby(out: *mut u32, count: u32);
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

    /// Adds what the Inspector shows for a field. Most are one setting, and a `Body` is many.
    #[doc(hidden)]
    fn list(&self, name: &'static str, about: &'static str, all: &mut Vec<Setting>) {
        all.push(Setting {
            name,
            about,
            kind: self.kind(),
            value: self.text(),
        });
    }

    /// Takes the setting `name` if it belongs to the field `own`.
    #[doc(hidden)]
    fn take(&mut self, own: &str, name: &str, value: &str) {
        if own == name {
            self.read(value);
        }
    }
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
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T: Script> AnyScript for T {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct Kind {
    about: &'static str,
    make: fn() -> Box<RefCell<dyn AnyScript>>,
    is: fn() -> TypeId,
    /// It belongs to no object.
    is_game: bool,
}

impl Kind {
    pub fn of<T: Script>(about: &'static str) -> Self {
        Self {
            about,
            make: || Box::new(RefCell::new(T::new())),
            is: TypeId::of::<T>,
            is_game: T::__is_game(),
        }
    }
}

/// A script of an object.
struct Running {
    object: Object,
    kind: Kind,
    /// What was set in the Inspector, for copies.
    given: Vec<(String, String)>,
    script: Box<RefCell<dyn AnyScript>>,
    started: Cell<bool>,
    gone: Cell<bool>,
}

/// What happens at the end of the step, when no script runs.
enum Later {
    Hurt(Object, f32, Object),
    Died(Object),
}

thread_local! {
    static SCRIPTS: RefCell<Vec<Rc<Running>>> = const { RefCell::new(Vec::new()) };
    /// The same ones by their object.
    static OWN: RefCell<HashMap<u32, Vec<Rc<Running>>>> = RefCell::default();
    static ENEMIES: RefCell<HashSet<u32>> = RefCell::default();
    static LATER: RefCell<Vec<Later>> = const { RefCell::new(Vec::new()) };
    static KINDS: RefCell<Vec<Option<Kind>>> = const { RefCell::new(Vec::new()) };
    static TEXT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn add(object: Object, kind: Kind, given: Vec<(String, String)>) {
    let script = (kind.make)();
    for (name, value) in &given {
        script.borrow_mut().set(name, value);
    }
    let running = Rc::new(Running {
        object,
        kind,
        given,
        script,
        started: Cell::default(),
        gone: Cell::default(),
    });
    unsafe { host::join(object.0, 0) };
    OWN.with_borrow_mut(|own| own.entry(object.0).or_default().push(running.clone()));
    SCRIPTS.with_borrow_mut(|all| all.push(running));
}

/// Every script that is there now. Scripts can add and remove others while they run.
fn all() -> Vec<Rc<Running>> {
    SCRIPTS.with_borrow_mut(|all| {
        all.retain(|script| !script.gone.get());
        all.clone()
    })
}

/// The scripts of one object.
fn own(object: Object) -> Vec<Rc<Running>> {
    OWN.with_borrow(|own| own.get(&object.0).cloned().unwrap_or_default())
}

/// Does what scripts left for later. That can lead to more.
fn do_later() {
    // Two that hurt each other for being hurt would never end.
    for _ in 0..100 {
        let later = LATER.take();
        if later.is_empty() {
            return;
        }
        for what in later {
            match what {
                Later::Hurt(object, damage, by) => {
                    for script in own(object) {
                        if !script.gone.get() && script.started.get() {
                            runs(object);
                            script.script.borrow_mut().hurt(object, damage, by);
                        }
                    }
                }
                Later::Died(object) if object.exists() => {
                    for script in all().iter().filter(|script| script.kind.is_game) {
                        runs(script.object);
                        script.script.borrow_mut().__died(object);
                    }
                    object.remove();
                }
                Later::Died(_) => {}
            }
        }
    }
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
    if kind.is_game {
        text.insert(0, '\u{3}');
    }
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
    do_later();
}

#[unsafe(no_mangle)]
extern "C" fn maximus_touched(one: u32, other: u32) {
    for (me, other) in [(one, other), (other, one)] {
        for script in own(Object(me)) {
            if !script.gone.get() && script.started.get() && Object(other).exists() {
                runs(script.object);
                script
                    .script
                    .borrow_mut()
                    .touched(Object(me), Object(other));
            }
        }
    }
    do_later();
}
