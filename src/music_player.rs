//! Plays music: keeps the beat, puts the loops of all layers together, and goes from one section to
//! another at the right moment. made.rs plays it.

use std::sync::{
    Arc,
    atomic::{Ordering, fence},
};

use kira::Frame;

use crate::{
    bus::Number,
    cues::{Value, Values, word},
    made::{BLOCK, Engine, toward},
    music::{MOST_HITS, MOST_LAYERS, Music, Starts, Then, asked, bars_of},
    synth::hit_word,
    synth_player::{Clip, Clips, heard_at, held_back},
};

/// How many sections can still be heard after they were left.
const LEAVING: usize = 4;
/// How often a short hit is heard at the same time.
const AT_ONCE: usize = 4;
/// How long a layer takes to get louder or softer, in seconds.
const SWELLS: f32 = 0.12;
/// The shortest fade, in seconds. Without one, it would click.
const CLICKS: f64 = 0.008;

/// What the editor tells music that plays, and sees of it.
#[derive(Default)]
pub struct MusicLive {
    levels: Vec<Number>,
    /// How often each short hit was asked for, and a section.
    hits: Vec<Number>,
    asked: Number,
    wanted: Number,
    beat: Number,
    section: Number,
    /// The beat with which the section started, and how many bars were before it.
    start: Number,
    bars: Number,
    next: Number,
    next_at: Number,
    /// When each short hit that waits will be heard, or less than 0.
    waits: Vec<Number>,
}

/// Where music is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    /// In beats since it started.
    pub beat: f32,
    pub section: u32,
    /// The beat with which the section started. It starts again when it repeats.
    pub start: f32,
    /// How many bars were before the section.
    pub bars: u32,
    /// The section that comes next, and with which beat.
    pub next: Option<(u32, f32)>,
}

impl MusicLive {
    pub fn place(&self) -> Place {
        let next = self.next.get() as u32;
        Place {
            beat: self.beat.get(),
            section: self.section.get() as u32,
            start: self.start.get(),
            bars: self.bars.get() as u32,
            next: (next > 0).then(|| (next, self.next_at.get())),
        }
    }

    /// The beat at which a short hit will be heard, by its place.
    pub fn waits(&self, hit: usize) -> Option<f32> {
        let at = self.waits.get(hit)?.get();
        (at >= 0.0).then_some(at)
    }

    /// Tells it how loud the layers are and what was asked for.
    pub fn tell(&self, music: &Music, values: &Values) {
        for (layer, level) in music.layers.iter().zip(&self.levels) {
            level.set(music.level(layer, values));
        }
        let count = |name: u64| match values.get(&name) {
            Some(Value::Number(count)) => *count,
            _ => 0.0,
        };
        for (hit, hits) in music.hits.iter().zip(&self.hits) {
            hits.set(count(hit_word(&hit.name)));
        }
        if let Some(wanted) = music.wanted(values) {
            self.wanted.set(wanted as f32);
            // Who sees the new number below also sees what is wanted.
            fence(Ordering::Release);
            self.asked.set(count(asked()));
        }
    }
}

struct Part {
    id: u32,
    length: f64,
    bars: u32,
    then: Then,
    starts: Starts,
    fade: f64,
}

struct Loop {
    /// The places of its section and its layer.
    section: usize,
    layer: usize,
    /// Their ids.
    ids: [u32; 2],
    clip: Clip,
    /// After how many beats it starts again, and the last time that it does in the section.
    every: f64,
    last: f64,
    /// After how many beats it gets silent, if it is longer than its section.
    cut: Option<f64>,
    volume: f32,
    heard: f32,
}

struct Short {
    id: u32,
    clip: Option<Clip>,
    starts: Starts,
    volume: f32,
    asked: f32,
    waits: Option<f64>,
    /// The beats with which it started.
    plays: [Option<f64>; AT_ONCE],
}

