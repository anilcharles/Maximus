//! What a group of the Mixer does to its sounds: filters, volume, making way for another group, a
//! compressor and a limiter. It also measures how loud they are.
//!
//! This runs on the thread of the sound device, which may never wait. So everything that it shares with
//! the editor is in numbers that both can read and write at any time.

use std::{
    f32::consts::{PI, SQRT_2},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};

use kira::{
    Frame,
    effect::{Effect, EffectBuilder},
    info::Info,
};

use crate::mixer::{Group, MOST_GROUPS, decibels, gain};

/// A group counts as heard above this, in decibels.
const HEARD: f32 = -38.0;
/// How fast the meters fall, and what others hear of a group, in decibels for each second.
const METER_FALLS: f32 = 60.0;
const KEY_FALLS: f32 = 45.0;
/// How long a change of the volume takes, in seconds.
const SMOOTH: f32 = 0.03;
/// Filters go here when they are off.
const LOWEST: f32 = 10.0;
const HIGHEST: f32 = 20_000.0;

#[derive(Default)]
pub struct Number(AtomicU32);

impl Number {
    pub fn of(value: f32) -> Self {
        Self(AtomicU32::new(value.to_bits()))
    }

    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }

    pub fn set(&self, value: f32) {
        self.0.store(value.to_bits(), Ordering::Relaxed);
    }
}

/// What the editor says about a group, and what the sound device tells it.
#[derive(Default)]
struct Slot {
    /// The number of the last track with this slot. The one before it can still fade out, or hold paused
    /// sounds, and says nothing anymore.
    newest: Number,
    volume: Number,
    /// In hertz, or 0 without one.
    low_cut: Number,
    high_cut: Number,
    /// The slot of the group that it makes way for, or -1.
    way_for: Number,
    way_by: Number,
    way_down: Number,
    way_back: Number,
    /// In decibels, or 1 without one.
    compresses: Number,
    strength: Number,
    /// As a gain, or 0 without one.
    limit: Number,
    left: Number,
    right: Number,
    /// What is heard of it by groups that make way for it.
    key: Number,
    /// Decibels that it is quieter now, to make way and by its compressor and limiter.
    way: Number,
    held: Number,
    gain: Number,
}

/// How loud a group is, in decibels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Meter {
    pub left: f32,
    pub right: f32,
    /// How much quieter it is to make way.
    pub way: f32,
    /// How much its compressor and limiter hold back.
    pub held: f32,
}

impl Meter {
    pub const SILENT: Self = Self {
        left: -90.0,
        right: -90.0,
        way: 0.0,
        held: 0.0,
    };
}

/// All groups, each in a slot that it keeps.
pub struct Board {
    slots: Vec<Slot>,
    /// Frames for each second of the sound device.
    pub rate: Number,
}

impl Default for Board {
    fn default() -> Self {
        let new = || Slot {
            // Until its first sound, for what depends on it.
            gain: Number(AtomicU32::new(1f32.to_bits())),
            ..Slot::default()
        };
        Self {
            slots: (0..MOST_GROUPS).map(|_| new()).collect(),
            rate: Number::default(),
        }
    }
}

impl Board {
    /// Tells a group what it should do. `more` is what scripts do to its volume.
    pub fn tell(&self, slot: usize, group: &Group, more: f32, way_for: Option<usize>) {
        let own = &self.slots[slot];
        own.volume.set(group.gain() * more);
        let effects = &group.effects;
        let cut = |effect: crate::mixer::Effect| if effect.on { effect.at } else { 0.0 };
        own.low_cut.set(cut(effects.low_cut));
        own.high_cut.set(cut(effects.high_cut));
        own.way_for.set(way_for.map_or(-1.0, |slot| slot as f32));
        own.way_by.set(group.make_way.by);
        own.way_down.set(group.make_way.down);
        own.way_back.set(group.make_way.back);
        let compressor = effects.compressor;
        own.compresses
            .set(if compressor.on { compressor.at } else { 1.0 });
        own.strength.set(effects.strength);
        let limiter = effects.limiter;
        own.limit
            .set(if limiter.on { gain(limiter.at) } else { 0.0 });
    }

    /// For a slot that gets another group.
    pub fn clear(&self, slot: usize) {
        let own = &self.slots[slot];
        for number in [&own.left, &own.right, &own.key, &own.way, &own.held] {
            number.set(0.0);
        }
        own.gain.set(1.0);
    }

    pub fn meter(&self, slot: usize) -> Meter {
        let own = &self.slots[slot];
        Meter {
            left: decibels(own.left.get()),
            right: decibels(own.right.get()),
            way: own.way.get(),
            held: own.held.get(),
        }
    }

    /// How much is left of a sound after this group, without filters.
    pub fn gain(&self, slot: usize) -> f32 {
        self.slots[slot].gain.get()
    }
}

