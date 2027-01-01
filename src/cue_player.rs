//! Plays Sound Cues: works out in every frame which sounds of a cue are heard, and how. hearing.rs
//! puts them into the scene.

use std::collections::{HashMap, HashSet};

use crate::{
    cues::{Cue, CueKind, CueNode, MOST_DEEP, OUTPUT, Values},
    document::Document,
    made::AGAIN,
    sounds::CLEAR,
};

/// How many nodes of a cue play at the same time. One that is heard through two others counts twice.
pub const MOST_RUNS: usize = 1000;

/// What a cue remembers from one time to the next: what a node chose last, by the sound and the node.
pub type Memory = HashMap<(u32, u32), usize>;

/// What changes how everything behind a node is heard.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Change {
    pub volume: f32,
    pub pitch: f32,
    /// The lowest and the highest tone that are left, in hertz.
    pub low: f32,
    pub high: f32,
    /// Another attenuation than that of the cue.
    pub attenuation: Option<u32>,
    pub doppler: f32,
}

impl Change {
    pub const NONE: Self = Self {
        volume: 1.0,
        pitch: 1.0,
        low: 0.0,
        high: CLEAR,
        attenuation: None,
        doppler: 0.0,
    };
}

/// One of the sounds of a cue that are heard now.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Part {
    /// A new one for every start, for `Speakers`.
    pub number: u64,
    pub sound: u32,
    /// Where it goes on if it doesn't play, in seconds of its file.
    pub from: f32,
    pub repeats: bool,
    pub change: Change,
}

/// What a cue needs to know.
pub struct Around<'a> {
    /// How many more nodes may play. A node can be in the way of many others, so that without an end to
    /// it, a few nodes would be thousands of sounds.
    pub room: usize,
    /// How many play.
    pub runs: usize,
    /// The cue played before this moment.
    pub again: bool,
    pub document: &'a Document,
    /// Since the last time, in seconds.
    pub passed: f32,
    /// From the camera, in meters.
    pub distance: f32,
    pub values: &'a Values,
    /// If a sound with this number came to its end, and how far it is.
    pub is_over: &'a dyn Fn(u64) -> bool,
    pub position: &'a dyn Fn(u64) -> Option<f32>,
    pub memory: &'a mut Memory,
    /// The last number that was given to a sound.
    pub last: &'a mut u64,
}

impl Around<'_> {
    fn new_number(&mut self) -> u64 {
        *self.last += 1;
        *self.last
    }

    /// From 0 to 1, and another one each time.
    fn chance(&mut self) -> f32 {
        chance(self.new_number())
    }

    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.chance()
    }
}

/// From 0 to 1, and very different for numbers that are alike.
pub fn chance(number: u64) -> f32 {
    // SplitMix64.
    let mut mixed = number.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((mixed ^ (mixed >> 31)) >> 40) as f32 / (1u32 << 24) as f32
}

/// A node that plays.
#[derive(Debug)]
struct Run {
    /// The cue that it is in, and its id there.
    place: (u32, u32),
    act: Act,
}

#[derive(Debug)]
enum Act {
    Sound {
        number: u64,
        sound: u32,
        from: f32,
    },
    /// All of them together, each with its own number.
    Mix(Vec<(usize, Option<Run>)>),
    Blend(Vec<(usize, Option<Run>)>),
    /// Which input plays, until all had their turn.
    Series(usize, Option<Box<Run>>),
    Delay(f32, Option<Box<Run>>),
    /// How many times are left. Nothing if it has no end.
    Loop(Option<u32>, Option<Box<Run>>),
    Fade(f32, Box<Run>),
    /// Through a node that changes it or chose it.
    Changed(Change, Box<Run>),
}

/// A cue that plays.
#[derive(Debug, Default)]
pub struct Playback {
    run: Option<Run>,
    has_started: bool,
    /// How many nodes play.
    runs: usize,
    /// The nodes that are heard now, each with the cue that it is in.
    pub seen: HashSet<(u32, u32)>,
}

fn cue_of(document: &Document, sound: u32) -> Option<&Cue> {
    document.sound(sound)?.cue.as_ref()
}

