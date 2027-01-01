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

/// A part of the way from one number to another. It arrives, because a number that only ever gets closer to 0 ends
/// up as one that takes much longer to compute with.
pub fn toward(from: f32, goal: f32, way: f32) -> f32 {
    let new = from + (goal - from) * way;
    match (new - goal).abs() <= 1e-5 * goal.abs().max(0.01) {
        true => goal,
        false => new,
    }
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
        let shared = Shared {
            volume: Number::of(volume),
            pitch: Number::of(pitch),
            side: Number::of(side),
            wanted: AtomicU32::new(PLAYS),
            is_over: AtomicBool::new(false),
            time: Number::of(time),
            next: Mutex::new(None),
        };
        // On a Mac, a lock asks for its memory when it is used first, and that is not for the sound to do.
        drop(shared.next.lock());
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
            time: self.shared.time.get().into(),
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
    /// How long it played, in seconds. After some hours, adding up in an `f32` would be too slow.
    time: f64,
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
                *own = toward(*own, goal, way);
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
            self.time += f64::from(passed * self.pitch);
            self.shared.time.set(self.time as f32);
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

#[cfg(test)]
mod tests {
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        cell::Cell,
        collections::HashMap,
    };

    use kira::info::MockInfoBuilder;

    use super::*;
    use crate::{
        cues::{Cue, CueKind, OUTPUT, Values, word},
        music::{self, Music},
        music_player::MusicEngine,
        synth::{SynthKind, hit_word},
        synth_player::{Clip, Clips, Plan},
    };

    thread_local! {
        /// How often this thread asked for memory or gave some back.
        static ASKED: Cell<usize> = const { Cell::new(0) };
    }

    /// Counts, so that tests can see what would make the sound stop for a moment.
    struct Counting;

    #[global_allocator]
    static COUNTING: Counting = Counting;

    fn count() {
        let _ = ASKED.try_with(|asked| asked.set(asked.get() + 1));
    }

    // SAFETY: The system does all of it.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            count();
            unsafe { System.alloc(layout) }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            count();
            unsafe { System.alloc_zeroed(layout) }
        }

        unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            count();
            unsafe { System.realloc(at, layout, size) }
        }

        unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
            count();
            unsafe { System.dealloc(at, layout) }
        }
    }

    const STEP: f64 = 1.0 / 48_000.0;

    /// Plays some blocks, and says how loud it got. Asking for memory is an error.
    fn play(sound: &mut dyn Sound, blocks: usize) -> f32 {
        let info = MockInfoBuilder::new().build();
        let mut most = 0f32;
        let before = ASKED.get();
        for _ in 0..blocks {
            let mut out = [Frame::ZERO; BLOCK];
            sound.process(&mut out, STEP, &info);
            most = out
                .iter()
                .fold(most, |most, frame| most.max(frame.left.abs()));
        }
        assert_eq!(ASKED.get(), before, "the sound asked for memory");
        most
    }

    fn clips() -> Clips {
        let frames = vec![Frame::from_mono(0.5); 30_000].into();
        HashMap::from([(
            7,
            Clip {
                frames,
                rate: 44_100,
            },
        )])
    }

    #[test]
    fn a_synth_asks_for_no_memory_while_it_plays() {
        let mut cue = Cue::new_synth();
        let trigger = SynthKind::Trigger {
            name: "Bang".into(),
        };
        let mut add = |kind| cue.add(CueKind::Synth(kind), [0.0; 2]).unwrap();
        let trigger = add(trigger);
        // All kinds, each with all that fits, one after the other.
        let mut last = add(SynthKind::Noise);
        for kind in SynthKind::all() {
            let sound = match kind {
                SynthKind::Sound { .. } => SynthKind::Sound {
                    sound: Some(7),
                    repeats: true,
                },
                kind => kind,
            };
            let node = cue.add(CueKind::Synth(sound), [0.0; 2]).unwrap();
            for input in 0..cue.node(node).unwrap().inputs.len() {
                if cue.connect(node, input, Some(last)).is_err() {
                    let _ = cue.connect(node, input, Some(trigger));
                }
            }
            let mix = cue.add(CueKind::Synth(SynthKind::Mix), [0.0; 2]).unwrap();
            cue.connect(mix, 0, Some(last)).unwrap();
            cue.connect(mix, 1, Some(node)).unwrap();
            last = mix;
        }
        cue.connect(OUTPUT, 0, Some(last)).unwrap();
        cue.check().unwrap();
        let mut values = Values::new();
        let new = || Plan::new(&cue, &values, &clips(), 48_000.0, 1, 0.0);
        let (plan, engine) = new();
        let (_, other) = new();
        let (mut sound, mut handle) = Made::new(engine, 0.0, 1.0, 1.0, 0.0).into_sound().unwrap();
        assert!(play(&mut *sound, 200) > 0.0);
        handle.change(other);
        music::hit(&mut values, hit_word("bang"));
        plan.tell(&cue, &values);
        assert!(play(&mut *sound, 200) > 0.0);
        handle.pause(Tween::default());
        play(&mut *sound, 100);
        assert_eq!(play(&mut *sound, 10), 0.0);
        handle.stop(Tween::default());
        play(&mut *sound, 10);
        assert!(sound.finished() && handle.state() == PlaybackState::Stopped);
    }

    #[test]
    fn music_asks_for_no_memory_while_it_plays() {
        let mut music = Music {
            tempo: 400.0,
            ..Music::default()
        };
        music.sections[0].bars = 1;
        let second = music.add_section().unwrap();
        music.sections[1].name = "Second".into();
        let (first, layer) = (music.sections[0].id, music.layers[0].id);
        music.put(first, layer, Some(7));
        music.put(second, layer, Some(7));
        music.add_hit("Boom", 7).unwrap();
        music.check().unwrap();
        let mut values = Values::new();
        let new = |values: &Values| MusicEngine::new(&music, values, &clips(), 0.0, None);
        let (live, engine) = new(&values);
        let (next, other) = new(&values);
        let (mut sound, handle) = Made::new(engine, 0.0, 1.0, 1.0, 0.0).into_sound().unwrap();
        assert!(play(&mut *sound, 300) > 0.0);
        music::go_to(&mut values, word("second"));
        music::hit(&mut values, hit_word("Boom"));
        live.tell(&music, &values);
        assert!(play(&mut *sound, 300) > 0.0);
        assert_eq!(live.place().section, second);
        handle.change(other);
        next.tell(&music, &values);
        assert!(play(&mut *sound, 300) > 0.0);
        assert_eq!(next.place().section, second);
    }

    #[test]
    fn the_time_is_right_after_hours() {
        let (_, engine) = Plan::new(
            &Cue::first_synth(),
            &Values::new(),
            &Clips::new(),
            48_000.0,
            1,
            0.0,
        );
        let start = 100_000.0;
        let (mut sound, handle) = Made::new(engine, start, 1.0, 1.0, 0.0)
            .into_sound()
            .unwrap();
        play(&mut *sound, 375);
        assert_eq!(handle.position(), f64::from(start) + 1.0);
    }
}
