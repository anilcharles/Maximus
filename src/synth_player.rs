//! Computes synths: works through the nodes of one, a block of frames at a time. made.rs plays it.

use std::{
    collections::HashMap,
    mem::discriminant,
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicUsize, Ordering},
    },
};

use kira::Frame;

use crate::{
    bus::Number,
    cue_player::chance,
    cues::{Cue, CueKind, OUTPUT, Value, Values},
    made::{BLOCK, Engine, toward},
    synth::{Keeps, LONGEST_DELAY, Shape, SynthKind, Takes, hit_word, map_range},
};

/// How many of the last frames the editor can look at.
pub const SEEN: usize = 4096;
/// How long a number takes to change, in seconds.
const GLIDES: f32 = 0.015;
/// Filters work out what they do once for so many frames.
const STEP: usize = 16;

/// A file that is in memory, for the Sound node.
#[derive(Clone)]
pub struct Clip {
    pub frames: Arc<[Frame]>,
    pub rate: u32,
}

/// The files that a synth plays, by the number of their sound.
pub type Clips = HashMap<u32, Clip>;

/// Where a node gets a line from.
#[derive(Clone, Copy, PartialEq, Debug)]
enum From {
    /// The place of a number.
    Number(usize),
    /// The place of a node before it.
    Node(usize),
}

#[derive(Clone)]
enum Work {
    Number,
    Output,
    Wave(Shape),
    Noise,
    Sound(Option<Clip>, bool),
    Envelope,
    SlowWave,
    /// The place of how often scripts started it.
    Trigger(usize),
    Random,
    Filter(Keeps),
    Delay,
    Distort,
    Mix,
    Multiply,
    Add,
    MapRange,
}

/// What a node remembers from one block to the next. Each uses what it needs.
struct Memory {
    /// Where a wave is, or a file in frames.
    way: f64,
    level: f32,
    /// Where an envelope was when it started again.
    from: f32,
    time: f32,
    /// What starts it was over 0.5.
    was_up: bool,
    is_on: bool,
    chance: u64,
    filter: [[f32; 2]; 2],
    line: Vec<Frame>,
    head: usize,
    /// How long an echo is too soft to be heard.
    quiet: f32,
    hits: f32,
    is_over: bool,
}

struct Node {
    id: u32,
    work: Work,
    lines: Vec<From>,
    wired: Vec<bool>,
    memory: Memory,
}

/// What the editor tells a synth that plays, and sees of it.
pub struct SynthLive {
    numbers: Vec<Number>,
    hits: Vec<Number>,
    /// The ids of the nodes that are computed, and what each gives now.
    ids: Vec<u32>,
    gives: Vec<Number>,
    last: Vec<AtomicU32>,
    head: AtomicUsize,
}

impl SynthLive {
    /// What a node gives now, if it is computed.
    pub fn gives(&self, id: u32) -> Option<f32> {
        let place = self.ids.iter().position(|known| *known == id)?;
        Some(self.gives[place].get())
    }

    /// The last frames, from the oldest to the newest. Both sides together.
    pub fn last(&self) -> Vec<f32> {
        let head = self.head.load(Ordering::Relaxed);
        let places = (0..SEEN).map(|place| &self.last[(head + place) % SEEN]);
        places
            .map(|frame| f32::from_bits(frame.load(Ordering::Relaxed)))
            .collect()
    }
}

/// What tells two synths apart that differ in more than their numbers.
#[derive(Clone, PartialEq, Debug)]
struct Form(Vec<(u32, CueKind, Vec<Option<u32>>)>);

/// A synth as it is computed, for the editor.
pub struct Plan {
    form: Form,
    /// Each number, with the node and the line that it is from.
    numbers: Vec<(u32, usize)>,
    triggers: Vec<u64>,
    pub live: Arc<SynthLive>,
}

/// All nodes that the output needs, each after those that it needs itself.
fn in_order(cue: &Cue) -> Vec<u32> {
    let mut all = Vec::new();
    // Each with the place of the input that is next.
    let mut open = vec![(OUTPUT, 0)];
    while let Some((id, next)) = open.last_mut() {
        let id = *id;
        let Some(node) = cue.node(id) else {
            open.pop();
            continue;
        };
        match node.inputs.get(*next) {
            Some(input) => {
                *next += 1;
                let from = input.from.filter(|from| {
                    !all.contains(from) && !open.iter().any(|(known, _)| known == from)
                });
                open.extend(from.map(|from| (from, 0)));
            }
            None => {
                all.push(id);
                open.pop();
            }
        }
    }
    all
}

impl Form {
    fn of(cue: &Cue) -> Self {
        let nodes = in_order(cue).into_iter().filter_map(|id| cue.node(id));
        let nodes = nodes.map(|node| {
            let kind = match &node.kind {
                // Its value is a number like the others.
                CueKind::Parameter { .. } => CueKind::InOrder,
                kind => kind.clone(),
            };
            let inputs = node.inputs.iter().map(|input| input.from);
            (node.id, kind, inputs.collect())
        });
        Self(nodes.collect())
    }
}

impl Plan {
    /// If a synth is the same, apart from its numbers.
    pub fn fits(&self, cue: &Cue) -> bool {
        self.form == Form::of(cue)
    }