fn node_of(document: &Document, place: (u32, u32)) -> Option<&CueNode> {
    cue_of(document, place.0)?.node(place.1)
}

impl Playback {
    /// Goes on, and adds what is heard to `parts`. Returns false once it is over.
    pub fn go_on(
        &mut self,
        sound: u32,
        repeats: bool,
        around: &mut Around,
        parts: &mut Vec<Part>,
    ) -> bool {
        self.seen.clear();
        around.room = MOST_RUNS.saturating_sub(self.runs);
        around.runs = 0;
        around.again = self.has_started;
        if !self.has_started {
            self.has_started = true;
            self.run = start((sound, OUTPUT), 0, around);
        }
        let alive = &mut self.runs;
        let mut step = |run: &mut Option<Run>, around: &mut Around| {
            let Some(known) = run else { return false };
            let plays = known.go_on(Change::NONE, 0, around, parts, &mut self.seen);
            *alive = around.runs;
            if !plays {
                *run = None;
            }
            plays
        };
        if step(&mut self.run, around) {
            return true;
        }
        if !repeats {
            return false;
        }
        self.run = start((sound, OUTPUT), 0, around);
        step(&mut self.run, around);
        // One with nothing in it tries again in the next frame.
        true
    }
}

fn start(place: (u32, u32), deep: usize, around: &mut Around) -> Option<Run> {
    around.room = around.room.checked_sub(1)?;
    let node = node_of(around.document, place)?.clone();
    let inputs: Vec<(usize, u32)> = (node.inputs.iter().enumerate())
        .filter_map(|(index, input)| Some((index, input.from?)))
        .collect();
    let first = inputs.first().copied();
    let begin = |around: &mut Around, id: u32| start((place.0, id), deep, around);
    let through = |change: Change, run: Option<Run>| Some(Act::Changed(change, run?.into()));
    let act = match node.kind {
        CueKind::Output { .. } => through(Change::NONE, begin(around, first?.1)),
        CueKind::Sound { sound } => {
            let sound = sound?;
            let known = around.document.sound(sound)?;
            if known.is_cue() {
                if deep >= MOST_DEEP {
                    return None;
                }
                let change = Change {
                    volume: known.volume,
                    pitch: known.pitch,
                    ..Change::NONE
                };
                through(change, start((sound, OUTPUT), deep + 1, around))
            } else {
                let number = around.new_number();
                Some(Act::Sound {
                    number,
                    sound,
                    from: if around.again { AGAIN } else { 0.0 },
                })
            }
        }
        CueKind::Random { no_repeat } => {
            let last = around.memory.get(&place).copied();
            let weight = |index: usize| node.inputs[index].value.max(0.0);
            let mut able = inputs;
            able.retain(|(index, _)| weight(*index) > 0.0);
            if no_repeat && able.len() > 1 {
                able.retain(|(index, _)| Some(*index) != last);
            }
            let all: f32 = able.iter().map(|(index, _)| weight(*index)).sum();
            let mut left = around.chance() * all;
            let chosen = able.iter().find(|(index, _)| {
                left -= weight(*index);
                left < 0.0
            });
            let (index, from) = *chosen.or(able.last())?;
            around.memory.insert(place, index);
            through(Change::NONE, begin(around, from))
        }
        CueKind::InOrder => {
            let last = around.memory.get(&place).copied();
            let next = inputs
                .iter()
                .find(|(index, _)| last.is_none_or(|last| *index > last));
            let (index, from) = *next.or(inputs.first())?;
            around.memory.insert(place, index);
            through(Change::NONE, begin(around, from))
        }
        CueKind::Switch => {
            let value = value_of(around, place.0, node.by).unwrap_or(0.0);
            let wanted = value.round().max(0.0) as usize;
            let from = node.inputs.get(wanted)?.from?;
            through(Change::NONE, begin(around, from))
        }
        CueKind::Mix | CueKind::Blend => {
            let all = inputs.into_iter();
            let all: Vec<_> = all
                .map(|(index, from)| (index, begin(around, from)))
                .collect();
            Some(match node.kind {
                CueKind::Mix => Act::Mix(all),
                _ => Act::Blend(all),
            })
        }
        CueKind::Delay { from, to } => {
            first?;
            Some(Act::Delay(around.between(from, to), None))
        }
        CueKind::Loop { times } => {
            let run = begin(around, first?.1);
            if times > 0 && run.is_none() {
                return None;
            }
            // One without an end waits, such as for a Switch that has nothing now.
            Some(Act::Loop(times.checked_sub(1), run.map(Box::new)))
        }
        CueKind::Series => {
            let (index, from) = first?;
            Some(Act::Series(index, begin(around, from).map(Box::new)))
        }
        CueKind::Vary { volume, pitch } => {
            let volume = around.between(-volume, volume);
            let change = Change {
                volume: 10f32.powf(volume / 20.0),
                pitch: 1.0 + around.between(-pitch, pitch),
                ..Change::NONE
            };
            through(change, begin(around, first?.1))
        }
        CueKind::Fade { .. } => Some(Act::Fade(0.0, begin(around, first?.1)?.into())),
        CueKind::Cut { .. } | CueKind::Attenuation { .. } | CueKind::Doppler { .. } => {
            through(Change::NONE, begin(around, first?.1))
        }
        CueKind::Parameter { .. } | CueKind::Comment { .. } | CueKind::Synth(_) => None,
    };
    Some(Run { place, act: act? })
}

