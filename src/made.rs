//! Sounds that are computed while they play, instead of coming from a file: synths and music. What both
//! have is here: volume, pitch, pauses, and taking over changes while they are heard.
//!
//! All of it runs on the thread of the sound device, which may never wait or ask for memory. So the
//! editor says what it wants in numbers that both can read and write at any time, and puts larger
//! changes in a place from which the sound takes them when nobody else is there.

use std::{
    convert::Infallible,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

use kira::{
    Decibels, Frame, Panning, PlaybackRate, Tween,
    info::Info,
    sound::{PlaybackState, Region, Sound, SoundData},
};

use crate::bus::Number;

/// How many frames are computed at once.
pub const BLOCK: usize = 128;
/// Where a sound starts that was heard before, in seconds. What was hit until then doesn't count for it.
pub const AGAIN: f32 = 1e-6;
/// How long a change of the volume takes, in seconds.
const SMOOTH: f32 = 0.03;

/// What computes a sound.
pub trait Engine: Send + 'static {
    /// Puts the next frames into `out`, at most `BLOCK` of them. With a lower rate than that of the sound device,
    /// everything is higher and faster.
    fn render(&mut self, out: &mut [Frame], rate: f32);
    /// Nothing will be heard of it any more.
    fn is_over(&self) -> bool;
    /// Goes on where the one before it was.
    fn take_over(&mut self, old: &mut Self);
}

const PLAYS: u32 = 0;
const PAUSED: u32 = 1;
const STOPPED: u32 = 2;

struct Shared<E> {
    volume: Number,
    pitch: Number,
    side: Number,
    wanted: AtomicU32,
    is_over: AtomicBool,
    /// In seconds.
    time: Number,
    /// What it should go on with. Afterwards, what it had before is here, so that the editor throws it away.
    next: Mutex<Option<(Box<E>, bool)>>,
}

/// A sound that isn't played yet.
pub struct Made<E> {
    engine: Box<E>,
    shared: Arc<Shared<E>>,
}

impl<E: Engine> Made<E> {
    /// `time` is how long it played before.
    pub fn new(engine: Box<E>, time: f32, volume: f32, pitch: f32, side: f32) -> Self {
        let number = |value: f32| {
            let number = Number::default();
            number.set(value);
            number
        };
        let shared = Shared {
            volume: number(volume),
            pitch: number(pitch),
            side: number(side),
            wanted: AtomicU32::new(PLAYS),
            is_over: AtomicBool::new(false),
            time: number(time),
            next: Mutex::new(None),
        };
        Self {
            engine,
            shared: Arc::new(shared),
        }
    }
}

impl<E: Engine> SoundData for Made<E> {
    type Error = Infallible;
    type Handle = MadeHandle<E>;

    fn into_sound(self) -> Result<(Box<dyn Sound>, MadeHandle<E>), Infallible> {
        let handle = MadeHandle(self.shared.clone());
        let volume = self.shared.volume.get();
        let sound = MadeSound {
            engine: self.engine,
            volume,
            side: self.shared.side.get(),
            pitch: self.shared.pitch.get(),
            shared: self.shared,
            is_over: false,
        };
        Ok((Box::new(sound), handle))
    }
}

/// Changes a sound that plays. It has the same words as the handles of Kira.
pub struct MadeHandle<E>(Arc<Shared<E>>);

impl<E: Engine> MadeHandle<E> {
    pub fn stop(&mut self, _: Tween) {
        self.0.wanted.store(STOPPED, Ordering::Relaxed);
    }

    pub fn pause(&mut self, _: Tween) {
        self.want(PAUSED);
    }

    pub fn resume(&mut self, _: Tween) {
        self.want(PLAYS);
    }

    fn want(&self, state: u32) {
        let wanted = &self.0.wanted;
        // What was stopped stays so.
        if wanted.load(Ordering::Relaxed) != STOPPED {
            wanted.store(state, Ordering::Relaxed);
        }
    }

    pub fn set_volume(&mut self, volume: Decibels, _: Tween) {
        self.0.volume.set(volume.as_amplitude());
    }

    pub fn set_playback_rate(&mut self, rate: PlaybackRate, _: Tween) {
        self.0.pitch.set(rate.0 as f32);
    }

    pub fn set_panning(&mut self, side: Panning, _: Tween) {
        self.0.side.set(side.0);
    }

    /// It says itself when it repeats.
    pub fn set_loop_region(&mut self, _: Option<Region>) {}

    pub fn state(&self) -> PlaybackState {
        match self.0.is_over.load(Ordering::Relaxed) {
            true => PlaybackState::Stopped,
            false => PlaybackState::Playing,
        }
    }

    pub fn position(&self) -> f64 {
        self.0.time.get().into()
    }

    /// Puts another engine in the place of the one that plays. It goes on where that is.
    pub fn change(&self, engine: Box<E>) {
        // The sound never holds this for longer than it takes to swap two pointers.
        let mut next = self
            .0
            .next
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        *next = Some((engine, true));
    }
}

struct MadeSound<E> {
    engine: Box<E>,
    shared: Arc<Shared<E>>,
    /// As it is now, on its way to what is wanted.
    volume: f32,
    side: f32,
    pitch: f32,
    is_over: bool,
}

impl<E: Engine> MadeSound<E> {
    fn take_change(&mut self) {
        // While the editor is there, the next block tries again.
        let Ok(mut next) = self.shared.next.try_lock() else {
            return;
        };
        if let Some((engine, is_new)) = &mut *next
            && std::mem::take(is_new)
        {
            engine.take_over(&mut self.engine);
            std::mem::swap(engine, &mut self.engine);
        }
    }
}

impl<E: Engine> Sound for MadeSound<E> {
    fn process(&mut self, out: &mut [Frame], dt: f64, _: &Info) {
        self.take_change();
        let rate = (1.0 / dt) as f32;
        for out in out.chunks_mut(BLOCK) {
            let wanted = self.shared.wanted.load(Ordering::Relaxed);
            let plays = wanted == PLAYS;
            if self.is_over || !plays && self.volume < 1e-4 {
                out.fill(Frame::ZERO);
                self.is_over |= wanted == STOPPED;
                self.volume = if self.is_over { self.volume } else { 0.0 };
                continue;
            }
            let passed = out.len() as f32 / rate;
            let way = 1.0 - (-passed * 3.0 / SMOOTH).exp();
            let goal = if plays { self.shared.volume.get() } else { 0.0 };
            let goals = [goal, self.shared.side.get(), self.shared.pitch.get()];
            let before = [self.volume, self.side];
            for (own, goal) in [&mut self.volume, &mut self.side, &mut self.pitch]
                .into_iter()
                .zip(goals)
            {
                *own += (goal - *own) * way;
            }
            self.engine.render(out, rate / self.pitch.max(0.01));
            let count = out.len() as f32;
            for (index, frame) in out.iter_mut().enumerate() {
                let way = index as f32 / count;
                let [volume, side] = [
                    before[0] + (self.volume - before[0]) * way,
                    before[1] + (self.side - before[1]) * way,
                ];
                *frame = (*frame * volume).panned(Panning(side));
            }
            let time = &self.shared.time;
            time.set(time.get() + passed * self.pitch);
            self.is_over = self.engine.is_over();
        }
        if self.is_over {
            self.shared.is_over.store(true, Ordering::Relaxed);
        }
    }

    fn finished(&self) -> bool {
        self.is_over
    }
}
