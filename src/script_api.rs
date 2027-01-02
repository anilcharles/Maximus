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

    /// When something called `hurt` for this object, an Explosion reached it, or rubble fell on it. It comes at the end of the same moment.
    #[allow(unused_variables)]
    fn hurt(&mut self, me: Object, damage: f32, by: Object) {}

    /// When it broke, exploded, or fell with a part of its building. It comes once.
    #[allow(unused_variables)]
    fn broke(&mut self, me: Object) {}

    /// For `Game`.
    #[doc(hidden)]
    fn __died(&mut self, _who: Object) {}

    #[doc(hidden)]
    fn __pressed(&mut self, _screen: &str, _button: &str) {}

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

// ---------------------------------------------------------------- Kinds of objects, and the game

/// Puts a part, such as a `Body`, into a script, and lets a trait say what the script does. `$waits`
/// is if it does nothing while it is hidden, because then it is there to be copied.
#[doc(hidden)]
#[macro_export]
macro_rules! __kind {
    ($kind:ident $part:ident $what:ident $has:ident $own:ident $waits:literal
        [$($about:tt)*] $name:ident { $($fields:tt)* }) => {
        $crate::__fields! {
            [$($about)*] $name
            [{ [] $part ($crate::$what) (<$name as $crate::$kind>::$part()) }] []
            $($fields)*
        }
        impl $crate::$has for $name {
            fn $own(&mut self) -> &mut $crate::$what {
                &mut self.$part
            }
        }
        impl $crate::Script for $name {
            fn start(&mut self, me: $crate::Object) {
                $crate::$kind::start(self, me);
            }
            fn update(&mut self, me: $crate::Object, dt: f32) {
                if !($waits && me.is_hidden()) {
                    $crate::$kind::update(self, me, dt);
                }
            }
            fn touched(&mut self, me: $crate::Object, other: $crate::Object) {
                $crate::$kind::touched(self, me, other);
            }
            fn hurt(&mut self, me: $crate::Object, damage: f32, by: $crate::Object) {
                $crate::$kind::hurt(self, me, damage, by);
            }
        }
    };
}

macro_rules! has_parts {
    ($($has:ident $own:ident $what:ident by $written:literal)*) => {$(
        #[doc = concat!("Written by `", $written, "`.")]
        pub trait $has {
            fn $own(&mut self) -> &mut $what;
        }
    )*};
}