/// What the parameter is that a node looks at.
fn value_of(around: &Around, cue: u32, by: Option<u32>) -> Option<f32> {
    let node = node_of(around.document, (cue, by?))?;
    Some(node.kind.value(around.values))
}

/// How loud each of the sounds of a Blend is, which are at these values. Between two of them, both are
/// heard, and together they are as loud as one.
fn blended(places: &[f32], value: f32, index: usize) -> f32 {
    let own = places[index];
    let others = places.iter().copied();
    let way = if value == own {
        1.0
    } else if value > own {
        let next = others.filter(|place| *place > own).min_by(f32::total_cmp);
        next.map_or(1.0, |next| 1.0 - (value - own) / (next - own))
    } else {
        let before = others.filter(|place| *place < own).max_by(f32::total_cmp);
        before.map_or(1.0, |before| 1.0 - (own - value) / (own - before))
    };
    (way.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2).sin()
}

impl Run {
    /// Adds what is heard. Returns false once it is over.
    fn go_on(
        &mut self,
        mut change: Change,
        deep: usize,
        around: &mut Around,
        parts: &mut Vec<Part>,
        seen: &mut HashSet<(u32, u32)>,
    ) -> bool {
        around.runs += 1;
        // It was deleted while it plays.
        let Some(node) = node_of(around.document, self.place) else {
            return false;
        };
        let (cue, passed) = (self.place.0, around.passed);
        let before = parts.len();
        let plays = match &mut self.act {
            Act::Sound {
                number,
                sound,
                from,
            } => {
                let known = around.document.sound(*sound);
                let Some(known) = known.filter(|_| !(around.is_over)(*number)) else {
                    return false;
                };
                *from = (around.position)(*number).unwrap_or(*from);
                change.volume *= known.volume;
                change.pitch *= known.pitch;
                parts.push(Part {
                    number: *number,
                    sound: *sound,
                    from: *from,
                    repeats: known.repeats,
                    change,
                });
                true
            }
            Act::Mix(all) => {
                for (index, run) in all.iter_mut() {
                    let volume = node.inputs.get(*index).map_or(0.0, |input| input.value);
                    let own = Change {
                        volume: change.volume * volume,
                        ..change
                    };
                    if !(run.as_mut()).is_some_and(|run| run.go_on(own, deep, around, parts, seen))
                    {
                        *run = None;
                    }
                }
                all.iter().any(|(_, run)| run.is_some())
            }
            Act::Blend(all) => {
                let value = value_of(around, cue, node.by).unwrap_or(around.distance);
                let places: Vec<_> = (all.iter())
                    .map(|(index, _)| node.inputs.get(*index).map_or(0.0, |input| input.value))
                    .collect();
                for (place, (_, run)) in all.iter_mut().enumerate() {
                    let own = Change {
                        volume: change.volume * blended(&places, value, place),
                        ..change
                    };
                    // Also the silent ones, so that they are at the right place later.
                    if !(run.as_mut()).is_some_and(|run| run.go_on(own, deep, around, parts, seen))
                    {
                        *run = None;
                    }
                }
                all.iter().any(|(_, run)| run.is_some())
            }
            Act::Series(index, run) => loop {
                let plays =
                    (run.as_mut()).is_some_and(|run| run.go_on(change, deep, around, parts, seen));
                if plays {
                    break true;
                }
                let inputs = node.inputs.iter().enumerate().skip(*index + 1);
                let mut next = inputs.filter_map(|(index, input)| Some((index, input.from?)));
                let Some((next, from)) = next.next() else {
                    break false;
                };
                *index = next;
                *run = start((cue, from), deep, around).map(Box::new);
            },
            Act::Delay(left, run) => {
                *left -= passed;
                match run {
                    _ if *left > 0.0 => {
                        seen.insert(self.place);
                        true
                    }
                    Some(run) => run.go_on(change, deep, around, parts, seen),
                    None => {
                        let from = node.inputs.first().and_then(|input| input.from);
                        *run = from.and_then(|from| start((cue, from), deep, around).map(Box::new));
                        (run.as_mut())
                            .is_some_and(|run| run.go_on(change, deep, around, parts, seen))
                    }
                }
            }
            Act::Loop(left, run) => {
                let plays =
                    (run.as_mut()).is_some_and(|run| run.go_on(change, deep, around, parts, seen));
                if plays {
                    true
                } else if *left == Some(0) {
                    false
                } else {
                    *left = left.map(|left| left - 1);
                    let from = node.inputs.first().and_then(|input| input.from);
                    *run = from.and_then(|from| start((cue, from), deep, around).map(Box::new));
                    if let Some(run) = run {
                        // What is over at once gets its next turn in the next frame.
                        run.go_on(change, deep, around, parts, seen);
                    }
                    run.is_some() || left.is_none() && from.is_some()
                }
            }
            Act::Fade(age, run) => {
                let CueKind::Fade { rises, hold, out } = node.kind else {
                    return false;
                };
                *age += passed;
                change.volume *= (*age / rises.max(1e-3)).min(1.0);
                let after = *age - rises - hold;
                let ends = hold > 0.0;
                if ends {
                    change.volume *= 1.0 - (after / out.max(1e-3)).clamp(0.0, 1.0);
                }
                !(ends && after >= out) && run.go_on(change, deep, around, parts, seen)
            }
            Act::Changed(own, run) => {
                change.volume *= own.volume;
                change.pitch *= own.pitch;
                // These can be changed while it plays.
                match node.kind {
                    CueKind::Output { volume, pitch } => {
                        change.volume *= volume;
                        change.pitch *= pitch;
                    }
                    CueKind::Cut { low, high } => {
                        change.low = change.low.max(low);
                        change.high = change.high.min(high);
                    }
                    CueKind::Attenuation { attenuation } => {
                        // The one closest to the sound counts.
                        change.attenuation = attenuation.or(change.attenuation);
                    }
                    CueKind::Doppler { amount } => change.doppler += amount,
                    _ => {}
                }
                run.go_on(change, deep, around, parts, seen)
            }
        };
        if plays && parts.len() > before {
            seen.insert(self.place);
            seen.extend(node.by.map(|by| (cue, by)));
        }
        plays
    }
}

