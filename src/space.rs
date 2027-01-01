//! Puts a sound where it is: how it comes straight to each ear, and how it comes back from walls.
//!
//! This runs on the thread of the sound device, which may never wait. So what the editor says is in numbers
//! that both can read and write at any time.

use std::sync::Arc;

use glam::Vec3;
use kira::{
    Frame,
    effect::{Effect, EffectBuilder},
    info::Info,
};

use crate::{
    bus::{Cut, Number},
    hearing::ONE_EAR,
    sound_walls::{FRAMES, SECONDS, Spot},
    steam_audio::{Binaural, Head, Reflected, Stand},
};

/// How many frames the sound device wants at once.
const SHORT: usize = 128;
/// How long a change takes, in seconds.
const SMOOTH: f32 = 0.015;

/// Where a sound is, for its effect.
#[derive(Default)]
pub struct Way {
    /// To the right, up and back.
    pub side: [Number; 3],
    /// How much that matters, from 0 to 1.
    pub sided: Number,
    /// What is left of it on the straight way.
    pub reach: Number,
    /// The highest tone that is left there, in hertz.
    pub clear_to: Number,
    /// How loud it comes back from walls.
    pub reflected: Number,
}

/// Which way the ears are turned.
#[derive(Default)]
pub struct Ears([Number; 9]);

impl Ears {
    pub fn set(&self, stand: &Stand) {
        let numbers = [stand.right, stand.up, stand.ahead].into_iter().flatten();
        for (own, number) in self.0.iter().zip(numbers) {
            own.set(number);
        }
    }

    fn get(&self) -> Stand {
        let side = |first: usize| [0, 1, 2].map(|index| self.0[first + index].get());
        Stand {
            right: side(0),
            up: side(3),
            ahead: side(6),
            place: [0.0; 3],
        }
    }
}

/// Collects frames until there are enough for something that takes a whole block.
struct Blocks {
    new: Vec<Frame>,
    done: Vec<Frame>,
    at: usize,
}

impl Blocks {
    /// With different starts, several don't have all their work at the same moment.
    fn new(length: usize, start: usize) -> Self {
        Self {
            new: vec![Frame::ZERO; length],
            done: vec![Frame::ZERO; length],
            at: start % length,
        }
    }

    /// Changes the frames. They come out one block later.
    fn run(&mut self, frames: &mut [Frame], mut change: impl FnMut(&mut [Frame])) {
        for frame in frames {
            self.new[self.at] = *frame;
            *frame = self.done[self.at];
            self.at += 1;
            if self.at == self.new.len() {
                self.at = 0;
                std::mem::swap(&mut self.new, &mut self.done);
                change(&mut self.done);
            }
        }
    }
}

/// What lets a sound come back from walls.
pub struct Back {
    pub spot: Arc<Spot>,
    /// Until that is known.
    pub common: Arc<Spot>,
    pub effect: Reflected,
    /// Also to come from all around.
    pub binaural: bool,
    pub number: u64,
}

struct Wet {
    back: Back,
    blocks: Blocks,
    frames: Vec<Frame>,
}

pub struct Space {
    way: Arc<Way>,
    ears: Arc<Ears>,
    binaural: Option<(Binaural, Blocks)>,
    wet: Option<Wet>,
    dull: Cut,
    /// As it is heard now.
    now: Option<Now>,
}

/// What glides to what `Way` says, so that nothing clicks.
#[derive(Clone, Copy)]
struct Now {
    reach: f32,
    side: f32,
    reflected: f32,
}

impl Space {
    /// `head` is for a sound that comes from all around, and `back` for one that comes back from walls.
    pub fn new(
        way: Arc<Way>,
        ears: Arc<Ears>,
        head: Option<Arc<Head>>,
        back: Option<Back>,
    ) -> Result<Self, String> {
        let binaural =
            head.map(|head| Binaural::new(head).map(|effect| (effect, Blocks::new(SHORT, 0))));
        let wet = back.map(|back| {
            let start = back.number as usize * SHORT;
            Wet {
                back,
                blocks: Blocks::new(FRAMES, start),
                frames: vec![Frame::ZERO; SHORT],
            }
        });
        Ok(Self {
            way,
            ears,
            binaural: binaural.transpose()?,
            wet,
            dull: Cut::default(),
            now: None,
        })
    }

    /// The blocks that `Head`s have to be made for: of the straight way, and of what comes back.
    pub const LENGTHS: [usize; 2] = [SHORT, FRAMES];
}

impl EffectBuilder for Space {
    type Handle = ();

    fn build(self) -> (Box<dyn Effect>, ()) {
        (Box::new(self), ())
    }
}