/// A section that is heard.
#[derive(Clone, Copy)]
struct Playing {
    /// The place of the section.
    section: usize,
    start: f64,
    /// It played before, so its end is still heard.
    again: bool,
    /// When it began to get loud, and for how many beats.
    rises: (f64, f64),
    /// The same for getting silent, with how loud it was.
    falls: Option<(f64, f64, f32)>,
    /// It is over, and only what was played still rings.
    rings: bool,
}

pub struct MusicEngine {
    tempo: f64,
    bar: f64,
    parts: Vec<Part>,
    loops: Vec<Loop>,
    shorts: Vec<Short>,
    live: Arc<MusicLive>,
    beat: f64,
    asked: f32,
    playing: Option<Playing>,
    leaving: [Option<Playing>; LEAVING],
    /// The place of a section, and the beat with which it starts.
    next: Option<(usize, f64)>,
    bars: u32,
}

fn many(count: usize, value: f32) -> Vec<Number> {
    (0..count).map(|_| Number::of(value)).collect()
}

impl MusicEngine {
    /// `place` is where it goes on, if it was heard before.
    pub fn new(
        music: &Music,
        values: &Values,
        clips: &Clips,
        from: f32,
        place: Option<Place>,
    ) -> (Arc<MusicLive>, Box<Self>) {
        let live = Arc::new(MusicLive {
            levels: many(music.layers.len().min(MOST_LAYERS), 1.0),
            hits: many(music.hits.len().min(MOST_HITS), 0.0),
            waits: many(music.hits.len().min(MOST_HITS), -1.0),
            ..MusicLive::default()
        });
        live.tell(music, values);
        let bar = f64::from(music.beats);
        let parts: Vec<_> = (music.sections.iter())
            .map(|section| Part {
                id: section.id,
                length: f64::from(section.bars) * bar,
                bars: section.bars,
                then: section.then,
                starts: section.starts,
                fade: section.fade.into(),
            })
            .collect();
        let loops = music.cells.iter().filter_map(|cell| {
            let clip = clips
                .get(&cell.sound)
                .filter(|clip| !clip.frames.is_empty())?;
            let section = music.sections.iter();
            let section = section
                .zip(0..)
                .find(|(known, _)| known.id == cell.section)?;
            let layer = music
                .layers
                .iter()
                .position(|known| known.id == cell.layer)?;
            let seconds = clip.frames.len() as f32 / clip.rate.max(1) as f32;
            let length = parts[section.1].length;
            let whole = f64::from(bars_of(seconds, music.tempo, music.beats)) * bar;
            let every = whole.min(length);
            let volume = cell.volume * section.0.volume;
            Some(Loop {
                section: section.1,
                layer,
                ids: [cell.section, cell.layer],
                clip: clip.clone(),
                every,
                cut: (whole > length).then_some(length),
                last: ((length / every).ceil() - 1.0).max(0.0) * every,
                volume,
                heard: volume * live.levels[layer].get(),
            })
        });
        let is_new = place.is_none() && from <= 0.0;
        let shorts = music.hits.iter().zip(&live.hits).map(|(hit, hits)| Short {
            id: hit.id,
            clip: (clips.get(&hit.sound).cloned()).filter(|clip| !clip.frames.is_empty()),
            starts: hit.starts,
            volume: hit.volume,
            asked: if is_new { 0.0 } else { hits.get() },
            waits: None,
            plays: [None; AT_ONCE],
        });
        let tempo = f64::from(music.tempo);
        let of_id = |id: u32| parts.iter().position(|part| part.id == id);
        let beat = match &place {
            Some(place) => place.beat.into(),
            None => f64::from(from) * tempo / 60.0,
        };
        let first = match &place {
            Some(place) => of_id(place.section),
            None => music.wanted(values).and_then(of_id),
        };
        let first = first.unwrap_or(0);
        let mut start = place.as_ref().map_or(0.0, |place| place.start.into());
        let length = parts[first].length;
        start += ((beat - start) / length).floor().max(0.0) * length;
        let playing = Playing {
            section: first,
            start,
            again: start > 0.0,
            rises: (f64::NEG_INFINITY, 0.0),
            falls: None,
            rings: false,
        };
        let engine = Self {
            tempo,
            bar,
            loops: loops.collect(),
            shorts: shorts.collect(),
            asked: live.asked.get(),
            beat,
            playing: Some(playing),
            leaving: [None; LEAVING],
            next: place.as_ref().and_then(|place| {
                let (id, at) = place.next?;
                Some((of_id(id)?, at.into()))
            }),
            bars: place
                .as_ref()
                .map_or((start / bar) as u32, |place| place.bars),
            parts,
            live: live.clone(),
        };
        engine.report();
        (live, Box::new(engine))
    }