/// How long a sound takes, as far as that can be known: a cue takes its longest way. Nothing if it has no
/// end by itself.
pub fn length(document: &Document, sound: u32, of_file: &mut dyn FnMut(u32) -> f32) -> Option<f32> {
    length_of(document, sound, 0, of_file, &mut HashMap::new())
}

/// How long the nodes take that were already looked at, by the cue and the node.
type Lengths = HashMap<(u32, u32), Option<f32>>;

fn length_of(
    document: &Document,
    sound: u32,
    deep: usize,
    of_file: &mut dyn FnMut(u32) -> f32,
    lengths: &mut Lengths,
) -> Option<f32> {
    let Some(known) = document.sound(sound) else {
        return Some(0.0);
    };
    if known.repeats {
        return None;
    }
    let all = match &known.cue {
        None => match &known.music {
            Some(music) => music.lasts()?,
            None => of_file(sound),
        },
        Some(synth) if synth.is_synth() => synth.lasts(of_file)?,
        Some(_) if deep > MOST_DEEP => 0.0,
        Some(cue) => node_length(document, (sound, cue), OUTPUT, deep, of_file, lengths)?,
    };
    Some(all / known.pitch.max(0.01))
}

fn node_length(
    document: &Document,
    (place, cue): (u32, &Cue),
    id: u32,
    deep: usize,
    of_file: &mut dyn FnMut(u32) -> f32,
    known: &mut Lengths,
) -> Option<f32> {
    if let Some(length) = known.get(&(place, id)) {
        return *length;
    }
    let length = new_length(document, (place, cue), id, deep, of_file, known);
    known.insert((place, id), length);
    length
}