impl Effect for Space {
    fn process(&mut self, sound: &mut [Frame], dt: f64, _: &Info) {
        for part in sound.chunks_mut(SHORT) {
            self.change(part, dt as f32);
        }
    }
}

impl Space {
    fn change(&mut self, sound: &mut [Frame], step: f32) {
        let way = &self.way;
        let side = Vec3::from_array([0, 1, 2].map(|axis| way.side[axis].get()));
        let sided = way.sided.get();
        let goal = Now {
            reach: way.reach.get(),
            side: side.x * sided * ONE_EAR,
            reflected: way.reflected.get(),
        };
        let mut now = self.now.unwrap_or(goal);
        let part = 1.0 - (-step / SMOOTH).exp();
        let count = sound.len();
        if let Some(wet) = &mut self.wet {
            let frames = &mut wet.frames[..count];
            frames.copy_from_slice(sound);
            let back = &mut wet.back;
            let ears = self.ears.get();
            wet.blocks.run(frames, |block| {
                let source = back.spot.source().or_else(|| back.common.source());
                (back.effect).apply(block, source, &ears, back.binaural);
            });
        }
        (self.dull).process(sound, 1.0 / step, way.clear_to.get(), false);
        for frame in sound.iter_mut() {
            now.reach += (goal.reach - now.reach) * part;
            now.side += (goal.side - now.side) * part;
            *frame *= now.reach;
            if self.binaural.is_none() {
                // As loud in both ears together, and never louder than the file.
                let most = (1.0 + now.side.abs()).sqrt();
                frame.left *= (1.0 - now.side).sqrt() / most;
                frame.right *= (1.0 + now.side).sqrt() / most;
            }
        }
        if let Some((effect, blocks)) = &mut self.binaural {
            let way = side.try_normalize().unwrap_or(Vec3::NEG_Z);
            blocks.run(sound, |block| effect.apply(block, way, sided));
        }
        if let Some(wet) = &self.wet {
            for (frame, back) in sound.iter_mut().zip(&wet.frames) {
                now.reflected += (goal.reflected - now.reflected) * part;
                *frame += *back * now.reflected;
            }
        }
        for (now, goal) in [
            (&mut now.reach, goal.reach),
            (&mut now.side, goal.side),
            (&mut now.reflected, goal.reflected),
        ] {
            // It would never get there, and numbers close to zero take much longer to work with.
            if (*now - goal).abs() < 1e-6 {
                *now = goal;
            }
        }
        self.now = Some(now);
    }
}

/// Lets many sounds come back together, as if all were where the ear is.
pub struct Together {
    effect: Reflected,
    spot: Arc<Spot>,
    ears: Arc<Ears>,
    blocks: Blocks,
    /// For how many seconds nothing came.
    silent: f32,
}

impl Together {
    pub fn new(effect: Reflected, spot: Arc<Spot>, ears: Arc<Ears>) -> Self {
        Self {
            effect,
            spot,
            ears,
            blocks: Blocks::new(FRAMES, 0),
            silent: 0.0,
        }
    }
}

impl EffectBuilder for Together {
    type Handle = ();

    fn build(self) -> (Box<dyn Effect>, ()) {
        (Box::new(self), ())
    }
}

impl Effect for Together {
    fn process(&mut self, sound: &mut [Frame], dt: f64, _: &Info) {
        // It is there for as long as Maximus, and mostly has nothing to do.
        let is_silent = sound.iter().all(|frame| *frame == Frame::ZERO);
        self.silent = match is_silent {
            true => self.silent + dt as f32 * sound.len() as f32,
            false => 0.0,
        };
        if self.silent > SECONDS + 0.1 {
            return;
        }
        let ears = self.ears.get();
        let (effect, spot) = (&mut self.effect, &self.spot);
        self.blocks.run(sound, |block| {
            effect.apply(block, spot.source(), &ears, false);
        });
    }
}

#[cfg(test)]
mod tests {
    use kira::info::MockInfoBuilder;

    use super::*;

    #[test]
    fn what_is_out_of_reach_gets_silent_without_tiny_numbers() {
        let way = Arc::<Way>::default();
        way.reach.set(1.0);
        let mut space = Space::new(way.clone(), Arc::default(), None, None).unwrap();
        let info = MockInfoBuilder::new().build();
        let mut play = || {
            let mut sound = vec![Frame::from_mono(0.5); 48_000];
            space.process(&mut sound, 1.0 / 48_000.0, &info);
            sound
        };
        assert!((play()[47_999].left - 0.5).abs() < 1e-3);
        way.reach.set(0.0);
        let sound = play();
        assert!(sound[0].left > 0.4 && sound[47_999] == Frame::ZERO);
    }
}