has_parts! {
    HasBody own_body Body by "enemy!"
    HasWalk own_walk Walk by "character!"
    HasItem own_item Item by "pickup!"
    HasFlight own_flight Flight by "projectile!"
    HasLeaf own_leaf Leaf by "door!"
    HasZone own_zone Zone by "trigger!"
    HasSupply own_supply Supply by "spawner!"
}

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
        $crate::__kind! { Enemy body Body HasBody own_body true [$(# $about)*] $name { $($fields)* } }
    };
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
        if damage > 0.0 && by.exists() {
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
    route: Route,
    /// Characters in files look the other way than everything else.
    is_character: bool,
}

/// How long an enemy still follows someone that it no longer sees, in seconds. Up to four times as long
/// while it goes around something.
const MEMORY: f32 = 3.0;
/// What is known about the way to a place.
enum Way {
    Next(Vec3),
    Looking,
    Missing,
}

/// The way that someone goes.
#[derive(Clone, PartialEq, Debug)]
struct Route {
    next: Option<Vec3>,
    /// Seconds until it asks again.
    ask: f32,
    is_missing: bool,
}

impl Route {
    fn new() -> Self {
        Self {
            next: None,
            ask: 0.0,
            is_missing: false,
        }
    }

    /// If it can't go straight to this place.
    fn is_around(&self, to: Vec3) -> bool {
        self.next.is_some_and(|next| next != to)
    }

    /// The direction to go in, which is straight ahead while no way is known.
    fn follow(&mut self, me: Object, at: Vec3, to: Vec3, dt: f32) -> Vec3 {
        self.ask -= dt;
        let flat = |place: Vec3| (place - at).with_y(0.0);
        if self.ask <= 0.0 || self.next.is_some_and(|next| flat(next).length() < 0.25) {
            match me.find_way(to) {
                Way::Next(next) => {
                    (self.next, self.is_missing) = (Some(next), false);
                    // Not all of them in the same moment.
                    self.ask = random(0.2, 0.3);
                }
                Way::Looking => self.ask = 0.0,
                Way::Missing => {
                    (self.next, self.is_missing) = (None, true);
                    self.ask = random(0.5, 1.0);
                }
            }
        }
        flat(self.next.unwrap_or(to)).normalize()
    }
}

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
            route: Route::new(),
            is_character: false,
        }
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
        // A way around a house is longer than one straight ahead.
        self.knows -= match self.route.is_around(self.last) {
            true => dt * 0.25,
            false => dt,
        };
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
        let is_there = to.with_y(0.0).length() <= 0.3 && to.y.abs() < 1.5;
        let hunts = self.found.is_some() && self.knows > 0.0 && !is_there;
        let way = match (hunts && !is_close, self.flies) {
            (true, true) => to.with_y(0.0).normalize() * self.speed,
            (true, false) => self.route.follow(me, at, self.last, dt) * self.speed,
            (false, _) => {
                self.route = Route::new();
                Vec3::ZERO
            }
        };
        self.go(me, way, dt);
        // On a way around something it looks where it goes.
        let turns = way.dot(to.with_y(0.0)) < 0.5 * way.length() * to.with_y(0.0).length();
        if hunts && way == Vec3::ZERO || self.sees && !turns {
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

/// Lets the Inspector show a part as many settings.
macro_rules! settings_of {
    ($part:ident $($name:ident $about:literal)*) => {
        impl Value for $part {
            fn kind(&self) -> &'static str {
                stringify!($part)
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

settings_of! {
    Body
    health "How much damage it takes until it is gone."
    speed "Meters per second."
    sight "How far it sees, in meters. Walls are in the way."
    reach "How close it has to be to attack, in meters."
    damage "How much health one attack takes."
    pause "Seconds between two attacks."
    flies "It stays as high as it is, instead of walking on the floor."
    target "The name of the object that it hunts."
}

/// Lets `new()` go on with `.speed(5.0)` and the like.
macro_rules! builders {
    ($part:ident $($name:ident $kind:ty)*) => {
        impl $part {$(
            pub fn $name(self, $name: $kind) -> Self {
                Self { $name, ..self }
            }
        )*}
        impl Default for $part {
            fn default() -> Self {
                Self::new()
            }
        }
    };
}

builders! {
    Body health f32 speed f32 sight f32 reach f32 damage f32 pause f32
}

/// Makes someone who lives in the scene: a villager, a guard or an animal. It has a `Walk`, so it goes
/// around near its place, and looks at the player who comes close.
///
/// ```
/// character! {
///     pub struct Farmer {}
/// }
///
/// impl Character for Farmer {
///     fn met(&mut self, me: Object, who: Object) {
///         show("Good morning!");
///     }
/// }
/// ```
#[macro_export]
macro_rules! character {
    ($(# $about:tt)* $seen:vis struct $name:ident { $($fields:tt)* }) => {
        $crate::__kind! { Character walk Walk HasWalk own_walk true [$(# $about)*] $name { $($fields)* } }
    };
}

/// What a character does. All of it is there already, and each part can be written differently.
pub trait Character: HasWalk {
    /// How this kind is. The Inspector can change it for each object. In the other functions it is
    /// `self.walk`.
    fn walk() -> Walk
    where
        Self: Sized,
    {
        Walk::new()
    }

    #[allow(unused_variables)]
    fn start(&mut self, me: Object) {}

    /// Sixty times a second. It wanders, unless you write something else.
    fn update(&mut self, me: Object, dt: f32) {
        if let Some(who) = self.own_walk().wander(me, dt) {
            self.met(me, who);
        }
    }

    /// When the player comes close.
    #[allow(unused_variables)]
    fn met(&mut self, me: Object, who: Object) {}

    #[allow(unused_variables)]
    fn hurt(&mut self, me: Object, damage: f32, by: Object) {
        if self.own_walk().lose(damage) {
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

/// Health and legs, for someone who wanders around.
#[derive(Clone, PartialEq, Debug)]
pub struct Walk {
    pub health: f32,
    /// Meters per second.
    pub speed: f32,
    /// How far it goes from where it started, in meters.
    pub roams: f32,
    /// Seconds that it stands before it goes on.
    pub pause: f32,
    /// How close someone has to be for it to stop and look, in meters.
    pub greets: f32,
    pub flies: bool,
    /// The name of the one it looks at.
    pub target: String,
    body: Body,
    home: Option<Vec3>,
    goal: Vec3,
    /// Seconds until it goes on, and until it gives up on its goal.
    rest: f32,
    left: f32,
    is_close: bool,
}

impl Walk {
    pub fn new() -> Self {
        Self {
            health: 100.0,
            speed: 1.4,
            roams: 6.0,
            pause: 3.0,
            greets: 2.5,
            flies: false,
            target: "Player".into(),
            body: Body::new(),
            home: None,
            goal: Vec3::ZERO,
            rest: 0.0,
            left: 0.0,
            is_close: false,
        }
    }

    /// Takes health. True in the one moment when none is left.
    pub fn lose(&mut self, damage: f32) -> bool {
        self.body.health = self.health;
        let is_over = self.body.lose(damage);
        self.health = self.body.health;
        is_over
    }

    /// Goes around near its place. Returns who it looks at, in the one moment when they come close.
    /// Call it in every `update`.
    pub fn wander(&mut self, me: Object, dt: f32) -> Option<Object> {
        let at = me.position();
        let home = *self.home.get_or_insert_with(|| {
            // Not all of them in the same moment.
            self.rest = random(0.0, self.pause);
            self.goal = at;
            at
        });
        (self.body.speed, self.body.flies) = (self.speed, self.flies);
        let who = seek(&self.target).filter(|who| who.position().distance(at) <= self.greets);
        let was_close = std::mem::replace(&mut self.is_close, who.is_some());
        if let Some(who) = who {
            self.body.go(me, Vec3::ZERO, dt);
            self.body.look_to(me, who.position());
            return (!was_close).then_some(who);
        }
        self.rest -= dt;
        self.left -= dt;
        let way = (self.goal - at).with_y(0.0);
        let arrived = way.length() < 0.3 || self.left <= 0.0;
        if arrived && self.rest <= 0.0 {
            let (angle, far) = (random(0.0, 360.0), random(0.3, 1.0) * self.roams);
            self.goal = home + Vec3::from_angle(angle) * far;
            self.body.route = Route::new();
            self.left = self.goal.distance(at) / self.speed.max(0.1) + 1.0;
            self.rest = self.left + random(0.5, 1.5) * self.pause;
        } else if !arrived && !self.body.route.is_missing {
            let way = match self.flies {
                true => way.normalize(),
                false => self.body.route.follow(me, at, self.goal, dt),
            };
            if self.is_safe(at, way) {
                if self.body.route.is_around(self.goal) {
                    self.left += dt * 0.75;
                }
                self.body.go(me, way * self.speed, dt);
                self.body.look_to(me, at + way);
                return None;
            }
            self.left = 0.0;
        } else {
            self.left = 0.0;
        }
        self.body.go(me, Vec3::ZERO, dt);
        None
    }

    /// If there is ground one step ahead.
    fn is_safe(&self, at: Vec3, way: Vec3) -> bool {
        self.flies || ray(at + way * 0.8, -Vec3::Y, 3.0, None).is_some()
    }
}

builders! {
    Walk health f32 speed f32 roams f32 pause f32 greets f32 flies bool target String
}

settings_of! {
    Walk
    health "How much damage it takes until it is gone."
    speed "Meters per second."
    roams "How far it goes from where it started, in meters."
    pause "Seconds that it stands before it goes on."
    greets "How close someone has to be for it to stop and look, in meters."
    flies "It stays as high as it is, instead of walking on the floor."
    target "The name of the object that it looks at."
}

/// Makes something to pick up. It has an `Item`, so it turns, counts itself and is gone when the
/// player touches it.
///
/// ```
/// pickup! {
///     pub struct Medicine {}
/// }
///
/// impl Pickup for Medicine {
///     fn taken(&mut self, me: Object, by: Object) {
///         by.heal(25.0);
///     }
/// }
/// ```
#[macro_export]
macro_rules! pickup {
    ($(# $about:tt)* $seen:vis struct $name:ident { $($fields:tt)* }) => {
        $crate::__kind! { Pickup item Item HasItem own_item true [$(# $about)*] $name { $($fields)* } }
    };
}

/// What something to pick up does.
pub trait Pickup: HasItem {
    /// How this kind is. In the other functions it is `self.item`.
    fn item() -> Item
    where
        Self: Sized,
    {
        Item::new()
    }

    #[allow(unused_variables)]
    fn start(&mut self, me: Object) {}

    /// Sixty times a second. It turns, unless you write something else.
    fn update(&mut self, me: Object, dt: f32) {
        let spin = self.own_item().spin;
        if spin != 0.0 {
            me.turn(vec3(0.0, spin * dt, 0.0));
        }
    }

    /// When someone takes it, just before it is gone.
    #[allow(unused_variables)]
    fn taken(&mut self, me: Object, by: Object) {}

    fn touched(&mut self, me: Object, other: Object) {
        if other.name() != self.own_item().target
            || std::mem::replace(&mut self.own_item().is_taken, true)
        {
            return;
        }
        let Item { counts, worth, .. } = self.own_item().clone();
        if !counts.is_empty() {
            count(&counts, worth);
        }
        // Before `taken`, which may save the game.
        if self.own_item().stays_taken {
            me.remember(GONE, true);
        }
        self.taken(me, other);
        me.remove();
    }

    #[allow(unused_variables)]
    fn hurt(&mut self, me: Object, damage: f32, by: Object) {}
}

/// What makes something a thing to pick up.
#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    /// Degrees per second.
    pub spin: f32,
    /// The name under which it is counted, such as `coins`. See `count`.
    pub counts: String,
    /// How much it counts.
    pub worth: i32,
    /// It is still gone when the scene starts again with what is remembered, such as after `load_game`.
    pub stays_taken: bool,
    /// The name of the one who can take it.
    pub target: String,
    is_taken: bool,
}

impl Item {
    pub fn new() -> Self {
        Self {
            spin: 120.0,
            counts: String::new(),
            worth: 1,
            stays_taken: false,
            target: "Player".into(),
            is_taken: false,
        }
    }

    pub fn counts(self, name: &str) -> Self {
        Self {
            counts: name.into(),
            ..self
        }
    }
}

builders! {
    Item spin f32 worth i32 stays_taken bool target String
}

settings_of! {
    Item
    spin "Degrees per second."
    counts "The name under which it is counted, such as coins or keys. It stays counted in the next scene."
    worth "How much it counts."
    stays_taken "It is still gone in a saved game, and when the player comes back to this scene."
    target "The name of the object that can take it."
}

/// Makes something that flies until it hits. It has a `Flight`. `shoot` sends one off.
///
/// ```
/// projectile! {
///     pub struct Arrow {}
/// }
///
/// impl Projectile for Arrow {
///     fn flight() -> Flight {
///         Flight::new().speed(40.0).falls(9.8)
///     }
/// }
/// ```
#[macro_export]
macro_rules! projectile {
    ($(# $about:tt)* $seen:vis struct $name:ident { $($fields:tt)* }) => {
        $crate::__kind! { Projectile flight Flight HasFlight own_flight true [$(# $about)*] $name { $($fields)* } }
    };
}

/// What something that was shot does.
pub trait Projectile: HasFlight {
    /// How this kind flies. In the other functions it is `self.flight`.
    fn flight() -> Flight
    where
        Self: Sized,
    {
        Flight::new()
    }

    #[allow(unused_variables)]
    fn start(&mut self, me: Object) {}

    /// Sixty times a second. It flies, unless you write something else.
    fn update(&mut self, me: Object, dt: f32) {
        match self.own_flight().fly(me, dt) {
            Flying::On => {}
            Flying::Hit(hit) => {
                self.hit(me, hit);
                me.remove();
            }
            Flying::Over => me.remove(),
        }
    }

    /// When it hits something, just before it is gone. It takes health, unless you write something
    /// else.
    fn hit(&mut self, me: Object, hit: Hit) {
        let by = self.own_flight().shot_by().unwrap_or(me);
        hit.object.hurt(self.own_flight().damage, by);
    }

    #[allow(unused_variables)]
    fn touched(&mut self, me: Object, other: Object) {}

    #[allow(unused_variables)]
    fn hurt(&mut self, me: Object, damage: f32, by: Object) {}
}

/// How something flies that was shot.
#[derive(Clone, PartialEq, Debug)]
pub struct Flight {
    /// Meters per second.
    pub speed: f32,
    /// How much health it takes from what it hits.
    pub damage: f32,
    /// How fast it gets faster on its way down, in meters per second and second. 0 flies straight, and
    /// 9.8 falls like a stone.
    pub falls: f32,
    /// Seconds until it is gone, if it hits nothing.
    pub life: f32,
    velocity: Option<Vec3>,
    by: Option<Object>,
}

/// What came of one step.
pub enum Flying {
    On,
    Hit(Hit),
    /// Its time is over.
    Over,
}

impl Flight {
    pub fn new() -> Self {
        Self {
            speed: 30.0,
            damage: 20.0,
            falls: 0.0,
            life: 4.0,
            velocity: None,
            by: None,
        }
    }

    /// Who shot it, if they are still there.
    pub fn shot_by(&self) -> Option<Object> {
        self.by.filter(|by| by.exists())
    }

    /// Flies ahead for one step. Call it in every `update`.
    pub fn fly(&mut self, me: Object, dt: f32) -> Flying {
        let mut velocity = *self.velocity.get_or_insert_with(|| {
            self.by = SHOTS.with_borrow_mut(|shots| shots.remove(&me.0));
            FLYING.with_borrow_mut(|all| all.insert(me.0));
            me.forward() * self.speed
        });
        self.life -= dt;
        if self.life <= 0.0 {
            return Flying::Over;
        }
        velocity.y -= self.falls * dt;
        self.velocity = Some(velocity);
        let (from, step) = (me.position(), velocity * dt);
        // It looks ahead, so that nothing is too thin to be hit. It starts inside of who shot it.
        let (mut at, mut left) = (from, step.length());
        let mut without = self.by.unwrap_or(me);
        for _ in 0..16 {
            let Some(hit) = ray(at, step, left, Some(without)) else {
                break;
            };
            let flies = FLYING.with_borrow(|all| all.contains(&hit.object.0));
            if !flies && hit.object != me && Some(hit.object) != self.by {
                me.set_position(hit.position);
                return Flying::Hit(hit);
            }
            (at, left, without) = (hit.position, left - hit.distance, hit.object);
        }
        me.set_position(from + step);
        if self.falls != 0.0 {
            me.look_along(velocity);
        }
        Flying::On
    }
}

builders! {
    Flight speed f32 damage f32 falls f32 life f32
}

settings_of! {
    Flight
    speed "Meters per second."
    damage "How much health it takes from what it hits."
    falls "0 flies straight, and 9.8 falls like a stone."
    life "Seconds until it is gone, if it hits nothing."
}

/// Sends off a copy of a projectile. `from` is where it starts, and `by` who shoots, whom it doesn't
/// hit.
///
/// ```
/// shoot("Arrow", me, me.position(), camera::forward());
/// ```
pub fn shoot(name: &str, by: Object, from: Vec3, way: Vec3) -> Option<Object> {
    let new = spawn(name, from)?;
    new.look_along(way);
    SHOTS.with_borrow_mut(|shots| shots.insert(new.0, by));
    FLYING.with_borrow_mut(|all| all.insert(new.0));
    Some(new)
}

/// Makes a door, a gate or a lift. It has a `Leaf`, so it opens for the player and shuts behind them.
///
/// ```
/// door! {
///     pub struct Gate {}
/// }
///
/// impl Door for Gate {
///     fn leaf() -> Leaf {
///         Leaf::new().opens(vec3(3.0, 0.0, 0.0)).needs("keys")
///     }
/// }
/// ```
#[macro_export]
macro_rules! door {
    ($(# $about:tt)* $seen:vis struct $name:ident { $($fields:tt)* }) => {
        $crate::__kind! { Door leaf Leaf HasLeaf own_leaf true [$(# $about)*] $name { $($fields)* } }
    };
}

/// What a door does. Another script opens it with `door.with(|door: &mut Gate| door.leaf.open())`.
pub trait Door: HasLeaf {
    /// How this kind opens. In the other functions it is `self.leaf`.
    fn leaf() -> Leaf
    where
        Self: Sized,
    {
        Leaf::new()
    }

    #[allow(unused_variables)]
    fn start(&mut self, me: Object) {}

    /// Sixty times a second. It opens and shuts, unless you write something else.
    fn update(&mut self, me: Object, dt: f32) {
        match self.own_leaf().swing(me, dt) {
            Swinging::On => {}
            Swinging::Opens => self.opened(me),
            Swinging::Refuses(who) => self.refused(me, who),
        }
    }

    /// When it starts to open.
    #[allow(unused_variables)]
    fn opened(&mut self, me: Object) {}

    /// When someone comes who doesn't have what it needs.
    #[allow(unused_variables)]
    fn refused(&mut self, me: Object, who: Object) {
        show(format!("Locked. It needs: {}", self.own_leaf().needs));
    }

    #[allow(unused_variables)]
    fn touched(&mut self, me: Object, other: Object) {}

    #[allow(unused_variables)]
    fn hurt(&mut self, me: Object, damage: f32, by: Object) {}
}

/// The moving part of a door.
#[derive(Clone, PartialEq, Debug)]
pub struct Leaf {
    /// Where it goes when it opens, in meters: to its right, up, and behind it.
    pub opens: Vec3,
    /// Meters per second.
    pub speed: f32,
    /// How close someone has to be, in meters. With 0 only another script opens it.
    pub near: f32,
    /// Seconds until it shuts again. Below 0 it stays open.
    pub stays: f32,
    /// What has to be counted before it opens, such as `keys`. See `count`.
    pub needs: String,
    pub target: String,
    shut: Option<Vec3>,
    /// 0 is shut, and 1 is open.
    part: f32,
    /// Seconds that it stays open still.
    left: f32,
    was_near: bool,
    was_open: bool,
}

/// What a door does in one step.
pub enum Swinging {
    On,
    Opens,
    Refuses(Object),
}

impl Leaf {
    pub fn new() -> Self {
        Self {
            opens: vec3(0.0, 2.4, 0.0),
            speed: 3.0,
            near: 3.0,
            stays: 1.5,
            needs: String::new(),
            target: "Player".into(),
            shut: None,
            part: 0.0,
            left: 0.0,
            was_near: false,
            was_open: false,
        }
    }

    pub fn needs(self, name: &str) -> Self {
        Self {
            needs: name.into(),
            ..self
        }
    }

    /// Opens it, whoever is there.
    pub fn open(&mut self) {
        self.left = self.stays.abs().max(0.1);
    }

    pub fn is_open(&self) -> bool {
        self.part > 0.0
    }

    /// Goes on for one step. Call it in every `update`.
    pub fn swing(&mut self, me: Object, dt: f32) -> Swinging {
        let shut = *self.shut.get_or_insert_with(|| me.position());
        let who = match self.near > 0.0 {
            true => seek(&self.target).filter(|who| who.position().distance(shut) <= self.near),
            false => None,
        };
        let was_near = std::mem::replace(&mut self.was_near, who.is_some());
        let comes = who.is_some() && !was_near;
        let may = self.needs.is_empty() || recall::<i32>(&self.needs) > 0;
        if who.is_some() && may {
            self.open();
        } else if self.stays >= 0.0 {
            self.left -= dt;
        }
        let opens = self.left > 0.0;
        let was_open = std::mem::replace(&mut self.was_open, opens);
        let goal = if opens { 1.0 } else { 0.0 };
        if self.part != goal {
            let step = self.speed * dt / self.opens.length().max(0.01);
            self.part += (goal - self.part).clamp(-step, step);
            let way = turned(self.opens, vec3(0.0, me.rotation().y, 0.0));
            me.set_position(shut + way * self.part);
        }
        match who {
            _ if opens && !was_open => Swinging::Opens,
            Some(who) if comes && !may && !opens => Swinging::Refuses(who),
            _ => Swinging::On,
        }
    }
}

builders! {
    Leaf opens Vec3 speed f32 near f32 stays f32 target String
}

settings_of! {
    Leaf
    opens "Where it goes when it opens, in meters: to its right, up, and behind it."
    speed "Meters per second."
    near "How close someone has to be, in meters. With 0 only another script opens it."
    stays "Seconds until it shuts again. Below 0 it stays open."
    needs "What has to be counted before it opens, such as keys. Something to pick up can count that."
    target "The name of the object that it opens for."
}

/// Makes a place where something happens. It has a `Zone`, which is the box of its object. Nobody sees
/// it while the game runs, and nothing bumps into it.
///
/// ```
/// trigger! {
///     pub struct Goal {}
/// }
///
/// impl Trigger for Goal {
///     fn entered(&mut self, me: Object, who: Object) {
///         next_scene();
///     }
/// }
/// ```
#[macro_export]
macro_rules! trigger {
    ($(# $about:tt)* $seen:vis struct $name:ident { $($fields:tt)* }) => {
        $crate::__kind! { Trigger zone Zone HasZone own_zone false [$(# $about)*] $name { $($fields)* } }
    };
}

/// What a place does when someone goes in.
pub trait Trigger: HasZone {
    /// Who it waits for. In the other functions it is `self.zone`.
    fn zone() -> Zone
    where
        Self: Sized,
    {
        Zone::new()
    }

    /// When the game starts. It hides, unless you write something else.
    fn start(&mut self, me: Object) {
        me.hide();
    }

    /// Sixty times a second. It looks who is inside, unless you write something else.
    fn update(&mut self, me: Object, _dt: f32) {
        match self.own_zone().look(me) {
            Looking::On => {}
            Looking::Enters(who) => self.entered(me, who),
            Looking::Leaves(who) => self.left(me, who),
        }
    }

    #[allow(unused_variables)]
    fn entered(&mut self, me: Object, who: Object) {}

    #[allow(unused_variables)]
    fn left(&mut self, me: Object, who: Object) {}

    #[allow(unused_variables)]
    fn touched(&mut self, me: Object, other: Object) {}

    #[allow(unused_variables)]
    fn hurt(&mut self, me: Object, damage: f32, by: Object) {}
}

/// Who a place waits for.
#[derive(Clone, PartialEq, Debug)]
pub struct Zone {
    /// Only the first time.
    pub once: bool,
    pub target: String,
    inside: bool,
    is_over: bool,
}

/// What a place sees in one step.
pub enum Looking {
    On,
    Enters(Object),
    Leaves(Object),
}

impl Zone {
    pub fn new() -> Self {
        Self {
            once: false,
            target: "Player".into(),
            inside: false,
            is_over: false,
        }
    }

    /// Looks who is in the box of its object. Call it in every `update`.
    pub fn look(&mut self, me: Object) -> Looking {
        if self.is_over {
            return Looking::On;
        }
        let Some(who) = seek(&self.target) else {
            // Who is gone has left too.
            self.is_over = self.once && self.inside;
            self.inside = false;
            return Looking::On;
        };
        let is_inside = me.has_inside(who.position());
        if is_inside == std::mem::replace(&mut self.inside, is_inside) {
            return Looking::On;
        }
        if !is_inside {
            self.is_over = self.once;
            return Looking::Leaves(who);
        }
        Looking::Enters(who)
    }
}

builders! {
    Zone once bool target String
}

settings_of! {
    Zone
    once "It happens only the first time."
    target "The name of the object that it waits for."
}

/// Makes a place where new objects come from. It has a `Supply`. Nobody sees it while the game runs.
///
/// ```
/// spawner! {
///     pub struct Nest {}
/// }
///
/// impl Spawner for Nest {
///     fn supply() -> Supply {
///         Supply::new().brings("Wolf").every(8.0)
///     }
/// }
/// ```
#[macro_export]
macro_rules! spawner {
    ($(# $about:tt)* $seen:vis struct $name:ident { $($fields:tt)* }) => {
        $crate::__kind! { Spawner supply Supply HasSupply own_supply false [$(# $about)*] $name { $($fields)* } }
    };
}

/// What a place does that brings new objects.
pub trait Spawner: HasSupply {
    /// What it brings, and how often. In the other functions it is `self.supply`.
    fn supply() -> Supply
    where
        Self: Sized,
    {
        Supply::new()
    }

    /// When the game starts. It hides, unless you write something else.
    fn start(&mut self, me: Object) {
        me.hide();
    }

    /// Sixty times a second. It brings what it has, unless you write something else.
    fn update(&mut self, me: Object, dt: f32) {
        if let Some(new) = self.own_supply().bring(me, dt) {
            self.brought(me, new);
        }
    }

    /// When it made a new one.
    #[allow(unused_variables)]
    fn brought(&mut self, me: Object, new: Object) {}

    #[allow(unused_variables)]
    fn touched(&mut self, me: Object, other: Object) {}

    #[allow(unused_variables)]
    fn hurt(&mut self, me: Object, damage: f32, by: Object) {}
}

/// What comes out of a place, and how often.
#[derive(Clone, PartialEq, Debug)]
pub struct Supply {
    /// The name of a reusable object, or of an object in the scene.
    pub brings: String,
    /// Seconds from one to the next.
    pub every: f32,
    /// How many of its own are there at once.
    pub most: i32,
    /// How many it has in all. With 0 there is no end.
    pub total: i32,
    /// How far around it they appear, in meters.
    pub around: f32,
    /// It waits until someone is this close, in meters. With 0 it never waits.
    pub near: f32,
    pub target: String,
    living: Vec<Object>,
    made: i32,
    wait: f32,
}

impl Supply {
    pub fn new() -> Self {
        Self {
            brings: "Enemy".into(),
            every: 5.0,
            most: 3,
            total: 0,
            around: 1.5,
            near: 0.0,
            target: "Player".into(),
            living: Vec::new(),
            made: 0,
            wait: 0.0,
        }
    }

    pub fn brings(self, name: &str) -> Self {
        Self {
            brings: name.into(),
            ..self
        }
    }

    /// It has brought all it has, and none of them is left.
    pub fn is_over(&self) -> bool {
        self.total > 0 && self.made >= self.total && self.living.iter().all(|one| !one.exists())
    }

    /// Makes the next one when it is time. Call it in every `update`.
    pub fn bring(&mut self, me: Object, dt: f32) -> Option<Object> {
        self.wait -= dt;
        if self.wait > 0.0 || self.total > 0 && self.made >= self.total {
            return None;
        }
        // Looks again in a moment if there is nothing to do now.
        self.wait = 0.25;
        self.living.retain(|one| one.exists());
        if self.living.len() as i32 >= self.most {
            return None;
        }
        let at = me.position();
        let is_near = |who: Object| who.position().distance(at) <= self.near;
        if self.near > 0.0 && !seek(&self.target).is_some_and(is_near) {
            return None;
        }
        let way = Vec3::from_angle(random(0.0, 360.0)) * random(0.0, self.around.max(0.0));
        self.wait = self.every.max(0.05);
        let new = spawn(&self.brings, at + way)?;
        self.living.push(new);
        self.made += 1;
        Some(new)
    }
}

builders! {
    Supply every f32 most i32 total i32 around f32 near f32 target String
}

settings_of! {
    Supply
    brings "The name of a reusable object, or of an object in the scene."
    every "Seconds from one to the next."
    most "How many of its own are there at once."
    total "How many it has in all. With 0 there is no end."
    around "How far around it they appear, in meters."
    near "It waits until someone is this close, in meters. With 0 it never waits."
    target "The name of the object that it waits for."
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
            fn __pressed(&mut self, screen: &str, button: &str) {
                $crate::Game::pressed(self, screen, button);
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

    /// When a button of a screen is pressed, or a slider or a switch is changed, also while the game waits.
    /// Both are names. What a slider or a switch is set to is a remembered value: `recall`.
    /// `"Esc"` is the button if the player closed the screen.
    #[allow(unused_variables)]
    fn pressed(&mut self, screen: &str, button: &str) {}
}

/// Makes a reusable object with this name, in a place. Without one, it copies the object of the scene
/// that has this name. Hide that one: what is hidden does nothing.
pub fn spawn(name: &str, place: Vec3) -> Option<Object> {
    let saved = unsafe { host::find(name.as_ptr(), name.len() as u32, 0, 1) };
    let Some(model) = object_from(saved).or_else(|| Object::find(name)) else {
        say(1, &format!("There is no object called {name} to spawn."));
        return None;
    };
    let new = model.copy();
    new.set_position(place);
    Some(new)
}

/// The object with this name. Everybody who asks for the same one shares the search.
fn seek(name: &str) -> Option<Object> {
    let now = time();
    SOUGHT.with_borrow_mut(|sought| {
        let (found, next) = match sought.get_mut(name) {
            Some(known) => known,
            None => sought.entry(name.into()).or_insert((None, 0.0)),
        };
        if found.is_none_or(|found| !found.exists()) {
            *found = None;
            if now >= *next {
                *next = now + 0.25;
                *found = Object::find(name);
            }
        }
        *found
    })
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

// ---------------------------------------------------------------- Scenes

/// Ends this scene and goes on in another one of the project, by its name. What `remember` and `count`
/// know stays.
pub fn load_scene(name: &str) {
    unsafe { host::go_on(name.as_ptr(), name.len() as u32, 0) }
}

/// Goes on in the scene whose tab is behind this one. After the last one comes the first.
pub fn next_scene() {
    unsafe { host::go_on([].as_ptr(), 0, 1) }
}

/// The name of the scene that is played.
pub fn scene_name() -> String {
    text_from(0, "")
}

/// Keeps a value for later, also for the next scenes. It is gone when the game stops, unless `save_game`
/// saves it, and `restart` puts back what it was when the scene started.
///
/// ```
/// remember("health", self.health);
/// ```
pub fn remember(name: &str, value: impl Value) {
    let value = value.text();
    unsafe {
        host::remember(
            name.as_ptr(),
            name.len() as u32,
            value.as_ptr(),
            value.len() as u32,
        );
    }
}

/// A value that was kept, or else 0, nothing or `false`.
///
/// ```
/// let coins: i32 = recall("coins");
/// ```
pub fn recall<T: Value + Default>(name: &str) -> T {
    read_from(1, name)
}

/// If something was kept under this name.
pub fn knows(name: &str) -> bool {
    unsafe { host::text(1, name.as_ptr(), name.len() as u32, [].as_mut_ptr(), 0) != NOTHING }
}

/// Adds to a number that is kept, such as coins or keys, and returns how many there are now.
pub fn count(name: &str, more: i32) -> i32 {
    let now = recall::<i32>(name).saturating_add(more);
    remember(name, now);
    now
}

/// Forgets what was kept under this name.
pub fn forget(name: &str) {
    saved(3, name);
}

// ---------------------------------------------------------------- Screens

/// Menus and health bars, by their names in the assets. They show what `remember` keeps, and sliders and
/// switches in them change it.
pub mod screen {
    use super::host;

    pub fn open(name: &str) {
        ask(0, name);
    }

    pub fn close(name: &str) {
        ask(1, name);
    }

    pub fn is_open(name: &str) -> bool {
        ask(2, name) != 0
    }

    fn ask(what: u32, name: &str) -> u32 {
        unsafe { host::screen(what, name.as_ptr(), name.len() as u32) }
    }
}

// ---------------------------------------------------------------- Saved games

/// Saves the game under a name, such as `"Slot 1"`, and returns if that worked. What `remember` and `count`
/// know is saved, and the scene, which is the next one right after `load_scene` or `next_scene`. It is still there
/// when the game is closed and started again.
///
/// Where things are is not saved by itself. Remember what matters, and look for it in `start`:
///
/// ```
/// remember("place", me.position());
/// save_game("Slot 1");
/// ```
pub fn save_game(name: &str) -> bool {
    saved(0, name)
}

/// Goes on with a saved game: its scene starts after this step, with what was remembered then. `false` if
/// there is none of this name.
pub fn load_game(name: &str) -> bool {
    saved(1, name)
}

pub fn delete_game(name: &str) {
    saved(2, name);
}

/// Forgets everything that was remembered and starts in the first scene after this step. Saved games stay. What
/// you `remember` right after it is known there, such as how hard the game should be.
pub fn new_game() {
    saved(4, "");
}

/// All saved games, the last one first.
///
/// ```
/// if let Some(last) = saved_games().first() {
///     load_game(&last.name);
/// }
/// ```
pub fn saved_games() -> Vec<SavedGame> {
    let names = text_from(3, "");
    let names = names.lines().map(|name| SavedGame {
        name: name.into(),
        scene: text_from(4, name),
        when: text_from(5, name),
    });
    names.collect()
}

/// One of the `saved_games`.
#[derive(Clone, PartialEq, Debug)]
pub struct SavedGame {
    pub name: String,
    /// The name of the scene where it goes on.
    pub scene: String,
    /// When it was saved, on the clock of the player: `2027-01-02 14:30`.
    pub when: String,
}

impl SavedGame {
    /// What was remembered when it was saved, to show it before it is loaded.
    ///
    /// ```
    /// let coins: i32 = saved.recall("coins");
    /// ```
    pub fn recall<T: Value + Default>(&self, name: &str) -> T {
        read_from(6, &format!("{}\n{name}", self.name))
    }
}

/// Keeps a value for good, such as a record or what the player chose. It is there in
/// every later game, whatever is loaded.
///
/// ```
/// keep("record", kept::<i32>("record").max(self.points));
/// ```
pub fn keep(name: &str, value: impl Value) {
    let value = value.text();
    unsafe {
        host::keep(
            name.as_ptr(),
            name.len() as u32,
            value.as_ptr(),
            value.len() as u32,
        );
    }
}

/// A value that `keep` has, or else 0, nothing or `false`.
pub fn kept<T: Value + Default>(name: &str) -> T {
    read_from(2, name)
}

/// 0 saves, 1 loads and 2 deletes a game. 3 forgets a value, and 4 all of them.
fn saved(what: u32, name: &str) -> bool {
    let works = unsafe { host::saved(what, name.as_ptr(), name.len() as u32) != 0 };
    if works && [1, 4].contains(&what) {
        LEAVES.set(true);
    }
    works
}

/// A value from a text that the engine has.
fn read_from<T: Value + Default>(what: u32, name: &str) -> T {
    let mut value = T::default();
    let length = unsafe { host::text(what, name.as_ptr(), name.len() as u32, [].as_mut_ptr(), 0) };
    if length != NOTHING {
        value.read(&text_from(what, name));
    }
    value
}

/// A text that the engine has: 0 is the name of the scene, 1 what was remembered under a name, and 2 what
/// is kept for good. 3 is the names of all saved games, 4 the scene of one, 5 when it was saved, and 6 what
/// it remembers, by both names. 7 is what an object is remembered by.
fn text_from(what: u32, name: &str) -> String {
    let mut text = vec![0; 200];
    loop {
        let most = text.len();
        let (name, length) = (name.as_ptr(), name.len() as u32);
        let length = unsafe { host::text(what, name, length, text.as_mut_ptr(), most as u32) };
        if length == NOTHING {
            return String::new();
        }
        text.resize(length as usize, 0);
        if length as usize <= most {
            return String::from_utf8_lossy(&text).into_owned();
        }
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
            from = (object.0 & PLACE) + 1;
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

    /// Puts it somewhere else, whatever is in the way. What is attached goes back to its bone: use
    /// `attach_at` to move it there.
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

    /// The way that it looks.
    pub fn forward(self) -> Vec3 {
        turned(-Vec3::Z, self.rotation())
    }

    /// Turns it until it looks this way, also up or down.
    pub fn look_along(self, way: Vec3) {
        let way = way.normalize();
        if way != Vec3::ZERO {
            let up = way.y.clamp(-1.0, 1.0).asin().to_degrees();
            self.set_rotation(vec3(up, way.angle(), 0.0));
        }
    }

    /// If a place is in the box of this object, as large and as turned as it is.
    pub fn has_inside(self, place: Vec3) -> bool {
        let way = turned_back(place - self.position(), self.rotation());
        let half = self.scale() * 0.5;
        way.x.abs() <= half.x.abs() && way.y.abs() <= half.y.abs() && way.z.abs() <= half.z.abs()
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

    /// How far a lamp shines.
    pub fn set_range(self, meters: f32) {
        self.put(7, vec3(meters, 0.0, 0.0));
    }

    /// A spot lamp's cone, and its soft part from 0 to 1. `look_along` aims it.
    pub fn set_cone(self, degrees: f32, soft: f32) {
        self.put(8, vec3(degrees, soft, 0.0));
    }

    /// Hits it. Only for what physics moves and for bodies that collapsed.
    pub fn push(self, push: Vec3) {
        self.put(6, push);
    }

    /// Moves it for one step, in meters per second. It slides along walls, climbs
    /// stairs and pushes loose things. Nothing pulls it down, so add that.
    /// Returns if it stands on something. Call it in every `update`. With Moves Object, only the way up and
    /// down counts, and its animation does the rest. Does nothing while it lies.
    pub fn walk(self, velocity: Vec3) -> bool {
        unsafe { host::walk(self.0, velocity.x, velocity.y, velocity.z) != 0 }
    }

    /// Where to go next to get to a place: around walls, through open doors, up stairs and down from low
    /// ledges. That is a corner on the way, or the place itself when nothing is in between.
    /// `None` if there is no way, or while it looks for one, so ask again later.
    ///
    /// ```
    /// if let Some(next) = me.way_to(goal) {
    ///     me.walk((next - me.position()).with_y(0.0).normalize() * 3.0 - Vec3::Y);
    /// }
    /// ```
    pub fn way_to(self, place: Vec3) -> Option<Vec3> {
        match self.find_way(place) {
            Way::Next(next) => Some(next),
            _ => None,
        }
    }

    fn find_way(self, place: Vec3) -> Way {
        let mut out = [0.0; 3];
        match unsafe { host::way(self.0, place.x, place.y, place.z, out.as_mut_ptr()) } {
            0 => Way::Missing,
            1 => Way::Next(vec3(out[0], out[1], out[2])),
            _ => Way::Looking,
        }
    }

    /// The names of its animations, if it has a skeleton or moving parts. More
    /// can be added under Animation in the Inspector.
    pub fn animations(self) -> Vec<String> {
        let names = self.text_about_animations(0);
        let names = names.split('\u{1}').filter(|name| !name.is_empty());
        names.map(String::from).collect()
    }

    /// Plays an animation over and over. It takes `fade` seconds until only this one is seen. If it
    /// plays already, it goes on. Returns false if there is no
    /// such animation.
    ///
    /// ```
    /// me.play("Idle", 0.2);
    /// ```
    pub fn play(self, animation: &str, fade: f32) -> bool {
        self.animate(0, animation, fade, 0.0)
    }

    /// Plays an animation once and stays as it is at its end, such as for lying down. If it
    /// plays already, it goes on, and at its end it stays there. To see it again, play something else before.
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

    /// The shapes of its face, such as `"jawOpen"`.
    pub fn faces(self) -> Vec<String> {
        let names = self.text_about_animations(2);
        let names = names.split('\u{1}').filter(|name| !name.is_empty());
        names.map(String::from).collect()
    }

    /// Makes a shape of its face this strong in `fade` seconds, on top of its animations. 1 is as it was
    /// modelled.
    pub fn set_face(self, shape: &str, strength: f32, fade: f32) -> bool {
        self.animate(5, shape, fade, strength)
    }

    /// Plays a voice of the assets where it is, and moves its mouth to it.
    pub fn say(self, sound: &str) -> Sound {
        let voice = self.sound(sound);
        self.animate(6, &format!("{sound}\u{1}{}", voice.0), 0.0, 0.0);
        voice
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
        self.place_of_bone(name).map(|(place, _)| place)
    }

    /// How one of its bones is turned now, around x, y and z, in degrees.
    pub fn bone_rotation(self, name: &str) -> Option<Vec3> {
        self.place_of_bone(name).map(|(_, rotation)| rotation)
    }

    fn place_of_bone(self, name: &str) -> Option<(Vec3, Vec3)> {
        let mut out = [0.0; 6];
        let found =
            unsafe { host::bone(self.0, name.as_ptr(), name.len() as u32, out.as_mut_ptr()) };
        (found != 0).then(|| (vec3(out[0], out[1], out[2]), vec3(out[3], out[4], out[5])))
    }

    /// Lets it stay with a bone of a character from now on, such as `"RightHand"`. It stays as it is now
    /// as seen from the bone. It goes through others then, but `touched` says whom it touches. Returns
    /// false if that can't be.
    ///
    /// The Inspector can do this too, under Attached. For something that is on the back first and in the
    /// hand later, attach two of them there, and use `hide` and `show`.
    pub fn attach(self, to: Object, bone: &str) -> bool {
        let length = bone.len() as u32;
        unsafe { host::attach(self.0, to.0, bone.as_ptr(), length, std::ptr::null()) != 0 }
    }

    /// The same at a place as seen from the bone, in meters, and turned around x, y and z, in degrees.
    pub fn attach_at(self, to: Object, bone: &str, place: Vec3, rotation: Vec3) -> bool {
        let given = [
            place.x, place.y, place.z, rotation.x, rotation.y, rotation.z,
        ];
        let length = bone.len() as u32;
        unsafe { host::attach(self.0, to.0, bone.as_ptr(), length, given.as_ptr()) != 0 }
    }

    /// Lets go of it. It stays where it is, or falls if its body is moving.
    pub fn detach(self) {
        unsafe { host::detach(self.0) }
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

    /// Nobody sees or touches it then, nor what is attached to it. Its scripts go on.
    pub fn hide(self) {
        unsafe { host::hide(self.0, 1) }
    }

    pub fn show(self) {
        unsafe { host::hide(self.0, 0) }
    }

    /// Sets off its Explosion. False if it has none left.
    pub fn explode(self) -> bool {
        unsafe { host::explode(self.0, 0.0, 0.0, 0.0, 0.0) != 0 }
    }

    /// If pieces of it came off, it fell with a part of its building, or it exploded.
    pub fn is_broken(self) -> bool {
        unsafe { host::is_broken(self.0) != 0 }
    }

    /// How much of the building that it is a part of still stands, from 0 to 1.
    pub fn standing(self) -> f32 {
        unsafe { host::standing(self.0) }
    }

    /// Lets its particles come out at once, as many as Burst says. False for dust, rain, snow and others
    /// without bursts.
    pub fn burst(self) -> bool {
        unsafe { host::particles(self.0, 0, 0.0) != 0 }
    }

    /// The same somewhere else, such as sparks where something hits. They fly along `way`, if it isn't zero.
    pub fn burst_at(self, place: Vec3, way: Vec3) -> bool {
        unsafe { host::burst_at(self.0, place.x, place.y, place.z, way.x, way.y, way.z) != 0 }
    }

    /// Changes the Amount of its particles.
    pub fn set_amount(self, amount: f32) {
        unsafe { host::particles(self.0, 3, amount) };
    }

    /// No new ones come. Smoke, fire and sparks that are there stay until they are gone by themselves.
    pub fn stop_particles(self) {
        unsafe { host::particles(self.0, 1, 0.0) };
    }

    pub fn start_particles(self) {
        unsafe { host::particles(self.0, 2, 0.0) };
    }

    /// Remembers something about this object, such as a door that is open. It finds it again after
    /// `load_game`, or when the player comes back to the scene. What was made while the game runs remembers nothing.
    ///
    /// ```
    /// me.remember("open", true);
    /// ```
    pub fn remember(self, name: &str, value: impl Value) {
        if let Some(name) = self.lasting(name) {
            remember(&name, value);
        }
    }

    /// What this object remembered, or else 0, nothing or `false`. Ask in `start`.
    pub fn recall<T: Value + Default>(self, name: &str) -> T {
        self.lasting(name)
            .map_or_else(T::default, |name| recall(&name))
    }

    /// Takes it out of the game like `remove`, and it stays gone when the scene starts again with what is
    /// remembered, also in a saved game.
    pub fn remove_for_good(self) {
        self.remember(GONE, true);
        self.remove();
    }

    fn lasting(self, name: &str) -> Option<String> {
        let own = text_from(7, &self.0.to_string());
        (!own.is_empty()).then(|| format!("{own}/{name}"))
    }

    /// Takes it out of the game, with its scripts.
    pub fn remove(self) {
        // Its number is used again one day.
        FLYING.with_borrow_mut(|all| all.remove(&self.0));
        ENEMIES.with_borrow_mut(|all| all.remove(&self.0));
        SHOTS.with_borrow_mut(|shots| shots.remove(&self.0));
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

    /// Gives health back.
    pub fn heal(self, health: f32) {
        self.hurt(-health, self);
    }

    /// Tells the rules of the game that it died, and then takes it out. The body of a character falls and
    /// stays there, with what it holds, unless Collapses is off in the Inspector.
    pub fn die(self) {
        LATER.with_borrow_mut(|later| later.push(Later::Died(self)));
    }

    /// Lets a character fall as if nothing held it up. Its scripts go on, but it can't walk. `push`
    /// pushes its body. False for everything that has no body with a skeleton, and with Collapses switched off.
    pub fn collapse(self) -> bool {
        unsafe { host::body(self.0, 0) != 0 }
    }

    /// Lets a character that collapsed get up again, where it lies.
    pub fn stand_up(self) {
        unsafe { host::body(self.0, 1) };
    }

    /// If it collapsed and didn't get up again.
    pub fn is_lying(self) -> bool {
        unsafe { host::body(self.0, 2) != 0 }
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
        let all = all.filter(|script| !script.is_model && (script.kind.is)() == TypeId::of::<T>());
        all.map(|script| script.object).collect()
    }

    /// Another one like it, in the same place, with the same scripts. Hidden objects are good to
    /// copy from: the copy is not hidden. The copy of a character holds nothing, and the copy of something
    /// that is held is free.
    pub fn copy(self) -> Self {
        let copy = Self(unsafe { host::copy(self.0) });
        if copy.0 == NOTHING {
            return copy;
        }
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
    object_from(unsafe { host::find(name.as_ptr(), name.len() as u32, from, 0) })
}

fn object_from(found: u32) -> Option<Object> {
    (found != NOTHING).then_some(Object(found))
}

/// A direction of an object, as it is when the object is turned by these degrees.
fn turned(way: Vec3, degrees: Vec3) -> Vec3 {
    let way = around_z(way, degrees.z);
    around_y(around_x(way, degrees.x), degrees.y)
}

/// The other way around.
fn turned_back(way: Vec3, degrees: Vec3) -> Vec3 {
    let way = around_x(around_y(way, -degrees.y), -degrees.x);
    around_z(way, -degrees.z)
}

fn around_x(way: Vec3, degrees: f32) -> Vec3 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    vec3(way.x, way.y * cos - way.z * sin, way.y * sin + way.z * cos)
}

fn around_y(way: Vec3, degrees: f32) -> Vec3 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    vec3(way.x * cos + way.z * sin, way.y, way.z * cos - way.x * sin)
}

fn around_z(way: Vec3, degrees: f32) -> Vec3 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    vec3(way.x * cos - way.y * sin, way.x * sin + way.y * cos, way.z)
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

/// Something explodes there. It reaches `radius` meters, pushes what is loose and sets off what is Explosive.
/// Concrete breaks up to half of that: 0.5 is a bullet, 3 a grenade, 6 breaks a column. It hurts nobody:
/// see `explosion_by`. Flying rubble calls `hurt` by itself.
pub fn explosion(place: Vec3, radius: f32) {
    unsafe { host::explode(NOTHING, place.x, place.y, place.z, radius) };
}

/// The same, and it calls `hurt` for everything with a script, with this damage in the middle and less further
/// away. Who is behind a wall is spared.
pub fn explosion_by(by: Object, place: Vec3, radius: f32, damage: f32) {
    hurt_around(by, place, radius, damage);
    explosion(place, radius);
}

fn hurt_around(by: Object, place: Vec3, radius: f32, damage: f32) {
    let mut known = HashSet::new();
    for script in all() {
        let who = script.object;
        if script.is_model || script.gone.get() || !known.insert(who.0) {
            continue;
        }
        let way = who.position() - place;
        let far = way.length();
        // From a bit above, where the ground isn't in the way.
        let from = place + Vec3::Y * 0.3;
        let hit = ray(from, who.position() - from, far, Some(by));
        if far < radius && hit.is_none_or(|hit| hit.object == who) {
            who.hurt(damage * (1.0 - far / radius), by);
        }
    }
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

/// Presses a round hollow or a track into soft ground below, from one place to another, `width` meters wide.
/// A `depth` of 1 is as deep as its Soft Ground. For craters, `from` is `to`.
pub fn press(from: Vec3, to: Vec3, width: f32, depth: f32) {
    unsafe { host::press(from.x, from.y, from.z, to.x, to.y, to.z, width, depth) }
}

// ---------------------------------------------------------------- Keys, mouse, camera

/// Keys by where they are on an American keyboard, and the buttons of the mouse and of a controller, by where
/// they are on one for the Xbox. L2 and R2 are the triggers, L3 and R3 press a stick. In an exported game,
/// `PadStart` opens the menu and never gets here, like Esc.
#[rustfmt::skip]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z,
    Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    Up, Down, Left, Right, Space, Enter, Tab, Backspace, Shift, Control, Alt,
    MouseLeft, MouseRight, MouseMiddle,
    PadA, PadB, PadX, PadY, PadUp, PadDown, PadLeft, PadRight, PadL1, PadR1, PadL2, PadR2, PadL3, PadR3,
    PadStart, PadBack,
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

/// One of the two sticks or triggers of a controller.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
}

/// Where a stick is: to the right and up, each from -1 to 1. The right one turns a camera that follows
/// something by itself, like the mouse.
pub fn stick(side: Side) -> (f32, f32) {
    let all = controller();
    match side {
        Side::Left => (all[0], all[1]),
        Side::Right => (all[2], all[3]),
    }
}

/// How far a trigger is pulled, from 0 to 1.
pub fn trigger(side: Side) -> f32 {
    controller()[4 + side as usize]
}

/// Where the player wants to walk, by W A S D, the arrow keys or the left stick: to the right and ahead, at most
/// 1 long.
///
/// ```
/// let (right, ahead) = walk_keys();
/// let way = camera::right() * right + camera::forward().with_y(0.0).normalize() * ahead;
/// me.walk(way * self.speed);
/// ```
pub fn walk_keys() -> (f32, f32) {
    let on = |one, other| f32::from(key(one) || key(other));
    let right = on(Key::D, Key::Right) - on(Key::A, Key::Left);
    let ahead = on(Key::W, Key::Up) - on(Key::S, Key::Down);
    let (x, y) = stick(Side::Left);
    let (right, ahead) = (right + x, ahead + y);
    let length = right.hypot(ahead).max(1.0);
    (right / length, ahead / length)
}

/// If a controller was used last, and not the keyboard or the mouse.
pub fn uses_controller() -> bool {
    controller()[6] != 0.0
}

/// The right stick with the speed and direction that the player chose, for a camera that a script places.
pub fn look_stick() -> (f32, f32) {
    let all = controller();
    (all[8], all[9])
}

/// What is written on a button, for texts. `PadA` is "A", or "Cross" on a controller from Sony.
pub fn button_name(key: Key) -> String {
    let maker = controller()[7] as usize;
    // From Microsoft, Sony and Nintendo.
    let names = match key {
        Key::PadA => ["A", "Cross", "B"],
        Key::PadB => ["B", "Circle", "A"],
        Key::PadX => ["X", "Square", "Y"],
        Key::PadY => ["Y", "Triangle", "X"],
        Key::PadUp => ["Up on the cross"; 3],
        Key::PadDown => ["Down on the cross"; 3],
        Key::PadLeft => ["Left on the cross"; 3],
        Key::PadRight => ["Right on the cross"; 3],
        Key::PadL1 => ["LB", "L1", "L"],
        Key::PadR1 => ["RB", "R1", "R"],
        Key::PadL2 => ["LT", "L2", "ZL"],
        Key::PadR2 => ["RT", "R2", "ZR"],
        Key::PadL3 | Key::PadR3 => {
            let left = key == Key::PadL3;
            return format!("The {} stick", if left { "left" } else { "right" });
        }
        Key::PadStart => ["Menu", "Options", "+"],
        Key::PadBack => ["View", "Create or Share", "-"],
        Key::MouseLeft => ["Left mouse button"; 3],
        Key::MouseRight => ["Right mouse button"; 3],
        Key::MouseMiddle => ["Middle mouse button"; 3],
        _ => return format!("{key:?}").replace("Digit", ""),
    };
    names[maker.min(2)].into()
}

fn controller() -> [f32; 10] {
    let mut out = [0.0; 10];
    unsafe { host::controller(out.as_mut_ptr()) };
    out
}

/// What the game is seen from.
pub mod camera {
    use super::{Object, Vec3, host, vec3};

    /// Stays behind an object. The mouse turns it around, and walls push it closer. It looks at
    /// `height` meters above the middle of the object. A distance of 0 sees with the eyes of the
    /// object. Once is enough.
    pub fn follow(object: Object, distance: f32, height: f32) {
        unsafe { host::follow(object.0, distance, height, 0.0) }
    }

    /// The same, but it looks past the object, `side` meters to the right of it, or to the left with
    /// less than 0. That is good for aiming. Call it in every `update` with other numbers to go softly
    /// from one view to another.
    ///
    /// ```
    /// camera::follow_beside(me, 2.0, 0.6, 0.6);
    /// ```
    pub fn follow_beside(object: Object, distance: f32, height: f32, side: f32) {
        unsafe { host::follow(object.0, distance, height, side) }
    }

    /// How fast the mouse and the stick turn the camera. 1 is as the player chose, less is for aiming.
    ///
    /// ```
    /// camera::look_speed(if key(Key::MouseRight) || key(Key::PadL2) { 0.4 } else { 1.0 });
    /// ```
    pub fn look_speed(speed: f32) {
        unsafe { host::look_speed(speed) }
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

    /// Changes a parameter of a Sound Cue, a Synth or Music: a number, or one of its choices. A Switch looks at it
    /// when it starts, and everything else all the time.
    ///
    /// ```
    /// me.sound("Steps").set("Ground", "Grass");
    /// self.engine.set("Speed", self.speed);
    /// ```
    pub fn set<'a>(self, name: &str, value: impl Into<SoundValue<'a>>) -> Self {
        let (text, number) = match value.into() {
            SoundValue::Number(number) => ("", number),
            SoundValue::Choice(text) => (text, 0.0),
        };
        let (length, text_length) = (name.len() as u32, text.len() as u32);
        unsafe {
            host::set_sound(
                self.0,
                name.as_ptr(),
                length,
                text.as_ptr(),
                text_length,
                number,
            )
        };
        self
    }

    /// Starts a Trigger of a Synth, or plays a short hit of Music on its next beat.
    ///
    /// ```
    /// self.music.hit("Discovery");
    /// ```
    pub fn hit(self, name: &str) -> Self {
        unsafe { host::hit_sound(self.0, name.as_ptr(), name.len() as u32) };
        self
    }

    /// Lets Music go to another section. It waits for the beat that the section has in the Details.
    ///
    /// ```
    /// self.music.section("Fight");
    /// ```
    pub fn section(self, name: &str) -> Self {
        self.set("Section", name)
    }

    /// If Music is in this section now.
    pub fn is_in(self, name: &str) -> bool {
        unsafe { host::is_in_section(self.0, name.as_ptr(), name.len() as u32) != 0 }
    }

    /// How many beats of Music were heard, such as 8.5 in the middle of the ninth. Other sounds have no beat.
    ///
    /// ```
    /// let beat = self.music.beat().floor();
    /// if beat != self.beat {
    ///     self.beat = beat;
    ///     // Something that happens on every beat.
    /// }
    /// ```
    pub fn beat(self) -> f32 {
        unsafe { host::beat(self.0) }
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

/// What a parameter of a sound can be.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SoundValue<'a> {
    Number(f32),
    Choice(&'a str),
}

impl From<f32> for SoundValue<'_> {
    fn from(number: f32) -> Self {
        Self::Number(number)
    }
}

impl From<i32> for SoundValue<'_> {
    fn from(number: i32) -> Self {
        Self::Number(number as f32)
    }
}

impl<'a> From<&'a str> for SoundValue<'a> {
    fn from(text: &'a str) -> Self {
        Self::Choice(text)
    }
}

impl<'a> From<&'a String> for SoundValue<'a> {
    fn from(text: &'a String) -> Self {
        Self::Choice(text)
    }
}

/// A group of sounds in the Mixer.
///
/// ```
/// group("Music").fade(0.2, 1.0);
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct SoundGroup<'a>(&'a str);

/// A group of sounds in the Mixer, by its name. Changing its volume changes all sounds in it, such as for
/// a menu in which the player chooses how loud the music is.
pub fn group(name: &str) -> SoundGroup<'_> {
    SoundGroup(name)
}

impl SoundGroup<'_> {
    /// 1 is as loud as in the Mixer, and 0 is silent. It stays so in the next scene, until the game ends.
    pub fn volume(self, volume: f32) -> Self {
        self.fade(volume, 0.0)
    }

    /// Changes its volume slowly, in this many seconds.
    pub fn fade(self, volume: f32, seconds: f32) -> Self {
        let length = self.0.len() as u32;
        unsafe { host::change_group(self.0.as_ptr(), length, volume, seconds) };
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

/// Starts this scene again, with what was remembered when it began. `new_game` starts from the beginning.
pub fn restart() {
    unsafe { host::restart() }
}

/// Ends the game. An exported game closes, and in Maximus it is like Stop.
pub fn quit() {
    unsafe { host::quit() }
}

fn say(level: u32, text: &str) {
    unsafe { host::say(level, text.as_ptr(), text.len() as u32) }
}

/// What an object that is gone for good remembers. The engine looks for it.
const GONE: &str = "gone";
const NOTHING: u32 = u32::MAX;
/// The part of an object's number that is its place in the list of the engine.
const PLACE: u32 = (1 << 20) - 1;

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
        /// `given` is a place and how it is turned, or null to leave it where it is.
        pub fn attach(object: u32, to: u32, bone: *const u8, length: u32, given: *const f32)
        -> u32;
        pub fn detach(object: u32);
        pub fn hide(object: u32, hidden: u32);
        /// `what` is 0 to collapse, 1 to get up, 2 to ask if it lies and 3 to leave the body behind.
        pub fn body(object: u32, what: u32) -> u32;
        pub fn explode(object: u32, x: f32, y: f32, z: f32, radius: f32) -> u32;
        pub fn is_broken(object: u32) -> u32;
        pub fn standing(object: u32) -> f32;
        pub fn particles(object: u32, what: u32, amount: f32) -> u32;
        pub fn burst_at(
            object: u32,
            x: f32,
            y: f32,
            z: f32,
            to_x: f32,
            to_y: f32,
            to_z: f32,
        ) -> u32;
        pub fn press(
            x: f32,
            y: f32,
            z: f32,
            to_x: f32,
            to_y: f32,
            to_z: f32,
            width: f32,
            depth: f32,
        );
        pub fn remove(object: u32);
        pub fn copy(object: u32) -> u32;
        /// `what` is 0 for an object of the scene, and 1 for a reusable one.
        pub fn find(name: *const u8, length: u32, from: u32, what: u32) -> u32;
        pub fn name(object: u32, out: *mut u8, most: u32) -> u32;
        pub fn ray(given: *const f32, without: u32, out: *mut f32) -> u32;
        pub fn key(key: u32, pressed: u32) -> u32;
        pub fn mouse(out: *mut f32);
        pub fn controller(out: *mut f32);
        pub fn look_speed(speed: f32);
        /// `what` is 0 to open one, 1 to close it, and 2 to ask if it is open.
        pub fn screen(what: u32, name: *const u8, length: u32) -> u32;
        pub fn follow(object: u32, distance: f32, height: f32, side: f32);
        pub fn camera(x: f32, y: f32, z: f32, at_x: f32, at_y: f32, at_z: f32);
        pub fn seen(what: u32, out: *mut f32);
        pub fn say(level: u32, text: *const u8, length: u32);
        pub fn time() -> f32;
        pub fn random() -> f32;
        pub fn restart();
        pub fn quit();
        pub fn sound(
            name: *const u8,
            length: u32,
            what: u32,
            object: u32,
            place: *const f32,
        ) -> u32;
        pub fn change_sound(sound: u32, what: u32, value: f32, seconds: f32);
        pub fn is_sounding(sound: u32) -> u32;
        pub fn set_sound(
            sound: u32,
            name: *const u8,
            length: u32,
            text: *const u8,
            text_length: u32,
            value: f32,
        );
        pub fn hit_sound(sound: u32, name: *const u8, length: u32);
        pub fn beat(sound: u32) -> f32;
        pub fn is_in_section(sound: u32, name: *const u8, length: u32) -> u32;
        pub fn change_group(name: *const u8, length: u32, volume: f32, seconds: f32);
        pub fn go_on(name: *const u8, length: u32, what: u32);
        pub fn keep(name: *const u8, length: u32, value: *const u8, value_length: u32);
        pub fn saved(what: u32, name: *const u8, length: u32) -> u32;
        pub fn remember(name: *const u8, length: u32, value: *const u8, value_length: u32);
        pub fn text(what: u32, name: *const u8, length: u32, out: *mut u8, most: u32) -> u32;
        /// 0 for something with a script, and 1 for what stays apart from others.
        pub fn join(object: u32, what: u32);
        pub fn apart(object: u32, room: f32, out: *mut f32);
        pub fn way(object: u32, x: f32, y: f32, z: f32, out: *mut f32) -> u32;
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
    /// It is only there to be copied, and never runs.
    is_model: bool,
}

/// What happens at the end of the step, when no script runs.
enum Later {
    Hurt(Object, f32, Object),
    Died(Object),
}

thread_local! {
    static SCRIPTS: RefCell<Vec<Rc<Running>>> = const { RefCell::new(Vec::new()) };
    /// Those that did not start yet.
    static NEW: RefCell<Vec<Rc<Running>>> = const { RefCell::new(Vec::new()) };
    /// All of them by their object.
    static OWN: RefCell<HashMap<u32, Vec<Rc<Running>>>> = RefCell::default();
    static ENEMIES: RefCell<HashSet<u32>> = RefCell::default();
    /// Who shot what, until that flies.
    static SHOTS: RefCell<HashMap<u32, Object>> = RefCell::default();
    /// Everything that was shot. Those don't hit each other.
    static FLYING: RefCell<HashSet<u32>> = RefCell::default();
    /// What `seek` found, and when it looks again for what it didn't.
    static SOUGHT: RefCell<HashMap<String, (Option<Object>, f32)>> = RefCell::default();
    static LATER: RefCell<Vec<Later>> = const { RefCell::new(Vec::new()) };
    static KINDS: RefCell<Vec<Option<Kind>>> = const { RefCell::new(Vec::new()) };
    /// Another game starts after this step. The other scripts still belong to this one, and would change what
    /// that game remembers.
    static LEAVES: Cell<bool> = const { Cell::new(false) };
    static TEXT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn add(object: Object, kind: Kind, given: Vec<(String, String)>) {
    let script = (kind.make)();
    for (name, value) in &given {
        script.borrow_mut().set(name, value);
    }
    let is_model = unsafe { host::is(object.0, 3) != 0 };
    let running = Rc::new(Running {
        is_model,
        object,
        kind,
        given,
        script,
        started: Cell::default(),
        gone: Cell::default(),
    });
    if !is_model {
        unsafe { host::join(object.0, 0) };
        NEW.with_borrow_mut(|new| new.push(running.clone()));
    }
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
        if later.is_empty() || LEAVES.get() {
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
                    unsafe { host::body(object.0, 3) };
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
    for script in NEW.take() {
        if !script.gone.get() && !LEAVES.get() {
            script.started.set(true);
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
        if !script.gone.get() && script.started.get() && !LEAVES.get() {
            runs(script.object);
            script.script.borrow_mut().update(script.object, dt);
        }
    }
    do_later();
}

/// A button of a screen was pressed. The names are in the text from `maximus_room`.
#[unsafe(no_mangle)]
extern "C" fn maximus_pressed() {
    let text = TEXT.with_borrow(|text| String::from_utf8_lossy(text).into_owned());
    let (screen, button) = text.split_once('\u{1}').unwrap_or_default();
    start_new();
    for script in all().iter().filter(|script| script.kind.is_game) {
        if script.started.get() && !LEAVES.get() {
            runs(script.object);
            script.script.borrow_mut().__pressed(screen, button);
        }
    }
    do_later();
}

#[unsafe(no_mangle)]
extern "C" fn maximus_broke(object: u32) {
    for script in own(Object(object)) {
        if !script.gone.get() && script.started.get() && !LEAVES.get() {
            runs(script.object);
            script.script.borrow_mut().broke(Object(object));
        }
    }
    do_later();
}

#[unsafe(no_mangle)]
extern "C" fn maximus_blast(by: u32, x: f32, y: f32, z: f32, radius: f32, damage: f32) {
    hurt_around(Object(by), vec3(x, y, z), radius, damage);
    do_later();
}

/// Something heavy flew against it.
#[unsafe(no_mangle)]
extern "C" fn maximus_hit(who: u32, damage: f32, by: u32) {
    Object(who).hurt(damage, Object(by));
    do_later();
}

#[unsafe(no_mangle)]
extern "C" fn maximus_touched(one: u32, other: u32) {
    for (me, other) in [(one, other), (other, one)] {
        for script in own(Object(me)) {
            if !script.gone.get() && script.started.get() && Object(other).exists() && !LEAVES.get()
            {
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