fn new_length(
    document: &Document,
    (place, cue): (u32, &Cue),
    id: u32,
    deep: usize,
    of_file: &mut dyn FnMut(u32) -> f32,
    known: &mut Lengths,
) -> Option<f32> {
    let Some(node) = cue.node(id) else {
        return Some(0.0);
    };
    if let CueKind::Sound { sound } = node.kind {
        return match sound {
            Some(sound) => length_of(document, sound, deep + 1, of_file, known),
            None => Some(0.0),
        };
    }
    // Those without an end count only once it is clear that nothing ends them.
    let inputs = node.inputs.iter().filter_map(|input| input.from);
    let lengths: Vec<_> = inputs
        .map(|id| node_length(document, (place, cue), id, deep, of_file, known))
        .collect();
    let most = (lengths.iter()).try_fold(0f32, |most, length| Some(most.max((*length)?)));
    match node.kind {
        CueKind::Fade { rises, hold, out } if hold > 0.0 => {
            let all = rises + hold + out;
            Some(most.map_or(all, |most| most.min(all)))
        }
        CueKind::Series => lengths.into_iter().sum(),
        CueKind::Loop { times: 0 } if !lengths.is_empty() => None,
        CueKind::Loop { times } => Some(most? * times as f32),
        CueKind::Delay { to, .. } => Some(most? + to),
        CueKind::Output { pitch, .. } => Some(most? / pitch.max(0.01)),
        _ => most,
    }
}