    /// Tells the one that plays what the numbers are now.
    pub fn tell(&self, cue: &Cue, values: &Values) {
        for ((id, line), number) in self.numbers.iter().zip(&self.live.numbers) {
            let Some(node) = cue.node(*id) else { continue };
            number.set(match &node.kind {
                CueKind::Parameter { .. } => node.kind.value(values),
                _ => node.inputs.get(*line).map_or(0.0, |input| input.value),
            });
        }
        for (name, hits) in self.triggers.iter().zip(&self.live.hits) {
            if let Some(Value::Number(count)) = values.get(name) {
                hits.set(*count);
            }
        }
    }

    /// `rate` is that of the sound device. `start` makes this one different from others. `from` is how long
    /// it played already, in seconds.
    pub fn new(
        cue: &Cue,
        values: &Values,
        clips: &Clips,
        rate: f32,
        start: u64,
        from: f32,
    ) -> (Self, Box<SynthEngine>) {
        let order = in_order(cue);
        let place_of = |id: u32| order.iter().position(|known| *known == id);
        let (mut numbers, mut triggers, mut nodes) = (Vec::new(), Vec::new(), Vec::new());
        for &id in &order {
            let Some(node) = cue.node(id) else { continue };
            let (mut lines, mut wired) = (Vec::new(), Vec::new());
            let mut number = |line: usize| {
                numbers.push((id, line));
                From::Number(numbers.len() - 1)
            };
            let work = match &node.kind {
                CueKind::Synth(kind) => {
                    for (line, input) in node.inputs.iter().enumerate() {
                        let other = input.from.and_then(place_of);
                        wired.push(other.is_some());
                        lines.push(other.map_or_else(|| number(line), From::Node));
                    }
                    match kind {
                        SynthKind::Output => Work::Output,
                        SynthKind::Wave { shape } => Work::Wave(*shape),
                        SynthKind::Noise => Work::Noise,
                        SynthKind::Sound { sound, repeats } => {
                            let clip = sound.and_then(|sound| clips.get(&sound)).cloned();
                            let clip = clip.filter(|clip| !clip.frames.is_empty());
                            Work::Sound(clip, *repeats)
                        }
                        SynthKind::Envelope => Work::Envelope,
                        SynthKind::SlowWave => Work::SlowWave,
                        SynthKind::Trigger { name } => {
                            triggers.push(hit_word(name));
                            Work::Trigger(triggers.len() - 1)
                        }
                        SynthKind::Random => Work::Random,
                        SynthKind::Filter { keeps } => Work::Filter(*keeps),
                        SynthKind::Delay => Work::Delay,
                        SynthKind::Distort => Work::Distort,
                        SynthKind::Mix => Work::Mix,
                        SynthKind::Multiply => Work::Multiply,
                        SynthKind::Add => Work::Add,
                        SynthKind::MapRange => Work::MapRange,
                    }
                }
                _ => {
                    lines.push(number(0));
                    wired.push(false);
                    Work::Number
                }
            };
            let length = match work {
                Work::Delay => (LONGEST_DELAY * rate) as usize + 4,
                _ => 0,
            };
            let starts = starts_with(&node.kind).is_none_or(|line| !wired[line]);
            let seed = start.wrapping_mul(0x9e37_79b9).wrapping_add(id.into());
            let clip_rate = match &work {
                Work::Sound(Some(clip), _) => f64::from(clip.rate),
                _ => 0.0,
            };
            nodes.push(Node {
                id,
                lines,
                wired,
                memory: Memory {
                    way: f64::from(from) * clip_rate,
                    level: chance(seed),
                    from: 0.0,
                    time: from,
                    was_up: false,
                    is_on: starts,
                    chance: seed | 1,
                    filter: [[0.0; 2]; 2],
                    line: vec![Frame::ZERO; length],
                    head: 0,
                    quiet: 0.0,
                    hits: 0.0,
                    is_over: false,
                },
                work,
            });
        }
        let many = |count: usize| (0..count).map(|_| Number::default()).collect::<Vec<_>>();
        let live = Arc::new(SynthLive {
            numbers: many(numbers.len()),
            hits: many(triggers.len()),
            ids: order,
            gives: many(nodes.len()),
            last: (0..SEEN).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicUsize::new(0),
        });
        let plan = Self {
            form: Form::of(cue),
            numbers,
            triggers,
            live: live.clone(),
        };
        plan.tell(cue, values);
        if from > 0.0 {
            // What was hit before was heard.
            for node in &mut nodes {
                if let Work::Trigger(place) = node.work {
                    node.memory.hits = live.hits[place].get();
                }
            }
        }
        let engine = SynthEngine {
            buffers: vec![[Frame::ZERO; BLOCK]; nodes.len()],
            ramps: live
                .numbers
                .iter()
                .map(|number| [number.get(); 2])
                .collect(),
            nodes,
            live,
            last: [Frame::ZERO; 2],
            is_over: false,
        };
        (plan, Box::new(engine))
    }
}

/// The line that starts a node again.
fn starts_with(kind: &CueKind) -> Option<usize> {
    let lines = kind.synth()?.lines();
    lines.iter().position(|line| line.takes == Takes::Start)
}

pub struct SynthEngine {
    nodes: Vec<Node>,
    buffers: Vec<[Frame; BLOCK]>,
    /// Each number at the start and at the end of a block.
    ramps: Vec<[f32; 2]>,
    live: Arc<SynthLive>,
    /// What went into the output and what came out, to take away what only pushes the speakers out.
    last: [Frame; 2],
    is_over: bool,
}