    fn report(&self) {
        let live = &self.live;
        live.beat.set(self.beat as f32);
        let id = |section: usize| self.parts[section].id as f32;
        live.section
            .set(self.playing.map_or(0.0, |playing| id(playing.section)));
        live.start
            .set(self.playing.map_or(0.0, |playing| playing.start as f32));
        live.bars.set(self.bars as f32);
        live.next.set(self.next.map_or(0.0, |(next, _)| id(next)));
        live.next_at.set(self.next.map_or(0.0, |(_, at)| at as f32));
        for (short, waits) in self.shorts.iter().zip(&live.waits) {
            waits.set(short.waits.map_or(-1.0, |at| at as f32));
        }
    }

    /// Hears what was asked for since the last block.
    fn listen(&mut self) {
        let Some(playing) = self.playing else { return };
        let (start, length) = (playing.start, self.parts[playing.section].length);
        let asked = self.live.asked.get();
        fence(Ordering::Acquire);
        if std::mem::replace(&mut self.asked, asked) != asked {
            let wanted = self.live.wanted.get() as u32;
            let wanted = self.parts.iter().position(|part| part.id == wanted);
            self.next = wanted
                .filter(|wanted| *wanted != playing.section)
                .map(|wanted| {
                    let starts = self.parts[wanted].starts;
                    (wanted, starts.when(self.beat, start, length, self.bar))
                });
        }
        for (short, hits) in self.shorts.iter_mut().zip(&self.live.hits) {
            let hits = hits.get();
            if std::mem::replace(&mut short.asked, hits) != hits {
                let at = short.starts.when(self.beat, start, length, self.bar);
                short.waits = Some(short.waits.map_or(at, |known| known.min(at)));
            }
        }
    }

    /// Goes to another section at this beat.
    fn go_to(&mut self, next: usize, at: f64) {
        let fade = self.parts[next].fade.max(CLICKS * self.tempo / 60.0);
        let mut is_sudden = self.parts[next].fade <= 0.0;
        if let Some(mut old) = self.playing.take() {
            let length = self.parts[old.section].length;
            let passed = at - old.start;
            self.bars += match passed + 1e-6 >= length {
                true => self.parts[old.section].bars,
                false => ((passed - 1e-6) / self.bar).max(0.0).ceil() as u32,
            };
            if passed + 1e-6 >= length {
                // Its loops are over, so the next one is loud at once, or there would be a hole.
                (old.rings, is_sudden) = (true, true);
            } else {
                old.falls = Some((at, fade, old.gain(at)));
            }
            self.leave(old);
        }
        self.playing = Some(Playing {
            section: next,
            start: at,
            again: false,
            rises: if is_sudden { (at, 0.0) } else { (at, fade) },
            falls: None,
            rings: false,
        });
        self.next = None;
    }

    fn leave(&mut self, old: Playing) {
        let free = self.leaving.iter().position(Option::is_none);
        // The one that left first is hardly heard any more.
        self.leaving[free.unwrap_or(0)] = Some(old);
        if free.is_none() {
            self.leaving.rotate_left(1);
        }
    }

    /// What happens when a section is at its end.
    fn end(&mut self, at: f64) {
        let Some(playing) = &mut self.playing else {
            return;
        };
        let part = &self.parts[playing.section];
        let next = match part.then {
            Then::Repeats => {
                self.bars += part.bars;
                (playing.start, playing.again) = (at, true);
                return;
            }
            Then::Goes(id) => self.parts.iter().position(|part| part.id == id),
            Then::Ends => None,
        };
        match next {
            Some(next) if next == playing.section => {
                self.bars += part.bars;
                (playing.start, playing.again) = (at, true);
            }
            Some(next) => self.go_to(next, at),
            None => {
                let mut old = *playing;
                old.rings = true;
                self.playing = None;
                self.leave(old);
            }
        }
    }