/// A filter that takes away what is below or above a tone.
#[derive(Default)]
pub struct Cut {
    /// Where it is now. It glides, so that nothing clicks.
    at: f32,
    first: [f32; 2],
    second: [f32; 2],
}

impl Cut {
    /// A `goal` of 0 is none. With `is_low`, what is below goes, and else what is above.
    pub fn process(&mut self, sound: &mut [Frame], rate: f32, goal: f32, is_low: bool) {
        let off = if is_low { LOWEST } else { HIGHEST };
        let goal = if goal > 0.0 { goal } else { off };
        if self.at == 0.0 {
            self.at = goal;
        }
        let passed = sound.len() as f32 / rate;
        self.at *= (goal / self.at).powf(1.0 - (-passed / SMOOTH).exp());
        if (self.at / goal - 1.0).abs() < 1e-3 {
            self.at = goal;
        }
        if self.at == off {
            (self.first, self.second) = ([0.0; 2], [0.0; 2]);
            return;
        }
        // A state variable filter, which stays calm while it changes.
        let g = (PI * (self.at / rate).min(0.45)).tan();
        let a = 1.0 / (1.0 + g * (g + SQRT_2));
        for frame in sound {
            for (side, value) in [&mut frame.left, &mut frame.right].into_iter().enumerate() {
                let (one, two) = (&mut self.first[side], &mut self.second[side]);
                let rest = *value - *two;
                let band = a * *one + a * g * rest;
                let low = *two + g * band;
                *one = 2.0 * band - *one;
                *two = 2.0 * low - *two;
                *value = if is_low {
                    *value - SQRT_2 * band - low
                } else {
                    low
                };
            }
        }
        // Numbers close to zero take much longer to work with.
        for value in self.first.iter_mut().chain(&mut self.second) {
            if !value.is_finite() || value.abs() < 1e-15 {
                *value = 0.0;
            }
        }
    }
}

pub struct Bus {
    board: Arc<Board>,
    slot: usize,
    number: f32,
    low_cut: Cut,
    high_cut: Cut,
    volume: Option<f32>,
    /// What was done to the last frame, without compressor and limiter.
    gain: f32,
    way: f32,
    /// How loud the compressor thinks it is, and what the limiter leaves.
    loud: f32,
    limited: f32,
    left: f32,
    right: f32,
    key: f32,
}

impl Bus {
    pub fn new(board: Arc<Board>, slot: usize) -> Self {
        let number = board.slots[slot].newest.get() + 1.0;
        board.slots[slot].newest.set(number);
        Self {
            board,
            slot,
            number,
            low_cut: Cut::default(),
            high_cut: Cut::default(),
            volume: None,
            gain: 1.0,
            way: 0.0,
            loud: 0.0,
            limited: 1.0,
            left: 0.0,
            right: 0.0,
            key: 0.0,
        }
    }
}

impl EffectBuilder for Bus {
    type Handle = ();

    fn build(self) -> (Box<dyn Effect>, ()) {
        (Box::new(self), ())
    }
}

/// How much of the way to a goal is left after some time.
fn rest(passed: f32, time: f32) -> f32 {
    (-passed / time.max(1e-3)).exp()
}

impl Effect for Bus {
    fn init(&mut self, rate: u32, _: usize) {
        self.board.rate.set(rate as f32);
    }

    fn on_change_sample_rate(&mut self, rate: u32) {
        self.board.rate.set(rate as f32);
    }