/// What a node reads in a block.
struct Reads<'a> {
    before: &'a [[Frame; BLOCK]],
    ramps: &'a [[f32; 2]],
    lines: &'a [From],
    /// The lines that have a wire.
    wired: &'a [bool],
    count: f32,
}

impl Reads<'_> {
    fn sound(&self, line: usize, index: usize) -> Frame {
        match self.lines[line] {
            From::Node(place) => self.before[place][index],
            // Nothing is connected to it.
            From::Number(_) => Frame::ZERO,
        }
    }

    fn number(&self, line: usize, index: usize) -> f32 {
        match self.lines[line] {
            From::Node(place) => {
                let value = self.before[place][index].left;
                if value.is_finite() { value } else { 0.0 }
            }
            From::Number(place) => {
                let [from, to] = self.ramps[place];
                from + (to - from) * (index as f32 / self.count)
            }
        }
    }
}

/// Takes the edge off a jump of a wave, which would sound like other tones.
fn smooth_edge(way: f32, step: f32) -> f32 {
    if way < step {
        let t = way / step;
        t + t - t * t - 1.0
    } else if way > 1.0 - step {
        let t = (way - 1.0) / step;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

/// Between four frames of a file, where `way` is the part of the way from the second to the third.
fn between([a, b, c, d]: [Frame; 4], way: f32) -> Frame {
    let slope = |a: f32, b: f32, c: f32, d: f32| {
        let one = 0.5 * (c - a);
        let two = a - 2.5 * b + 2.0 * c - 0.5 * d;
        let three = 0.5 * (d - a) + 1.5 * (b - c);
        ((three * way + two) * way + one) * way + b
    };
    Frame::new(
        slope(a.left, b.left, c.left, d.left),
        slope(a.right, b.right, c.right, d.right),
    )
}

/// What is heard at a place of a file, which is silent before its start and after its end. `way` is the part of
/// the way to the next frame.
pub fn heard_at(frames: &[Frame], place: usize, way: f32) -> Frame {
    let frame = |by: usize| {
        let frame = (place + by).checked_sub(1);
        let frame = frame.and_then(|place| frames.get(place));
        frame.copied().unwrap_or(Frame::ZERO)
    };
    between([0, 1, 2, 3].map(frame), way)
}

/// Never louder than a file can be, and without the noise of cutting it off.
pub fn held_back(value: f32) -> f32 {
    const KNEE: f32 = 0.9;
    let loud = value.abs();
    match loud > KNEE {
        true => (KNEE + (1.0 - KNEE) * ((loud - KNEE) / (1.0 - KNEE)).tanh()).copysign(value),
        false => value,
    }
}

impl Memory {
    /// If what starts a node went up.
    fn starts(&mut self, value: f32) -> bool {
        let is_up = value > 0.5;
        let was_up = std::mem::replace(&mut self.was_up, is_up);
        is_up && !was_up
    }

    /// Another number from 0 to 1.
    fn next_chance(&mut self) -> f32 {
        self.chance = self.chance.wrapping_add(1);
        chance(self.chance)
    }

    fn forget_wrong(&mut self) {
        for value in self.filter.iter_mut().flatten() {
            // Numbers that are nearly nothing are slow to compute.
            if !value.is_finite() || value.abs() < 1e-15 {
                *value = 0.0;
            }
        }
    }
}

impl Work {
    /// Computes the next frames of a node.
    fn fill(
        &self,
        memory: &mut Memory,
        out: &mut [Frame],
        reads: &Reads,
        live: &SynthLive,
        rate: f32,
    ) {
        let step = 1.0 / rate;
        match self {
            Self::Number => {
                for (index, out) in out.iter_mut().enumerate() {
                    *out = Frame::from_mono(reads.number(0, index));
                }
            }
            Self::Output => {
                for (index, out) in out.iter_mut().enumerate() {
                    *out = reads.sound(0, index) * reads.number(1, index).clamp(0.0, 4.0);
                }
            }
            Self::Wave(shape) => {
                for (index, out) in out.iter_mut().enumerate() {
                    let pitch = reads.number(0, index).clamp(0.0, rate * 0.49);
                    let step = pitch * step;
                    let way = memory.way as f32;
                    let mut value = shape.at(way);
                    match shape {
                        Shape::Saw => value -= smooth_edge(way, step),
                        Shape::Square => {
                            value += smooth_edge(way, step);
                            value -= smooth_edge((way + 0.5).fract(), step);
                        }
                        Shape::Sine | Shape::Triangle => {}
                    }
                    memory.way = (memory.way + f64::from(step)).fract();
                    *out = Frame::from_mono(value * reads.number(1, index));
                }
            }
            Self::Noise => {
                for (index, out) in out.iter_mut().enumerate() {
                    let value = memory.next_chance() * 2.0 - 1.0;
                    *out = Frame::from_mono(value * reads.number(0, index));
                }
            }
            Self::Sound(clip, repeats) => {
                let Some(clip) = clip else {
                    out.fill(Frame::ZERO);
                    memory.is_over = true;
                    return;
                };
                let (frames, length) = (&clip.frames, clip.frames.len());
                for (index, out) in out.iter_mut().enumerate() {
                    if reads.wired[0] && memory.starts(reads.number(0, index)) {
                        (memory.way, memory.is_on) = (0.0, true);
                    }
                    if memory.is_on && memory.way >= length as f64 {
                        memory.way %= length as f64;
                        memory.is_on = *repeats;
                    }
                    if !memory.is_on {
                        *out = Frame::ZERO;
                        continue;
                    }
                    let place = memory.way as usize;
                    let way = memory.way.fract() as f32;
                    let sound = match repeats {
                        true => {
                            let near = [length - 1, 0, 1, 2];
                            between(near.map(|by| frames[(place + by) % length]), way)
                        }
                        false => heard_at(frames, place, way),
                    };
                    *out = sound * reads.number(1, index);
                    let pitch = reads.number(2, index).clamp(0.0, 16.0);
                    memory.way += f64::from(pitch) * f64::from(clip.rate) * f64::from(step);
                }
                memory.is_over = !memory.is_on && !reads.wired[0];
            }
            Self::Envelope => {
                let [rise, hold, fall] = [2, 3, 4].map(|line| reads.number(line, 0).max(0.0));
                for (index, out) in out.iter_mut().enumerate() {
                    if reads.wired[1] && memory.starts(reads.number(1, index)) {
                        let level = if memory.is_on { memory.level } else { 0.0 };
                        (memory.from, memory.time, memory.is_on) = (level, 0.0, true);
                    }
                    let after = memory.time - rise - hold;
                    memory.level = if !memory.is_on {
                        0.0
                    } else if memory.time < rise {
                        memory.from + (1.0 - memory.from) * memory.time / rise
                    } else if after < 0.0 {
                        1.0
                    } else if after < fall {
                        let left = 1.0 - after / fall;
                        left * left
                    } else {
                        memory.is_on = false;
                        0.0
                    };
                    memory.time += step;
                    *out = match reads.wired[0] {
                        true => reads.sound(0, index) * memory.level,
                        false => Frame::from_mono(memory.level),
                    };
                }
                memory.is_over = !memory.is_on && !reads.wired[1];
            }
            Self::SlowWave => {
                for (index, out) in out.iter_mut().enumerate() {
                    let (low, high) = (reads.number(1, index), reads.number(2, index));
                    let part = 0.5 + 0.5 * (memory.way as f32 * std::f32::consts::TAU).sin();
                    *out = Frame::from_mono(low + (high - low) * part);
                    let pace = reads.number(0, index).clamp(0.0, 1000.0);
                    memory.way = (memory.way + f64::from(pace * step)).fract();
                }
            }
            Self::Trigger(place) => {
                let hits = live.hits[*place].get();
                let is_hit = std::mem::replace(&mut memory.hits, hits) != hits;
                for (index, out) in out.iter_mut().enumerate() {
                    let every = reads.number(0, index);
                    // It starts with the first.
                    let is_due = every > 0.0 && (memory.time >= every || !memory.was_up);
                    if is_due {
                        memory.time = if memory.was_up {
                            memory.time % every
                        } else {
                            0.0
                        };
                    }
                    memory.was_up = true;
                    memory.time += step;
                    let goes = is_due || is_hit && index == 0;
                    *out = Frame::from_mono(f32::from(u8::from(goes)));
                }
            }
            Self::Random => {
                for (index, out) in out.iter_mut().enumerate() {
                    if reads.wired[0] && memory.starts(reads.number(0, index)) {
                        memory.level = memory.next_chance();
                    }
                    let (low, high) = (reads.number(1, index), reads.number(2, index));
                    *out = Frame::from_mono(low + (high - low) * memory.level);
                }
            }
            Self::Filter(keeps) => {
                for (part, out) in out.chunks_mut(STEP).enumerate() {
                    let start = part * STEP;
                    let cutoff = reads.number(1, start).clamp(5.0, rate * 0.45);
                    let wide = 1.41 - 1.36 * reads.number(2, start).clamp(0.0, 1.0);
                    let g = (std::f32::consts::PI * cutoff * step).tan();
                    let a = 1.0 / (1.0 + g * (g + wide));
                    for (index, out) in out.iter_mut().enumerate() {
                        let sound = reads.sound(0, start + index);
                        let mut sides = [sound.left, sound.right];
                        for (side, memory) in sides.iter_mut().zip(&mut memory.filter) {
                            let [one, two] = memory;
                            let rest = *side - *two;
                            let band = a * (*one + g * rest);
                            let low = *two + g * band;
                            *one = 2.0 * band - *one;
                            *two = 2.0 * low - *two;
                            *side = match keeps {
                                Keeps::Low => low,
                                Keeps::High => *side - wide * band - low,
                                Keeps::Band => wide * band,
                            };
                        }
                        *out = Frame::new(sides[0], sides[1]);
                    }
                }
                memory.forget_wrong();
            }
            Self::Delay => {
                let length = memory.line.len();
                let mut most = 0f32;
                for (index, out) in out.iter_mut().enumerate() {
                    let time = reads.number(1, index).clamp(0.001, LONGEST_DELAY);
                    let goal = (time * rate).clamp(1.0, (length - 3) as f32);
                    // `from` is how many frames ago it listens. It glides, or a change would click.
                    memory.from = match memory.from > 0.0 {
                        true => memory.from + (goal - memory.from) * (step * 20.0).min(1.0),
                        false => goal,
                    };
                    let whole = memory.from as usize;
                    let at = |ago: usize| memory.line[(memory.head + length - ago) % length];
                    let way = memory.from.fract();
                    let heard = at(whole) * (1.0 - way) + at(whole + 1) * way;
                    let echo = reads.number(2, index).clamp(0.0, 0.95);
                    let sound = reads.sound(0, index) + heard * echo;
                    let is_fine = sound.left.is_finite() && sound.right.is_finite();
                    let loud = sound.left.abs().max(sound.right.abs());
                    // Echoes of echoes get so small that they are slow to compute.
                    *out = match is_fine && loud > 1e-15 {
                        true => sound,
                        false => Frame::ZERO,
                    };
                    memory.line[memory.head] = *out;
                    memory.head = (memory.head + 1) % length;
                    most = most.max(loud);
                }
                match most < 1e-3 {
                    true => memory.quiet += out.len() as f32 * step,
                    false => memory.quiet = 0.0,
                }
            }
            Self::Distort => {
                for (index, out) in out.iter_mut().enumerate() {
                    let push = 1.0 + reads.number(1, index).clamp(0.0, 1.0) * 12.0;
                    let most = push.tanh();
                    let sound = reads.sound(0, index);
                    let bend = |side: f32| (side * push).tanh() / most;
                    *out = Frame::new(bend(sound.left), bend(sound.right));
                }
            }
            Self::Mix => {
                out.fill(Frame::ZERO);
                for line in 0..reads.lines.len() {
                    for (index, out) in out.iter_mut().enumerate() {
                        *out += reads.sound(line, index);
                    }
                }
            }
            Self::Multiply => {
                for (index, out) in out.iter_mut().enumerate() {
                    let sound = reads.sound(0, index);
                    *out = match reads.wired[1] {
                        true => {
                            let From::Node(place) = reads.lines[1] else {
                                continue;
                            };
                            let other = reads.before[place][index];
                            Frame::new(sound.left * other.left, sound.right * other.right)
                        }
                        false => sound * reads.number(1, index),
                    };
                }
            }
            Self::Add => {
                for (index, out) in out.iter_mut().enumerate() {
                    *out = Frame::from_mono(reads.number(0, index) + reads.number(1, index));
                }
            }
            Self::MapRange => {
                for (index, out) in out.iter_mut().enumerate() {
                    let lines = [0, 1, 2, 3, 4].map(|line| reads.number(line, index));
                    *out = Frame::from_mono(map_range(lines));
                }
            }
        }
    }

    /// If nothing will come from it any more, where `others` says it of those before it.
    fn ends(&self, memory: &Memory, reads: &Reads, others: &[bool]) -> bool {
        let silent = |line: usize| match reads.lines[line] {
            From::Node(place) => others[place],
            From::Number(_) => true,
        };
        match self {
            Self::Output | Self::Filter(_) | Self::Distort => silent(0),
            Self::Delay => silent(0) && memory.quiet > reads.number(1, 0).max(0.01),
            Self::Multiply => silent(0) || reads.wired[1] && silent(1),
            Self::Mix => (0..reads.lines.len()).all(silent),
            Self::Envelope => memory.is_over || reads.wired[0] && silent(0),
            _ => memory.is_over,
        }
    }
}

/// As many nodes as a synth can have.
const MOST: usize = crate::cues::MOST_NODES;

impl Engine for SynthEngine {
    fn render(&mut self, out: &mut [Frame], rate: f32) {
        let count = out.len().min(BLOCK);
        let way = 1.0 - (-(count as f32) / rate / GLIDES).exp();
        for (ramp, number) in self.ramps.iter_mut().zip(&self.live.numbers) {
            let goal = number.get();
            ramp[0] = ramp[1];
            ramp[1] = toward(ramp[1], goal, way);
        }
        let mut over = [false; MOST];
        for (place, node) in self.nodes.iter_mut().enumerate() {
            let (before, own) = self.buffers.split_at_mut(place);
            let own = &mut own[0][..count];
            // While the node changes what it remembers, its lines are only read.
            let Node {
                work,
                lines,
                wired,
                memory,
                ..
            } = node;
            let reads = Reads {
                before,
                ramps: &self.ramps,
                lines,
                wired,
                count: count as f32,
            };
            work.fill(memory, own, &reads, &self.live, rate);
            over[place] = work.ends(memory, &reads, &over);
            self.live.gives[place].set(own[count - 1].left);
        }
        let Some(heard) = self.buffers.last() else {
            self.is_over = true;
            return;
        };
        self.is_over = self.nodes.last().is_none() || over[self.nodes.len() - 1];
        // Takes away what only pushes the speakers out, below 10 Hz.
        let keeps = 1.0 - (std::f32::consts::TAU * 10.0 / rate).min(0.5);
        let mut head = self.live.head.load(Ordering::Relaxed);
        for (out, heard) in out.iter_mut().zip(heard) {
            let [before, last] = self.last;
            let side = |heard: f32, before: f32, last: f32| {
                let new = heard - before + keeps * last;
                if new.is_finite() && new.abs() > 1e-15 {
                    new
                } else {
                    0.0
                }
            };
            let fine = |side: f32| if side.is_finite() { side } else { 0.0 };
            let heard = Frame::new(fine(heard.left), fine(heard.right));
            let new = Frame::new(
                side(heard.left, before.left, last.left),
                side(heard.right, before.right, last.right),
            );
            self.last = [heard, new];
            *out = Frame::new(held_back(new.left), held_back(new.right));
            let both = (out.left + out.right) * 0.5;
            self.live.last[head].store(both.to_bits(), Ordering::Relaxed);
            head = (head + 1) % SEEN;
        }
        self.live.head.store(head, Ordering::Relaxed);
    }

    fn is_over(&self) -> bool {
        self.is_over
    }

    fn take_over(&mut self, old: &mut Self) {
        for node in &mut self.nodes {
            let Some(known) = old.nodes.iter_mut().find(|known| known.id == node.id) else {
                continue;
            };
            let is_same = match (&node.work, &known.work) {
                (Work::Sound(Some(new), _), Work::Sound(Some(old), _)) => {
                    Arc::ptr_eq(&new.frames, &old.frames)
                }
                (new, old) => discriminant(new) == discriminant(old),
            };
            if !is_same || node.memory.line.len() != known.memory.line.len() {
                continue;
            }
            std::mem::swap(&mut node.memory, &mut known.memory);
            for (new, old_line) in node.lines.iter().zip(&known.lines) {
                if let (From::Number(new), From::Number(from)) = (new, old_line) {
                    self.ramps[*new] = old.ramps[*from];
                }
            }
        }
        self.last = old.last;
    }
}

/// Computes the first seconds of a synth, for its picture. `frames` is how many of them.
pub fn render(cue: &Cue, values: &Values, clips: &Clips, rate: f32, frames: usize) -> Vec<Frame> {
    let (_, mut engine) = Plan::new(cue, values, clips, rate, 1, 0.0);
    let mut all = vec![Frame::ZERO; frames];
    for out in all.chunks_mut(BLOCK) {
        engine.render(out, rate);
        if engine.is_over {
            break;
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cues::word;

    const RATE: f32 = 48_000.0;

    /// Adds a node with numbers and wires for its lines.
    fn add(cue: &mut Cue, kind: SynthKind, lines: &[(usize, Result<f32, u32>)]) -> u32 {
        let id = cue.add(CueKind::Synth(kind), [0.0; 2]).unwrap();
        put(cue, id, lines);
        id
    }

    fn put(cue: &mut Cue, id: u32, lines: &[(usize, Result<f32, u32>)]) {
        for (line, given) in lines {
            match given {
                Ok(value) => cue.node_mut(id).unwrap().inputs[*line].value = *value,
                Err(from) => cue.connect(id, *line, Some(*from)).unwrap(),
            }
        }
    }

    fn wave(cue: &mut Cue, pitch: f32) -> u32 {
        let kind = SynthKind::Wave { shape: Shape::Sine };
        add(cue, kind, &[(0, Ok(pitch)), (1, Ok(0.5))])
    }

    fn heard(cue: &Cue, seconds: f32) -> Vec<f32> {
        cue.check().unwrap();
        let frames = (seconds * RATE) as usize;
        let all = render(cue, &Values::new(), &Clips::new(), RATE, frames);
        all.into_iter().map(|frame| frame.left).collect()
    }

    fn loud(sound: &[f32]) -> f32 {
        (sound.iter().map(|one| one * one).sum::<f32>() / sound.len() as f32).sqrt()
    }

    /// How often it goes up through nothing in a second.
    fn pitch(sound: &[f32]) -> f32 {
        let ups = sound.windows(2).filter(|two| two[0] <= 0.0 && two[1] > 0.0);
        ups.count() as f32 * RATE / sound.len() as f32
    }

    #[test]
    fn a_wave_has_its_pitch_and_its_volume() {
        for shape in Shape::ALL {
            let mut cue = Cue::new_synth();
            let wave = add(
                &mut cue,
                SynthKind::Wave { shape },
                &[(0, Ok(440.0)), (1, Ok(0.5))],
            );
            put(&mut cue, OUTPUT, &[(0, Err(wave)), (1, Ok(1.0))]);
            let sound = heard(&cue, 1.0);
            assert!((pitch(&sound) - 440.0).abs() < 2.0, "{shape:?}");
            let most = sound.iter().fold(0f32, |most, one| most.max(one.abs()));
            assert!((0.4..0.65).contains(&most), "{shape:?}: {most}");
        }
    }

    #[test]
    fn parameters_and_ranges_change_the_pitch_while_it_plays() {
        let mut cue = Cue::new_synth();
        let speed = CueKind::Parameter {
            name: "Speed".into(),
            choices: Vec::new(),
            value: 0.0,
            limits: Some([0.0, 1.0]),
        };
        let speed = cue.add(speed, [0.0; 2]).unwrap();
        let range = add(
            &mut cue,
            SynthKind::MapRange,
            &[(0, Err(speed)), (3, Ok(100.0)), (4, Ok(300.0))],
        );
        let wave = wave(&mut cue, 50.0);
        put(&mut cue, wave, &[(0, Err(range))]);
        put(&mut cue, OUTPUT, &[(0, Err(wave))]);
        cue.check().unwrap();
        let mut values = Values::new();
        let (plan, mut engine) = Plan::new(&cue, &values, &Clips::new(), RATE, 1, 0.0);
        let mut run = || {
            let mut all = Vec::new();
            for _ in 0..375 {
                let mut out = [Frame::ZERO; BLOCK];
                engine.render(&mut out, RATE);
                all.extend(out.map(|frame| frame.left));
            }
            pitch(&all[BLOCK * 50..])
        };
        assert!((run() - 100.0).abs() < 3.0);
        values.insert(word("speed"), Value::Number(0.5));
        plan.tell(&cue, &values);
        assert!((run() - 200.0).abs() < 3.0);
        // It knows its limits.
        values.insert(word("speed"), Value::Number(9.0));
        plan.tell(&cue, &values);
        assert!((run() - 300.0).abs() < 3.0);
        assert!((plan.live.gives(range).unwrap() - 300.0).abs() < 0.1);
        assert!(plan.fits(&cue));
    }

    #[test]
    fn an_envelope_ends_and_starts_again() {
        let mut cue = Cue::new_synth();
        let wave = wave(&mut cue, 1000.0);
        let lines = [(0, Err(wave)), (2, Ok(0.1)), (3, Ok(0.1)), (4, Ok(0.1))];
        let envelope = add(&mut cue, SynthKind::Envelope, &lines);
        put(&mut cue, OUTPUT, &[(0, Err(envelope)), (1, Ok(1.0))]);
        assert!((cue.lasts(&mut |_| 0.0).unwrap() - 0.3).abs() < 1e-5);
        let sound = heard(&cue, 1.0);
        let part = |from: f32| {
            let from = (from * RATE) as usize;
            loud(&sound[from..from + 960])
        };
        assert!(part(0.0) < part(0.05) && part(0.05) < part(0.15));
        assert!(part(0.25) < part(0.15) && part(0.32) < 1e-3);
        let (_, mut engine) = Plan::new(&cue, &Values::new(), &Clips::new(), RATE, 1, 0.0);
        let mut blocks = 0;
        while !engine.is_over() {
            engine.render(&mut [Frame::ZERO; BLOCK], RATE);
            blocks += 1;
        }
        assert!((blocks as f32 * BLOCK as f32 / RATE - 0.3).abs() < 0.01);

        // With a trigger, it has no end.
        let name = "Beep".to_string();
        let trigger = add(&mut cue, SynthKind::Trigger { name }, &[(0, Ok(0.5))]);
        put(&mut cue, envelope, &[(1, Err(trigger))]);
        assert_eq!(cue.lasts(&mut |_| 0.0), None);
        let sound = heard(&cue, 2.0);
        for start in [0.0, 0.5, 1.0, 1.5] {
            let from = (start * RATE) as usize;
            assert!(loud(&sound[from + 7200..from + 8160]) > 0.3, "{start}");
            assert!(loud(&sound[from + 16_000..from + 23_000]) < 1e-3, "{start}");
        }
        // And when only scripts start it, it waits for them.
        put(&mut cue, trigger, &[(0, Ok(0.0))]);
        assert!(loud(&heard(&cue, 0.5)) < 1e-5);
        let mut values = Values::new();
        crate::music::hit(&mut values, hit_word("beep"));
        let all = render(&cue, &values, &Clips::new(), RATE, 9600);
        assert!(all[7200..8160].iter().any(|frame| frame.left > 0.4));
        // When it plays again, what was hit before is over.
        let again = crate::made::AGAIN;
        let (_, mut engine) = Plan::new(&cue, &values, &Clips::new(), RATE, 1, again);
        for _ in 0..75 {
            let mut all = [Frame::ZERO; BLOCK];
            engine.render(&mut all, RATE);
            assert!(all.iter().all(|frame| frame.left.abs() < 1e-5));
        }
    }

    #[test]
    fn a_parameter_as_the_volume_has_no_end() {
        let mut cue = Cue::new_synth();
        let wave = wave(&mut cue, 220.0);
        let loud = CueKind::Parameter {
            name: "Loud".into(),
            choices: Vec::new(),
            value: 0.5,
            limits: None,
        };
        let loud = cue.add(loud, [0.0; 2]).unwrap();
        let both = add(
            &mut cue,
            SynthKind::Multiply,
            &[(0, Err(wave)), (1, Err(loud))],
        );
        put(&mut cue, OUTPUT, &[(0, Err(both))]);
        assert_eq!(cue.lasts(&mut |_| 0.0), None);
        // Also if it is used twice.
        let lines = [(0, Err(both)), (1, Err(loud))];
        let twice = add(&mut cue, SynthKind::Multiply, &lines);
        put(&mut cue, OUTPUT, &[(0, Err(twice))]);
        assert_eq!(cue.lasts(&mut |_| 0.0), None);
    }

    #[test]
    fn filters_keep_their_part() {
        for (keeps, low, high) in [
            (Keeps::Low, true, false),
            (Keeps::High, false, true),
            (Keeps::Band, false, false),
        ] {
            for (pitch, stays) in [(50.0, low), (1000.0, true), (15_000.0, high)] {
                let mut cue = Cue::new_synth();
                let wave = wave(&mut cue, pitch);
                let lines = [(0, Err(wave)), (1, Ok(1000.0))];
                let filter = add(&mut cue, SynthKind::Filter { keeps }, &lines);
                put(&mut cue, OUTPUT, &[(0, Err(filter)), (1, Ok(1.0))]);
                let loud = loud(&heard(&cue, 0.3)[4800..]);
                assert_eq!(loud > 0.1, stays, "{keeps:?} at {pitch}: {loud}");
            }
        }
    }

    #[test]
    fn a_delay_repeats_what_it_gets_and_rings_out() {
        let mut cue = Cue::new_synth();
        let clip = Clip {
            frames: vec![Frame::from_mono(0.5); 48].into(),
            rate: 48_000,
        };
        let clips = Clips::from([(7, clip)]);
        let sound = SynthKind::Sound {
            sound: Some(7),
            repeats: false,
        };
        let click = add(&mut cue, sound, &[]);
        let lines = [(0, Err(click)), (1, Ok(0.1)), (2, Ok(0.5))];
        let delay = add(&mut cue, SynthKind::Delay, &lines);
        put(&mut cue, OUTPUT, &[(0, Err(delay)), (1, Ok(1.0))]);
        cue.check().unwrap();
        let all = render(&cue, &Values::new(), &clips, RATE, 96_000);
        for (time, loud) in [(0, 0.5), (4800, 0.25), (9600, 0.125)] {
            assert!((all[time + 2].left - loud).abs() < 0.02, "{time}");
            assert!(all[time + 2400].left.abs() < 0.01);
        }
        let (_, mut engine) = Plan::new(&cue, &Values::new(), &clips, RATE, 1, 0.0);
        let blocks = (0..5000).find(|_| {
            engine.render(&mut [Frame::ZERO; BLOCK], RATE);
            engine.is_over()
        });
        let seconds = blocks.unwrap() as f32 * BLOCK as f32 / RATE;
        assert!((0.8..1.3).contains(&seconds), "{seconds}");
    }

    #[test]
    fn a_change_is_taken_over_without_a_click() {
        let mut cue = Cue::new_synth();
        let wave = wave(&mut cue, 100.0);
        put(&mut cue, OUTPUT, &[(0, Err(wave))]);
        let (plan, mut engine) = Plan::new(&cue, &Values::new(), &Clips::new(), RATE, 1, 0.0);
        let mut out = [Frame::ZERO; BLOCK];
        for _ in 0..20 {
            engine.render(&mut out, RATE);
        }
        let last = out[BLOCK - 1].left;
        let mix = add(&mut cue, SynthKind::Mix, &[(0, Err(wave))]);
        put(&mut cue, OUTPUT, &[(0, Err(mix))]);
        assert!(!plan.fits(&cue));
        let (_, mut new) = Plan::new(&cue, &Values::new(), &Clips::new(), RATE, 2, 0.0);
        new.take_over(&mut engine);
        new.render(&mut out, RATE);
        assert!((out[0].left - last).abs() < 0.01);
    }

    #[test]
    fn nothing_makes_it_too_loud_or_wrong() {
        // Every node with its highest numbers, and a sound in all lines that take one.
        for kind in SynthKind::all() {
            for most in [false, true] {
                let mut cue = Cue::new_synth();
                let noise = add(&mut cue, SynthKind::Noise, &[(0, Ok(1.0))]);
                let id = add(&mut cue, kind.clone(), &[]);
                for line in 0..cue.node(id).unwrap().inputs.len() {
                    if let Some(known) = kind.lines().get(line) {
                        put(&mut cue, id, &[(line, Ok(known.limits[usize::from(most)]))]);
                    }
                    let _ = cue.connect(id, line, Some(noise));
                }
                let mix = add(&mut cue, SynthKind::Mix, &[(0, Err(id)), (1, Err(id))]);
                put(&mut cue, OUTPUT, &[(0, Err(mix)), (1, Ok(4.0))]);
                for one in heard(&cue, 0.2) {
                    assert!(one.is_finite() && one.abs() <= 1.0, "{kind:?}: {one}");
                }
            }
        }
    }

    #[test]
    fn nodes_have_as_many_lines_as_they_say() {
        let mut names = std::collections::HashSet::new();
        for kind in SynthKind::all() {
            let node = crate::cues::CueNode::new(5, CueKind::Synth(kind.clone()), [0.0; 2]);
            let text = serde_json::to_string(&node).unwrap();
            assert!(serde_json::from_str::<crate::cues::CueNode>(&text).unwrap() == node);
            let mut cue = Cue::new_synth();
            cue.nodes.push(node);
            cue.check().unwrap();
            assert!(names.insert(kind.facts().name));
        }
        // Nothing of a cue fits into a synth.
        let mut cue = Cue::first_synth();
        cue.check().unwrap();
        cue.add(CueKind::Mix, [0.0; 2]).unwrap();
        cue.check().unwrap_err();
    }

    #[test]
    fn what_gets_silent_ends_at_nothing() {
        // Numbers that are nearly nothing are slow to compute.
        let mut cue = Cue::new_synth();
        let wave = wave(&mut cue, 440.0);
        let lines = [(0, Err(wave)), (2, Ok(0.0)), (4, Ok(0.01))];
        let short = add(&mut cue, SynthKind::Envelope, &lines);
        let lines = [(0, Err(short)), (1, Ok(0.001)), (2, Ok(0.5))];
        let delay = add(&mut cue, SynthKind::Delay, &lines);
        put(&mut cue, OUTPUT, &[(0, Err(delay))]);
        let values = Values::new();
        let (plan, mut engine) = Plan::new(&cue, &values, &Clips::new(), RATE, 1, 0.0);
        put(&mut cue, OUTPUT, &[(1, Ok(0.0))]);
        plan.tell(&cue, &values);
        for _ in 0..1000 {
            engine.render(&mut [Frame::ZERO; BLOCK], RATE);
        }
        let all = engine.nodes.iter().flat_map(|node| &node.memory.line);
        let all = all.flat_map(|frame| [frame.left, frame.right]);
        assert!(
            all.chain(engine.ramps.concat())
                .all(|one| !one.is_subnormal())
        );
        assert!(engine.ramps.contains(&[0.0; 2]));
    }
}