    /// Adds what is heard from one beat on, without a change in between.
    fn add(&mut self, out: &mut [Frame], step: f64) {
        let of_beat = 60.0 / self.tempo;
        let soft = CLICKS * self.tempo / 60.0;
        for playing in (self.playing.iter_mut()).chain(self.leaving.iter_mut().flatten()) {
            let length = self.parts[playing.section].length;
            let mut is_heard = false;
            let loops = self.loops.iter_mut();
            for own in loops.filter(|own| own.section == playing.section) {
                // One that only rings has to be followed to its end.
                if own.heard == 0.0 && !playing.rings {
                    continue;
                }
                let frames = &own.clip.frames;
                let of_beat = of_beat * f64::from(own.clip.rate);
                for (index, out) in out.iter_mut().enumerate() {
                    let beat = self.beat + step * index as f64;
                    let mut at = beat - playing.start;
                    let mut again = playing.again;
                    if at >= length && !playing.rings {
                        (at, again) = (at - length, true);
                    }
                    let turn = ((at / own.every + 1e-9).floor() * own.every).min(own.last);
                    let now = (at - turn).max(0.0);
                    // A file that is longer than its bars is still heard after it started again.
                    let before = if turn > 0.0 {
                        Some(now + own.every)
                    } else {
                        again.then_some(at + length - own.last)
                    };
                    let mut sum = Frame::ZERO;
                    for place in [Some(now), before].into_iter().flatten() {
                        let left = own.cut.map_or(1.0, |cut| 1.0 - (place - cut) / soft);
                        if left <= 0.0 {
                            continue;
                        }
                        let place = place * of_beat;
                        let whole = (place + 1e-6) as usize;
                        if whole < frames.len() {
                            is_heard = true;
                            let way = (place - whole as f64).max(0.0) as f32;
                            let frame = match way < 1e-3 {
                                true => frames[whole],
                                false => heard_at(frames, whole, way),
                            };
                            sum += frame * left.min(1.0) as f32;
                        }
                    }
                    *out += sum * (own.heard * playing.gain(beat));
                }
            }
            if playing.rings && !is_heard {
                playing.falls = Some((f64::NEG_INFINITY, 0.0, 0.0));
            }
        }
        let end = self.beat + step * out.len() as f64;
        for playing in &mut self.leaving {
            let is_silent = |known: &Playing| {
                let falls = known.falls;
                falls.is_some_and(|(from, fade, _)| end >= from + fade)
            };
            if playing.as_ref().is_some_and(is_silent) {
                *playing = None;
            }
        }
        for short in &mut self.shorts {
            if let Some(at) = short.waits.filter(|at| *at < end) {
                short.waits = None;
                let free = short.plays.iter().position(Option::is_none);
                let plays = &mut short.plays;
                if free.is_none() {
                    plays.rotate_left(1);
                }
                plays[free.unwrap_or(AT_ONCE - 1)] = Some(at);
            }
            for plays in &mut short.plays {
                let Some(start) = *plays else { continue };
                let Some(clip) = &short.clip else {
                    *plays = None;
                    continue;
                };
                let of_beat = of_beat * f64::from(clip.rate);
                let mut is_over = false;
                for (index, out) in out.iter_mut().enumerate() {
                    let place = (self.beat + step * index as f64 - start) * of_beat;
                    if place < 0.0 {
                        continue;
                    }
                    let whole = place as usize;
                    is_over = whole >= clip.frames.len();
                    if is_over {
                        break;
                    }
                    let way = place.fract() as f32;
                    *out += heard_at(&clip.frames, whole, way) * short.volume;
                }
                if is_over {
                    *plays = None;
                }
            }
        }
    }
}