    fn process(&mut self, sound: &mut [Frame], dt: f64, _: &Info) {
        if sound.is_empty() {
            return;
        }
        let own = &self.board.slots[self.slot];
        let step = dt as f32;
        let passed = step * sound.len() as f32;
        for frame in sound.iter_mut() {
            if !frame.left.is_finite() || !frame.right.is_finite() {
                *frame = Frame::ZERO;
            }
        }
        let rate = 1.0 / step;
        self.low_cut.process(sound, rate, own.low_cut.get(), true);
        self.high_cut
            .process(sound, rate, own.high_cut.get(), false);

        let other = self.board.slots.get(own.way_for.get() as usize);
        let other = other.filter(|_| own.way_for.get() >= 0.0);
        let is_heard = other.is_some_and(|other| decibels(other.key.get()) > HEARD);
        let (goal, time) = match (is_heard, other) {
            (true, _) => (own.way_by.get(), own.way_down.get()),
            (false, Some(_)) => (0.0, own.way_back.get()),
            (false, None) => (0.0, 0.2),
        };
        // After this time, a tenth of the way is left.
        self.way = goal + (self.way - goal) * rest(passed, time / 2.3);
        if self.way < 0.01 {
            self.way = 0.0;
        }
        let wanted = own.volume.get();
        let volume = self.volume.unwrap_or(wanted);
        let volume = wanted + (volume - wanted) * rest(passed, SMOOTH);
        let before = match self.volume.replace(volume) {
            Some(_) => self.gain,
            None => volume,
        };
        self.gain = volume * gain(-self.way);

        let compresses = own.compresses.get();
        let keeps = 1.0 - 1.0 / own.strength.get().max(1.0);
        let limit = own.limit.get();
        let (rises, falls) = (rest(step, 0.005), rest(step, 0.15));
        let back = rest(step, 0.1);
        let (mut left, mut right, mut least) = (0f32, 0f32, 1f32);
        let count = sound.len() as f32;
        for (index, frame) in sound.iter_mut().enumerate() {
            let mut change = 1.0;
            if compresses <= 0.0 {
                let now = frame.left.abs().max(frame.right.abs());
                let slows = if now > self.loud { rises } else { falls };
                self.loud = now + (self.loud - now) * slows;
                let over = decibels(self.loud) - compresses;
                if over > 0.0 {
                    change = gain(-over * keeps);
                }
            }
            let part = (index as f32 + 1.0) / count;
            let moved = before + (self.gain - before) * part;
            let mut all = moved * change;
            if limit > 0.0 {
                let peak = frame.left.abs().max(frame.right.abs()) * all;
                let fits = if peak > limit { limit / peak } else { 1.0 };
                self.limited = fits.min(1.0 + (self.limited - 1.0) * back);
                all *= self.limited;
                change *= self.limited;
            }
            *frame *= all;
            left = left.max(frame.left.abs());
            right = right.max(frame.right.abs());
            least = least.min(change);
        }
        // In silence it would come close to zero and stay there, as in `Cut`.
        if self.loud < 1e-15 {
            self.loud = 0.0;
        }
        let falls = gain(-METER_FALLS * passed);
        self.left = left.max(self.left * falls);
        self.right = right.max(self.right * falls);
        self.key = left.max(right).max(self.key * gain(-KEY_FALLS * passed));
        if self.number != own.newest.get() {
            return;
        }
        own.left.set(self.left);
        own.right.set(self.right);
        own.key.set(self.key);
        own.way.set(self.way);
        own.held.set(-decibels(least));
        own.gain.set(self.gain * least);
    }
}

/// Measures how loud a single sound is.
pub struct Ear {
    pub loud: Arc<Number>,
    pub known: f32,
}

impl EffectBuilder for Ear {
    type Handle = ();

    fn build(self) -> (Box<dyn Effect>, ()) {
        (Box::new(self), ())
    }
}

impl Effect for Ear {
    fn process(&mut self, sound: &mut [Frame], dt: f64, _: &Info) {
        let passed = dt as f32 * sound.len() as f32;
        let peak = |most: f32, frame: &Frame| most.max(frame.left.abs()).max(frame.right.abs());
        let peak = sound.iter().fold(0.0, peak);
        self.known = peak.max(self.known * gain(-METER_FALLS * passed));
        self.loud.set(self.known);
    }
}

#[cfg(test)]
mod tests {
    use kira::info::MockInfoBuilder;

    use super::*;
    use crate::mixer::Mixer;

    const RATE: f32 = 48_000.0;

    struct Desk {
        board: Arc<Board>,
        buses: Vec<Bus>,
        mixer: Mixer,
    }

    impl Desk {
        /// The Master and Music, which comes after it here. Both are as loud as what they get.
        fn new() -> Self {
            let board = Arc::<Board>::default();
            let mut mixer = Mixer::starter();
            mixer.groups[0].effects.limiter.on = false;
            Self {
                buses: (0..2).map(|slot| Bus::new(board.clone(), slot)).collect(),
                board,
                mixer,
            }
        }

        fn group(&mut self) -> &mut Group {
            &mut self.mixer.groups[1]
        }

        /// What comes out of a group after a second of a tone: the loudest in the last tenth.
        fn play(&mut self, slot: usize, tone: f32, loud: f32, seconds: f32) -> f32 {
            for (slot, group) in self.mixer.groups.iter().enumerate() {
                let way = group.make_way.group.map(|id| id as usize);
                self.board.tell(slot, group, 1.0, way);
            }
            let info = MockInfoBuilder::new().build();
            let blocks = (seconds * RATE / 480.0) as usize;
            let mut most = 0f32;
            for block in 0..blocks {
                let mut sound: Vec<_> = (0..480)
                    .map(|index| {
                        let time = (block * 480 + index) as f32 / RATE;
                        let value = (time * tone * std::f32::consts::TAU).sin() * loud;
                        Frame::new(value, value)
                    })
                    .collect();
                self.buses[slot].process(&mut sound, 1.0 / f64::from(RATE), &info);
                if block + 10 >= blocks {
                    most = sound
                        .iter()
                        .fold(most, |most, frame| most.max(frame.left.abs()));
                }
            }
            most
        }
    }