/// How much higher a sound is that gets closer with this speed, in meters per second.
pub fn doppler(speed: f32, amount: f32) -> f32 {
    /// Of sound in air.
    const SOUND: f32 = 343.0;
    let speed = (speed * amount).clamp(-SOUND, SOUND * 0.75);
    SOUND / (SOUND - speed)
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, sync::Arc};

    use super::*;
    use crate::{
        cues::{Value, word},
        sounds::SoundAsset,
    };

    /// Three files that take one, two and three seconds, and a cue.
    struct Test {
        document: Document,
        playback: Playback,
        values: Values,
        memory: Memory,
        last: u64,
        distance: f32,
        /// When each sound started.
        started: HashMap<u64, (u32, f32)>,
        time: f32,
    }

    const CUE: u32 = 9;

    fn asset(id: u32, file: &str, cue: Option<Cue>) -> Arc<SoundAsset> {
        let text = format!(r#"{{"id": {id}, "name": "{id}"}}"#);
        let mut asset: SoundAsset = serde_json::from_str(&text).unwrap();
        (asset.cue, asset.file) = (cue, PathBuf::from(file));
        Arc::new(asset)
    }

    impl Test {
        fn new(cue: Cue) -> Self {
            let mut document = Document::default();
            document.sounds = (1..=3).map(|id| asset(id, "a.ogg", None)).collect();
            document.sounds.push(asset(CUE, "", Some(cue)));
            document.check_sounds().unwrap();
            Self {
                document,
                playback: Playback::default(),
                values: Values::new(),
                memory: Memory::new(),
                last: 0,
                distance: 0.0,
                started: HashMap::new(),
                time: 0.0,
            }
        }

        /// What is heard in the next tenth of a second, or nothing if it is over.
        fn step(&mut self) -> Option<Vec<Part>> {
            self.time += 0.1;
            let (time, started) = (self.time, &self.started);
            let mut parts = Vec::new();
            let mut around = Around {
                room: 0,
                runs: 0,
                again: false,
                document: &self.document,
                passed: 0.1,
                distance: self.distance,
                values: &self.values,
                is_over: &|number| {
                    let known = started.get(&number);
                    known.is_some_and(|(sound, start)| time - start > *sound as f32 - 0.01)
                },
                position: &|_| None,
                memory: &mut self.memory,
                last: &mut self.last,
            };
            let plays = self.playback.go_on(CUE, false, &mut around, &mut parts);
            for part in &parts {
                let new = (part.sound, self.time);
                self.started.entry(part.number).or_insert(new);
            }
            plays.then_some(parts)
        }

        /// The sounds that start until it is over, and when.
        fn all(&mut self) -> Vec<(u32, f32)> {
            self.playback = Playback::default();
            (self.time, self.started) = (-0.1, HashMap::new());
            while self.time < 30.0 && self.step().is_some() {}
            let mut all: Vec<_> = self.started.iter().collect();
            all.sort_by_key(|(number, _)| **number);
            let all = all.into_iter();
            all.map(|(_, (sound, start))| (*sound, (start * 10.0).round() / 10.0))
                .collect()
        }

        fn cue(&mut self) -> &mut Cue {
            let asset = self
                .document
                .sounds
                .iter_mut()
                .find(|known| known.id == CUE);
            Arc::make_mut(asset.unwrap()).cue.as_mut().unwrap()
        }

        fn length(&self) -> Option<f32> {
            length(&self.document, CUE, &mut |sound| sound as f32)
        }
    }

    /// The three sounds go into this node, and that into the output.
    fn all_into(kind: CueKind) -> Test {
        let mut cue = Cue::of_sounds(&[1, 2, 3]);
        let node = cue.nodes[0].inputs[0].from.unwrap();
        cue.node_mut(node).unwrap().kind = kind;
        Test::new(cue)
    }

    /// The first sound goes through these, the last of which is the closest to the output.
    fn through(kinds: Vec<CueKind>) -> Test {
        let mut cue = Cue::of_sounds(&[1]);
        let mut last = cue.nodes[1].id;
        for kind in kinds {
            let node = cue.add(kind, [0.0; 2]).unwrap();
            cue.connect(node, 0, Some(last)).unwrap();
            last = node;
        }
        cue.connect(OUTPUT, 0, Some(last)).unwrap();
        Test::new(cue)
    }

    #[test]
    fn random_never_repeats_and_weights_count() {
        let mut test = all_into(CueKind::Random { no_repeat: true });
        let all: Vec<_> = (0..200).map(|_| test.all()[0].0).collect();
        assert!(all.windows(2).all(|pair| pair[0] != pair[1]));
        for sound in 1..=3 {
            assert!(all.iter().filter(|known| **known == sound).count() > 40);
        }
        let node = test.cue().nodes[4].id;
        let node = test.cue().node_mut(node).unwrap();
        node.kind = CueKind::Random { no_repeat: false };
        (node.inputs[0].value, node.inputs[1].value) = (0.0, 0.1);
        let all: Vec<_> = (0..400).map(|_| test.all()[0].0).collect();
        let second = all.iter().filter(|known| **known == 2).count();
        assert!(!all.contains(&1) && (15..70).contains(&second), "{second}");
    }

    #[test]
    fn they_play_in_order_together_and_one_after_another() {
        let mut test = all_into(CueKind::InOrder);
        let all: Vec<_> = (0..4).map(|_| test.all()[0].0).collect();
        assert_eq!(all, [1, 2, 3, 1]);
        let mut test = all_into(CueKind::Mix);
        assert_eq!(test.all(), [(1, 0.0), (2, 0.0), (3, 0.0)]);
        let mut test = all_into(CueKind::Series);
        assert_eq!(test.all(), [(1, 0.0), (2, 1.0), (3, 3.0)]);
        assert!((test.time - 6.0).abs() < 0.15, "{}", test.time);
        assert_eq!(test.length(), Some(6.0));
    }

    #[test]
    fn a_loop_chooses_again_and_a_delay_waits() {
        let delay = CueKind::Delay { from: 0.5, to: 0.5 };
        let mut test = through(vec![delay, CueKind::Loop { times: 3 }]);
        let starts = test.all();
        for (known, expected) in starts.iter().zip([0.5, 2.0, 3.5]) {
            assert!((known.1 - expected).abs() < 0.35, "{starts:?}");
        }
        assert_eq!((starts.len(), test.length()), (3, Some(4.5)));
        let mut test = through(vec![CueKind::Loop { times: 0 }]);
        assert!(test.all().len() > 25);
        assert_eq!(test.length(), None);
        // An end of its own ends also that.
        let fade = CueKind::Fade {
            rises: 1.0,
            hold: 1.0,
            out: 2.0,
        };
        let mut test = through(vec![CueKind::Loop { times: 0 }, fade]);
        test.all();
        assert!((test.time - 4.0).abs() < 0.25, "{}", test.time);
        assert_eq!(test.length(), Some(4.0));
    }

    #[test]
    fn nodes_change_how_it_is_heard() {
        let cut = |low, high| CueKind::Cut { low, high };
        let mut test = through(vec![
            cut(100.0, 5000.0),
            CueKind::Doppler { amount: 2.0 },
            CueKind::Attenuation { attenuation: None },
            cut(20.0, 2000.0),
        ]);
        test.cue().nodes[0].kind = CueKind::Output {
            volume: 0.5,
            pitch: 2.0,
        };
        let change = test.step().unwrap()[0].change;
        let expected = Change {
            volume: 0.5,
            pitch: 2.0,
            low: 100.0,
            high: 2000.0,
            attenuation: None,
            doppler: 2.0,
        };
        assert_eq!(change, expected);
        let mut test = through(vec![CueKind::Vary {
            volume: 6.0,
            pitch: 0.1,
        }]);
        let mut pitches = Vec::new();
        for _ in 0..50 {
            test.playback = Playback::default();
            let change = test.step().unwrap()[0].change;
            assert!((0.5..2.0).contains(&change.volume));
            assert!((0.9..=1.1).contains(&change.pitch));
            pitches.push(change.pitch);
        }
        assert!(pitches.iter().any(|pitch| *pitch < 0.95));
        assert!(pitches.iter().any(|pitch| *pitch > 1.05));
    }

    #[test]
    fn a_blend_follows_the_distance_or_a_parameter() {
        let mut test = all_into(CueKind::Blend);
        let node = test.cue().nodes[4].id;
        for (index, at) in [0.0, 10.0, 30.0].into_iter().enumerate() {
            test.cue().node_mut(node).unwrap().inputs[index].value = at;
        }
        let loud = |test: &mut Test| {
            let parts = test.step().unwrap();
            [0, 1, 2].map(|index| (parts[index].change.volume * 100.0).round())
        };
        assert_eq!(loud(&mut test), [100.0, 0.0, 0.0]);
        test.distance = 5.0;
        assert_eq!(loud(&mut test), [71.0, 71.0, 0.0]);
        test.distance = 99.0;
        assert_eq!(loud(&mut test), [0.0, 0.0, 100.0]);
        let speed = CueKind::Parameter {
            name: "Speed".into(),
            choices: Vec::new(),
            value: 10.0,
            limits: None,
        };
        let speed = test.cue().add(speed, [0.0; 2]).unwrap();
        test.cue().connect_by(node, Some(speed)).unwrap();
        assert_eq!(loud(&mut test), [0.0, 100.0, 0.0]);
        test.values.insert(word("speed"), Value::Number(0.0));
        assert_eq!(loud(&mut test), [100.0, 0.0, 0.0]);
        assert!(test.playback.seen.contains(&(CUE, speed)));
    }

    #[test]
    fn a_cue_plays_in_another_but_never_in_itself() {
        let mut test = through(vec![CueKind::Delay { from: 0.2, to: 0.2 }]);
        let inner = Cue::of_sounds(&[10]);
        test.document
            .sounds
            .push(asset(10, "", Some(Cue::of_sounds(&[2]))));
        *test.cue() = inner.clone();
        test.document.check_sounds().unwrap();
        assert_eq!(test.all(), [(2, 0.0)]);
        // Each in the other.
        let other = Arc::make_mut(test.document.sounds.last_mut().unwrap());
        other.cue = Some(Cue::of_sounds(&[CUE]));
        assert!(test.document.check_sounds().is_err());
        // Even then, nothing hangs.
        assert!(test.all().is_empty());
    }

    #[test]
    fn a_cue_with_nothing_in_it_is_over_at_once() {
        let mut test = Test::new(Cue::default());
        assert!(test.step().is_none());
        for kind in CueKind::all() {
            let mut cue = Cue::default();
            let node = cue.add(kind.clone(), [0.0; 2]).unwrap();
            if cue.connect(OUTPUT, 0, Some(node)).is_ok() {
                assert!(Test::new(cue).step().is_none(), "{kind:?}");
            }
        }
    }

    #[test]
    fn what_comes_closer_is_higher() {
        assert_eq!(doppler(0.0, 1.0), 1.0);
        assert!(doppler(34.3, 1.0) > 1.1 && doppler(-34.3, 1.0) < 0.92);
        assert_eq!(doppler(50.0, 0.0), 1.0);
    }

    #[test]
    fn a_node_that_many_get_has_an_end() {
        let mut cue = Cue::of_sounds(&[1]);
        let mut from = cue.nodes[0].inputs[0].from;
        for _ in 0..60 {
            let mix = cue.add(CueKind::Mix, [0.0; 2]).unwrap();
            let inputs = &mut cue.node_mut(mix).unwrap().inputs;
            inputs.resize(2, crate::cues::CueInput::EMPTY);
            cue.connect(mix, 0, from).unwrap();
            cue.connect(mix, 1, from).unwrap();
            from = Some(mix);
        }
        cue.connect(OUTPUT, 0, from).unwrap();
        let mut test = Test::new(cue);
        assert_eq!(length(&test.document, CUE, &mut |_| 2.0), Some(2.0));
        for _ in 0..5 {
            let count = test.step().unwrap().len();
            assert!((100..MOST_RUNS).contains(&count), "{count}");
        }
    }

    #[test]
    fn a_loop_waits_for_a_switch_that_has_nothing() {
        let mut cue = Cue::of_sounds(&[1]);
        let sound = cue.nodes[0].inputs[0].from;
        let ground = CueKind::Parameter {
            name: "Ground".into(),
            choices: vec!["Stone".into(), "Grass".into()],
            value: 0.0,
            limits: None,
        };
        let ground = cue.add(ground, [0.0; 2]);
        let switch = cue.add(CueKind::Switch, [0.0; 2]).unwrap();
        cue.connect_by(switch, ground).unwrap();
        cue.connect(switch, 1, sound).unwrap();
        let again = cue.add(CueKind::Loop { times: 0 }, [0.0; 2]).unwrap();
        cue.connect(again, 0, Some(switch)).unwrap();
        cue.connect(OUTPUT, 0, Some(again)).unwrap();
        let mut test = Test::new(cue);
        assert_eq!(test.step().unwrap().len(), 0);
        (test.values).insert(word("Ground"), Value::Word(word("grass")));
        assert_eq!(test.step().unwrap().len(), 1);
        test.values.clear();
        for _ in 0..15 {
            test.step().unwrap();
        }
        assert_eq!(test.step().unwrap().len(), 0);
    }
}