impl Playing {
    /// How loud it is at a beat. Together with the one before it, it is as loud as one.
    fn gain(&self, beat: f64) -> f32 {
        let way = |from: f64, fade: f64| match beat >= from + fade {
            true => 1.0,
            false => ((beat - from) / fade).clamp(0.0, 1.0) as f32,
        };
        let quarter = std::f32::consts::FRAC_PI_2;
        let rises = (way(self.rises.0, self.rises.1) * quarter).sin();
        match self.falls {
            Some((from, fade, loud)) => loud * (way(from, fade) * quarter).cos(),
            None => rises,
        }
    }
}

impl Engine for MusicEngine {
    fn render(&mut self, out: &mut [Frame], rate: f32) {
        self.listen();
        out.fill(Frame::ZERO);
        let step = self.tempo / 60.0 / f64::from(rate);
        let way = 1.0 - (-(out.len().min(BLOCK) as f32) / rate / SWELLS).exp();
        for own in &mut self.loops {
            let goal = own.volume * self.live.levels[own.layer].get();
            own.heard = toward(own.heard, goal, way);
        }
        let mut done = 0;
        while done < out.len() {
            // Up to the next change, which comes at the right frame.
            let end = self.playing.map(|playing| {
                let end = playing.start + self.parts[playing.section].length;
                self.next.map_or(end, |(_, at)| at.min(end))
            });
            let frames = end.map_or(f64::INFINITY, |end| {
                ((end - self.beat) / step - 1e-3).ceil().max(0.0)
            });
            let left = done + frames.min((out.len() - done) as f64) as usize;
            if left > done {
                self.add(&mut out[done..left], step);
                self.beat += step * (left - done) as f64;
                done = left;
            }
            // Without frames before it, it has to be now, or this would never end.
            if let Some(end) = end
                && (frames == 0.0 || end - self.beat < step * 1e-3)
            {
                match self.next {
                    Some((next, at)) if at <= end => self.go_to(next, at),
                    _ => self.end(end),
                }
            }
        }
        for frame in out {
            *frame = Frame::new(held_back(frame.left), held_back(frame.right));
        }
        self.report();
    }

    fn is_over(&self) -> bool {
        let rings =
            |short: &Short| short.waits.is_some() || short.plays.iter().any(Option::is_some);
        self.playing.is_none()
            && self.leaving.iter().all(Option::is_none)
            && !self.shorts.iter().any(rings)
    }

    fn take_over(&mut self, old: &mut Self) {
        let here = |place: usize| {
            let id = old.parts[place].id;
            self.parts.iter().position(|part| part.id == id)
        };
        let moved = |playing: Option<Playing>| {
            let playing = playing?;
            let section = here(playing.section)?;
            Some(Playing { section, ..playing })
        };
        // If its section was deleted, the first one starts where this would be.
        if let Some(playing) = moved(old.playing) {
            self.playing = Some(playing);
        } else if old.playing.is_none() {
            self.playing = None;
        }
        self.leaving = old.leaving.map(moved);
        self.next = old.next.and_then(|(next, at)| Some((here(next)?, at)));
        (self.beat, self.bars, self.asked) = (old.beat, old.bars, old.asked);
        if let Some(playing) = &mut self.playing {
            // It may be shorter now.
            let length = self.parts[playing.section].length;
            let passed = ((self.beat - playing.start) / length).floor().max(0.0);
            playing.start += passed * length;
        }
        // Those that are heard get to their new volume from the old one, or it would click.
        for own in &mut self.loops {
            let playing = self.playing.iter().chain(self.leaving.iter().flatten());
            let mut heard = playing.map(|playing| playing.section);
            let known = old.loops.iter().find(|known| known.ids == own.ids);
            if let Some(known) = known.filter(|_| heard.any(|section| section == own.section)) {
                own.heard = known.heard;
            }
        }
        for short in &mut self.shorts {
            if let Some(known) = old.shorts.iter().find(|known| known.id == short.id) {
                (short.asked, short.waits, short.plays) = (known.asked, known.waits, known.plays);
            }
        }
    }
}