    fn is_near(value: f32, wanted: f32) {
        assert!(
            (value - wanted).abs() < 0.03 * wanted.max(0.1),
            "{value} {wanted}"
        );
    }

    #[test]
    fn a_group_without_settings_changes_nothing() {
        let mut desk = Desk::new();
        is_near(desk.play(1, 440.0, 0.5, 1.0), 0.5);
        desk.group().volume = -6.0;
        is_near(desk.play(1, 440.0, 0.5, 1.0), 0.5 * gain(-6.0));
        desk.group().volume = crate::mixer::VOLUME[0];
        assert!(desk.play(1, 440.0, 0.5, 1.0) < 1e-4);
        // The meter has fallen too.
        assert!(desk.board.meter(1).left < -50.0);
    }

    #[test]
    fn cuts_take_away_one_side_and_leave_the_other() {
        let mut desk = Desk::new();
        desk.group().effects.low_cut = crate::mixer::Effect {
            on: true,
            at: 500.0,
        };
        assert!(desk.play(1, 60.0, 0.5, 1.0) < 0.02);
        is_near(desk.play(1, 6000.0, 0.5, 1.0), 0.5);
        let effects = &mut desk.group().effects;
        effects.low_cut.on = false;
        effects.high_cut = crate::mixer::Effect {
            on: true,
            at: 500.0,
        };
        assert!(desk.play(1, 6000.0, 0.5, 1.0) < 0.02);
        is_near(desk.play(1, 60.0, 0.5, 1.0), 0.5);
    }

    #[test]
    fn a_compressor_and_a_limiter_hold_back_what_is_loud() {
        let mut desk = Desk::new();
        desk.group().effects.compressor = crate::mixer::Effect {
            on: true,
            at: -20.0,
        };
        // 20 decibels too much, of which 5 are left.
        let loud = decibels(desk.play(1, 440.0, 1.0, 1.0));
        assert!((-16.5..-13.5).contains(&loud), "{loud}");
        assert!(desk.board.meter(1).held > 13.0);
        // What is quiet stays so.
        is_near(desk.play(1, 440.0, 0.05, 1.5), 0.05);
        // Silence is exactly that after a while.
        desk.play(1, 440.0, 0.0, 6.0);
        assert_eq!(desk.buses[1].loud, 0.0);
        let effects = &mut desk.group().effects;
        effects.compressor.on = false;
        effects.limiter = crate::mixer::Effect { on: true, at: -6.0 };
        let loud = desk.play(1, 440.0, 2.0, 1.0);
        assert!(loud <= gain(-6.0) + 1e-4 && loud > gain(-7.0), "{loud}");
    }

    #[test]
    fn only_the_newest_track_of_a_group_tells_how_loud_it_is() {
        let mut desk = Desk::new();
        desk.play(1, 440.0, 0.5, 0.5);
        let old = std::mem::replace(&mut desk.buses[1], Bus::new(desk.board.clone(), 1));
        desk.buses.push(old);
        desk.play(1, 440.0, 0.5, 0.5);
        let before = desk.board.meter(1).left;
        let mut silence = vec![Frame::ZERO; 48_000];
        let info = MockInfoBuilder::new().build();
        desk.buses[2].process(&mut silence, 1.0 / f64::from(RATE), &info);
        assert_eq!(desk.board.meter(1).left, before);
    }

    #[test]
    fn a_group_makes_way_while_another_is_heard() {
        let mut desk = Desk::new();
        // Any other slot can be the one that is heard.
        desk.mixer.groups[2].make_way.group = Some(1);
        desk.buses.push(Bus::new(desk.board.clone(), 2));
        is_near(desk.play(2, 440.0, 0.5, 0.5), 0.5);
        desk.play(1, 440.0, 0.5, 0.2);
        is_near(desk.play(2, 440.0, 0.5, 1.0), 0.5 * gain(-9.0));
        assert!((desk.board.meter(2).way - 9.0).abs() < 0.1);
        // It comes back once the other is over.
        desk.play(1, 440.0, 0.0, 1.5);
        let soon = desk.play(2, 440.0, 0.5, 0.2);
        let later = desk.play(2, 440.0, 0.5, 2.5);
        assert!(soon < 0.4, "{soon}");
        is_near(later, 0.5);
    }

    #[test]
    fn a_broken_number_does_not_stay() {
        let mut desk = Desk::new();
        desk.group().effects.low_cut.on = true;
        desk.play(1, 440.0, f32::NAN, 0.1);
        is_near(desk.play(1, 440.0, 0.5, 1.0), 0.5);
    }
}