/// What scripts call a section.
pub fn is_in(music: &Music, place: &Place, name: u64) -> bool {
    let section = music.section(place.section);
    section.is_some_and(|section| word(&section.name) == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music::{Then, go_to, hit};

    const RATE: f32 = 48_000.0;
    /// Frames in a beat of 120 in a minute.
    const BEAT: usize = 24_000;

    /// A file of this many beats that always has the same value.
    fn flat(beats: f32, value: f32) -> Clip {
        Clip {
            frames: vec![Frame::from_mono(value); (beats * BEAT as f32) as usize].into(),
            rate: 48_000,
        }
    }

    /// Two sections of two bars, each with its own loop in the same layer.
    fn two() -> (Music, Clips) {
        let mut music = Music::default();
        music.add_section().unwrap();
        for (index, section) in music.sections.iter_mut().enumerate() {
            section.bars = 2;
            section.fade = 0.0;
            section.name = ["Calm", "Fight"][index].into();
        }
        let ids = [0, 1].map(|index| music.sections[index].id);
        let layer = music.layers[0].id;
        music.put(ids[0], layer, Some(1));
        music.put(ids[1], layer, Some(2));
        music.check().unwrap();
        (
            music,
            Clips::from([(1, flat(8.0, 0.2)), (2, flat(4.0, 0.4))]),
        )
    }

    struct Test {
        music: Music,
        values: Values,
        live: Arc<MusicLive>,
        engine: Box<MusicEngine>,
        heard: Vec<f32>,
    }

    impl Test {
        fn new((music, clips): (Music, Clips)) -> Self {
            let values = Values::new();
            let (live, engine) = MusicEngine::new(&music, &values, &clips, 0.0, None);
            Self {
                music,
                values,
                live,
                engine,
                heard: Vec::new(),
            }
        }

        fn run(&mut self, beats: f32) {
            self.live.tell(&self.music, &self.values);
            let mut left = (beats * BEAT as f32) as usize;
            while left > 0 {
                let count = left.min(BLOCK);
                let mut out = [Frame::ZERO; BLOCK];
                self.engine.render(&mut out[..count], RATE);
                let out = out[..count].iter().map(|frame| frame.left);
                self.heard.extend(out);
                left -= count;
            }
        }

        fn at(&self, beat: f32) -> f32 {
            self.heard[(beat * BEAT as f32) as usize]
        }
    }

    #[test]
    fn it_goes_to_another_section_at_the_next_bar() {
        let mut test = Test::new(two());
        test.run(5.5);
        assert!((test.at(5.0) - 0.2).abs() < 1e-3);
        go_to(&mut test.values, word("fight"));
        test.run(1.0);
        let place = test.live.place();
        let fight = test.music.sections[1].id;
        assert_eq!(place.next, Some((fight, 8.0)));
        assert_eq!(
            (place.section, place.beat),
            (test.music.sections[0].id, 6.5)
        );
        test.run(2.5);
        // At the very frame, and no earlier.
        let change = (0..test.heard.len()).find(|frame| test.heard[*frame] > 0.3);
        let change = change.unwrap() as i64 - 8 * BEAT as i64;
        assert!((0..500).contains(&change), "{change}");
        assert!((test.at(8.5) - 0.4).abs() < 1e-3);
        let place = test.live.place();
        assert_eq!((place.section, place.start, place.bars), (fight, 8.0, 2));
        assert!(is_in(&test.music, &place, word("FIGHT")));
        // The loop of one bar plays again for the second one, and the section repeats.
        test.run(10.0);
        assert!((test.at(13.0) - 0.4).abs() < 1e-3);
        assert!((test.at(18.5) - 0.4).abs() < 1e-3);
        assert_eq!(test.live.place().start, 16.0);
        // Asked for what plays already, it stays.
        go_to(&mut test.values, word("calm"));
        test.run(0.1);
        go_to(&mut test.values, word("fight"));
        test.run(0.1);
        assert_eq!(test.live.place().next, None);
    }

    #[test]
    fn sections_fade_into_each_other_and_end() {
        let (mut music, clips) = two();
        music.sections[1].starts = Starts::Beat;
        music.sections[1].fade = 2.0;
        music.sections[1].then = Then::Ends;
        assert_eq!(music.lasts(), None);
        let mut test = Test::new((music, clips));
        test.run(1.5);
        go_to(&mut test.values, word("fight"));
        test.run(8.4);
        // In the middle of the fade, both are at seven tenths.
        assert!((test.at(3.0) - 0.6 * 0.707).abs() < 0.01);
        assert!((test.at(4.5) - 0.4).abs() < 1e-3);
        assert!((test.at(9.8) - 0.4).abs() < 1e-3);
        assert!(!test.engine.is_over());
        test.run(1.0);
        assert!(test.at(10.1).abs() < 1e-4);
        assert!(test.engine.is_over());
    }

    #[test]
    fn a_file_rings_on_after_its_bars() {
        let (mut music, mut clips) = two();
        // One bar and a beat more.
        clips.insert(1, flat(5.0, 0.2));
        music.sections[0].then = Then::Goes(music.sections[1].id);
        let mut test = Test::new((music, clips));
        test.run(12.0);
        for (beat, loud) in [(0.5, 0.2), (4.5, 0.4), (5.5, 0.2), (8.5, 0.6), (9.5, 0.4)] {
            assert!(
                (test.at(beat) - loud).abs() < 1e-3,
                "{beat}: {}",
                test.at(beat)
            );
        }
    }

    #[test]
    fn the_end_of_a_section_leaves_no_hole() {
        let (mut music, clips) = two();
        music.sections[1].fade = 2.0;
        music.sections[0].then = Then::Goes(music.sections[1].id);
        let mut test = Test::new((music, clips));
        test.run(9.0);
        for (beat, loud) in [(7.9, 0.2), (8.02, 0.4), (8.5, 0.4)] {
            assert!((test.at(beat) - loud).abs() < 1e-3, "{beat}");
        }
    }

    #[test]
    fn a_loop_is_not_longer_than_its_section() {
        let (mut music, mut clips) = two();
        // Four bars in a section of two.
        clips.insert(1, flat(16.0, 0.2));
        let mut test = Test::new((music.clone(), clips.clone()));
        test.run(18.0);
        for beat in [1.0, 7.9, 8.1, 12.0, 17.0] {
            assert!(
                (test.at(beat) - 0.2).abs() < 1e-3,
                "{beat}: {}",
                test.at(beat)
            );
        }
        music.sections[0].then = Then::Goes(music.sections[1].id);
        let mut test = Test::new((music, clips));
        test.run(10.0);
        assert!((test.at(8.1) - 0.4).abs() < 1e-3);
        assert!((test.at(9.5) - 0.4).abs() < 1e-3);
    }

    #[test]
    fn layers_get_louder_with_a_parameter() {
        let (mut music, clips) = two();
        let layer = music.layers[0].id;
        music.louden(layer, Some("Danger"));
        (music.layers[0].silent_at, music.layers[0].full_at) = (0.2, 0.6);
        music.check().unwrap();
        let mut test = Test::new((music, clips));
        test.run(1.0);
        test.values.insert(word("danger"), Value::Number(0.4));
        test.run(2.0);
        test.values.insert(word("danger"), Value::Number(7.0));
        test.run(2.0);
        assert!(test.at(0.5).abs() < 1e-5);
        assert!((test.at(2.9) - 0.1).abs() < 2e-3);
        assert!((test.at(4.9) - 0.2).abs() < 2e-3);
        // Nothing jumps.
        let steps = test.heard.windows(2).map(|two| (two[1] - two[0]).abs());
        assert!(steps.fold(0.0, f32::max) < 0.01);
    }

    #[test]
    fn short_hits_come_on_the_beat() {
        let (mut music, mut clips) = two();
        clips.insert(3, flat(0.5, 0.3));
        music.add_hit("Found", 3).unwrap();
        music.check().unwrap();
        let mut test = Test::new((music, clips));
        test.run(2.3);
        hit(&mut test.values, hit_word("found"));
        test.run(0.2);
        assert_eq!(test.live.waits(0), Some(3.0));
        test.run(1.5);
        for (beat, loud) in [(2.9, 0.2), (3.01, 0.5), (3.45, 0.5), (3.55, 0.2)] {
            assert!((test.at(beat) - loud).abs() < 1e-3, "{beat}");
        }
        assert_eq!(test.live.waits(0), None);
    }

    #[test]
    fn a_change_keeps_the_beat() {
        let mut test = Test::new(two());
        test.run(3.3);
        go_to(&mut test.values, word("fight"));
        test.run(0.2);
        let (mut music, clips) = two();
        music.cells[1].volume = 0.5;
        music.add_section().unwrap();
        let (live, mut engine) = MusicEngine::new(&music, &test.values, &clips, 0.0, None);
        engine.take_over(&mut test.engine);
        (test.engine, test.live, test.music) = (engine, live, music);
        test.run(2.0);
        assert!((test.at(3.9) - 0.2).abs() < 1e-3);
        assert!((test.at(4.1) - 0.2).abs() < 1e-3);
        let place = test.live.place();
        assert_eq!(
            (place.start, place.section),
            (4.0, test.music.sections[1].id)
        );
        // Somewhere else, such as in another group, it goes on as well.
        let (live, _) = MusicEngine::new(&test.music, &test.values, &clips, 2.0, Some(place));
        assert_eq!(live.place(), place);
    }

    #[test]
    fn a_change_right_now_is_not_waited_for_forever() {
        let (mut music, clips) = two();
        music.tempo = 60.0;
        let (_, mut engine) = MusicEngine::new(&music, &Values::new(), &clips, 0.0, None);
        // With a frame in a second, a beat is a frame, and the end is just so close that there is none before it.
        engine.playing.as_mut().unwrap().start = -8.0;
        engine.beat = -0.001;
        engine.render(&mut [Frame::ZERO; 4], 1.0);
        assert_eq!(engine.playing.unwrap().start, 0.0);
    }

    #[test]
    fn a_new_volume_does_not_click() {
        let mut test = Test::new(two());
        test.run(1.0);
        let (mut music, clips) = two();
        music.cells[0].volume = 0.25;
        let (live, mut engine) = MusicEngine::new(&music, &test.values, &clips, 0.0, None);
        engine.take_over(&mut test.engine);
        (test.engine, test.live, test.music) = (engine, live, music);
        test.run(3.0);
        assert!((test.at(0.9) - 0.2).abs() < 1e-3 && (test.at(3.9) - 0.05).abs() < 1e-3);
        let steps = test.heard[1000..].windows(2);
        let steps = steps.map(|two| (two[1] - two[0]).abs());
        assert!(steps.fold(0.0, f32::max) < 0.01);
    }

    #[test]
    fn a_silent_layer_is_really_silent() {
        let (mut music, clips) = two();
        music.louden(music.layers[0].id, Some("Danger"));
        let mut test = Test::new((music, clips));
        test.values.insert(word("danger"), Value::Number(1.0));
        test.run(1.0);
        test.values.insert(word("danger"), Value::Number(0.0));
        test.run(8.0);
        assert!(test.engine.loops.iter().all(|own| own.heard == 0.0));
        assert_eq!(test.at(8.9), 0.0);
        test.values.insert(word("danger"), Value::Number(1.0));
        test.run(3.0);
        assert!((test.at(11.9) - 0.2).abs() < 1e-3);
    }

    #[test]
    fn a_short_hit_can_be_called_section() {
        let (mut music, mut clips) = two();
        clips.insert(3, flat(0.5, 0.3));
        music.add_hit("Section", 3).unwrap();
        music.check().unwrap();
        let mut test = Test::new((music, clips));
        test.run(1.5);
        go_to(&mut test.values, word("fight"));
        test.run(0.2);
        // Only the section was asked for.
        assert!(test.live.place().next.is_some());
        assert_eq!(test.live.waits(0), None);
        hit(&mut test.values, hit_word("section"));
        test.run(0.1);
        assert_eq!(test.live.waits(0), Some(2.0));
    }
}
