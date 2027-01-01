//! Synths: graphs that compute a sound while it plays, such as the engine of a car that gets higher with
//! its speed. They are kept and edited as Sound Cues are, with the nodes that are here.
//! synth_player.rs computes them.

use serde::{Deserialize, Serialize};

use crate::{
    cues::{Cue, CueInput, CueKind, CueNode, KindFacts, OUTPUT, VALUE, Values, word},
    sounds::{PITCH, VOLUME},
};

/// The longest time between a sound and its echo, in seconds.
pub const LONGEST_DELAY: f32 = 2.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Sine,
    Triangle,
    Saw,
    Square,
}

impl Shape {
    pub const ALL: [Self; 4] = [Self::Sine, Self::Triangle, Self::Saw, Self::Square];

    /// Where the wave is at a part of its way, which goes from 0 to 1.
    pub fn at(self, way: f32) -> f32 {
        match self {
            Self::Sine => (way * std::f32::consts::TAU).sin(),
            Self::Triangle => 1.0 - 4.0 * ((way + 0.75).fract() - 0.5).abs(),
            Self::Saw => way * 2.0 - 1.0,
            Self::Square if way < 0.5 => 1.0,
            Self::Square => -1.0,
        }
    }
}

/// What a filter leaves of a sound.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Keeps {
    Low,
    High,
    Band,
}

impl Keeps {
    pub const ALL: [Self; 3] = [Self::Low, Self::High, Self::Band];
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "make", rename_all = "snake_case")]
pub enum SynthKind {
    Output,
    Wave {
        shape: Shape,
    },
    Noise,
    /// A file of the assets.
    Sound {
        sound: Option<u32>,
        repeats: bool,
    },
    Envelope,
    SlowWave,
    /// Starts envelopes and others again. Scripts do it by its name.
    Trigger {
        name: String,
    },
    Random,
    Filter {
        keeps: Keeps,
    },
    Delay,
    Distort,
    Mix,
    Multiply,
    Add,
    MapRange,
}

/// What a line of a node can be.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Takes {
    Sound,
    /// A number, or what makes it move.
    Number,
    /// What starts it again. Without a wire, it starts only once.
    Start,
    /// A number that nothing can be connected to.
    Fixed,
}

/// A line of a node, which is one of its inputs.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Line {
    pub name: &'static str,
    pub hint: &'static str,
    pub takes: Takes,
    pub usual: f32,
    pub limits: [f32; 2],
    pub unit: &'static str,
    /// Small values have more room in the bar.
    pub fine: bool,
}

const SOUND: Line = Line {
    name: "Sound",
    hint: "",
    takes: Takes::Sound,
    usual: 0.0,
    limits: [0.0, 0.0],
    unit: "",
    fine: false,
};
const START: Line = Line {
    name: "Start",
    hint: "Each time this goes up over 0.5, it starts again. Without a wire, it starts once",
    takes: Takes::Start,
    ..SOUND
};
const PART: Line = Line {
    takes: Takes::Number,
    limits: [0.0, 1.0],
    ..SOUND
};
const ANY: Line = Line {
    takes: Takes::Number,
    limits: VALUE,
    ..SOUND
};
const LOUD: Line = Line {
    name: "Volume",
    hint: "How loud it is, where 1 is as loud as it can be without others",
    usual: 0.5,
    ..PART
};
const TIME: Line = Line {
    takes: Takes::Fixed,
    limits: [0.0, 60.0],
    unit: " s",
    fine: true,
    ..SOUND
};

const OF_OUTPUT: &[Line] = &[
    SOUND,
    Line {
        hint: "1 is as loud as the nodes make it",
        usual: 0.8,
        limits: VOLUME,
        fine: true,
        ..LOUD
    },
];
const OF_WAVE: &[Line] = &[
    Line {
        name: "Pitch",
        hint: "How high the tone is. 440 Hz is the A that orchestras tune to",
        takes: Takes::Number,
        usual: 220.0,
        limits: [1.0, 20_000.0],
        unit: " Hz",
        fine: true,
    },
    LOUD,
];
const OF_NOISE: &[Line] = &[LOUD];
const OF_SOUND: &[Line] = &[
    START,
    Line {
        usual: 1.0,
        limits: VOLUME,
        fine: true,
        ..LOUD
    },
    Line {
        name: "Pitch",
        hint: "2 is twice as fast, and an octave higher",
        takes: Takes::Number,
        usual: 1.0,
        limits: PITCH,
        unit: "",
        fine: true,
    },
];
const OF_ENVELOPE: &[Line] = &[
    Line {
        hint: "What gets loud and silent. Without a wire, the envelope itself goes on as a number from 0 to 1",
        ..SOUND
    },
    START,
    Line {
        name: "Rise",
        hint: "How long it takes to get loud",
        usual: 0.01,
        ..TIME
    },
    Line {
        name: "Hold",
        hint: "How long it stays loud",
        ..TIME
    },
    Line {
        name: "Fall",
        hint: "How long it takes to get silent",
        usual: 0.4,
        ..TIME
    },
];
const LOW: Line = Line {
    name: "Low",
    hint: "The lowest number that it gives",
    takes: Takes::Fixed,
    ..ANY
};
const HIGH: Line = Line {
    name: "High",
    hint: "The highest number that it gives",
    usual: 1.0,
    ..LOW
};
const OF_SLOW_WAVE: &[Line] = &[
    Line {
        name: "Per Second",
        hint: "How often it goes up and down in a second",
        usual: 2.0,
        limits: [0.01, 50.0],
        fine: true,
        ..PART
    },
    LOW,
    HIGH,
];
const OF_TRIGGER: &[Line] = &[Line {
    name: "Every",
    hint: "How long it waits before the next time. At 0, only scripts start it",
    takes: Takes::Number,
    usual: 0.5,
    ..TIME
}];
const OF_RANDOM: &[Line] = &[START, LOW, HIGH];
const OF_FILTER: &[Line] = &[
    SOUND,
    Line {
        name: "Cutoff",
        hint: "The tone where it begins to take something away",
        takes: Takes::Number,
        usual: 1200.0,
        limits: [20.0, 20_000.0],
        unit: " Hz",
        fine: true,
    },
    Line {
        name: "Peak",
        hint: "How much louder the tones close to the cutoff get",
        ..PART
    },
];
const OF_DELAY: &[Line] = &[
    SOUND,
    Line {
        name: "Time",
        hint: "How long it takes until the sound comes again",
        takes: Takes::Number,
        usual: 0.25,
        limits: [0.001, LONGEST_DELAY],
        unit: " s",
        fine: true,
    },
    Line {
        name: "Echo",
        hint: "How loud it comes again. Each time after that, it is softer by the same amount",
        usual: 0.4,
        limits: [0.0, 0.95],
        ..PART
    },
];
const OF_DISTORT: &[Line] = &[
    SOUND,
    Line {
        name: "Amount",
        hint: "How rough it gets",
        usual: 0.4,
        ..PART
    },
];
const OF_MULTIPLY: &[Line] = &[
    Line { name: "A", ..SOUND },
    Line {
        name: "B",
        usual: 1.0,
        ..ANY
    },
];
const OF_ADD: &[Line] = &[Line { name: "A", ..ANY }, Line { name: "B", ..ANY }];
const OF_RANGE: &[Line] = &[
    Line { name: "In", ..ANY },
    Line {
        name: "From",
        hint: "What comes in as this",
        takes: Takes::Fixed,
        ..ANY
    },
    Line {
        name: "From, High",
        hint: "What comes in as this",
        takes: Takes::Fixed,
        usual: 1.0,
        ..ANY
    },
    Line {
        name: "To",
        hint: "goes out as this",
        takes: Takes::Fixed,
        ..ANY
    },
    Line {
        name: "To, High",
        hint: "goes out as this",
        takes: Takes::Fixed,
        usual: 100.0,
        ..ANY
    },
];
impl SynthKind {
    /// One of each that can be added, in the order of the palette.
    pub fn all() -> Vec<Self> {
        vec![
            Self::Wave { shape: Shape::Saw },
            Self::Noise,
            Self::Sound {
                sound: None,
                repeats: false,
            },
            Self::Envelope,
            Self::SlowWave,
            Self::Trigger {
                name: "Trigger".into(),
            },
            Self::Random,
            Self::Filter { keeps: Keeps::Low },
            Self::Delay,
            Self::Distort,
            Self::Mix,
            Self::Multiply,
            Self::Add,
            Self::MapRange,
        ]
    }

    pub fn facts(&self) -> KindFacts {
        let (name, group, about) = match self {
            Self::Output => ("Output", "Output", "What is heard"),
            Self::Wave { .. } => (
                "Wave",
                "Sources",
                "Makes a tone. The shape says how sharp it sounds, and the pitch how high",
            ),
            Self::Noise => (
                "Noise",
                "Sources",
                "A hiss without a pitch, for wind, breath and rough engines",
            ),
            Self::Sound { .. } => ("Sound", "Sources", "Plays a sound file of the assets"),
            Self::Envelope => (
                "Envelope",
                "Shape",
                "Lets a sound rise and fall each time it starts",
            ),
            Self::SlowWave => (
                "Slow Wave",
                "Shape",
                "Goes up and down slowly, to make another number move",
            ),
            Self::Trigger { .. } => (
                "Trigger",
                "Shape",
                "Starts an Envelope, a Sound or a Random again: every so many seconds, and when a script \
                 calls hit with its name",
            ),
            Self::Random => (
                "Random",
                "Shape",
                "Another number by chance each time it starts",
            ),
            Self::Filter { .. } => (
                "Filter",
                "Change",
                "Keeps a part of the sound: what is below the cutoff, above it, or around it",
            ),
            Self::Delay => (
                "Delay",
                "Change",
                "Plays the sound again a moment later, as an echo",
            ),
            Self::Distort => ("Distort", "Change", "Pushes the sound until it is rough"),
            Self::Mix => ("Mix", "Change", "Plays its sounds together"),
            Self::Multiply => (
                "Multiply",
                "Change",
                "A times B. A number as B makes the sound louder and softer",
            ),
            Self::Add => ("Add", "Change", "A plus B, for numbers"),
            Self::MapRange => (
                "Map Range",
                "Change",
                "Turns a number of one range into one of another, such as a speed into hertz",
            ),
        };
        KindFacts { name, group, about }
    }

    /// Its lines. Mix has as many sounds as it is given, and so none of them here.
    pub fn lines(&self) -> &'static [Line] {
        match self {
            Self::Output => OF_OUTPUT,
            Self::Wave { .. } => OF_WAVE,
            Self::Noise => OF_NOISE,
            Self::Sound { .. } => OF_SOUND,
            Self::Envelope => OF_ENVELOPE,
            Self::SlowWave => OF_SLOW_WAVE,
            Self::Trigger { .. } => OF_TRIGGER,
            Self::Random => OF_RANDOM,
            Self::Filter { .. } => OF_FILTER,
            Self::Delay => OF_DELAY,
            Self::Distort => OF_DISTORT,
            Self::Mix => &[],
            Self::Multiply => OF_MULTIPLY,
            Self::Add => OF_ADD,
            Self::MapRange => OF_RANGE,
        }
    }

    /// The names of what can be chosen in it, and which one is.
    pub fn choices(&self) -> Option<(&'static str, &'static [&'static str], usize)> {
        Some(match self {
            Self::Wave { shape } => {
                let all = &["Sine", "Triangle", "Saw", "Square"];
                let place = Shape::ALL.iter().position(|known| known == shape);
                ("Shape", all, place?)
            }
            Self::Filter { keeps } => {
                let place = Keeps::ALL.iter().position(|known| known == keeps);
                ("Keeps", &["Low", "High", "Band"], place?)
            }
            Self::Sound { repeats, .. } => ("Plays", &["Once", "Repeats"], usize::from(*repeats)),
            _ => return None,
        })
    }

    pub fn choose(&mut self, place: usize) {
        match self {
            Self::Wave { shape } => *shape = Shape::ALL[place.min(3)],
            Self::Filter { keeps } => *keeps = Keeps::ALL[place.min(2)],
            Self::Sound { repeats, .. } => *repeats = place == 1,
            _ => {}
        }
    }

    /// What scripts call it.
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Trigger { name } => Some(name),
            _ => None,
        }
    }

    pub fn new_inputs(&self) -> Vec<CueInput> {
        match self {
            Self::Mix => vec![CueInput::EMPTY; 3],
            _ => {
                let lines = self.lines().iter();
                let inputs = lines.map(|line| CueInput {
                    from: None,
                    value: line.usual,
                });
                inputs.collect()
            }
        }
    }
}

/// For scripts that start a Trigger, so that it has no name of a parameter.
pub fn hit_word(name: &str) -> u64 {
    word(name) ^ 0x4849_5421
}

impl CueKind {
    pub fn synth(&self) -> Option<&SynthKind> {
        match self {
            Self::Synth(kind) => Some(kind),
            _ => None,
        }
    }
}

impl CueNode {
    /// The synth node that it is, with its id and inputs.
    pub fn made(&self) -> Option<(u32, &SynthKind, &[CueInput])> {
        Some((self.id, self.kind.synth()?, &self.inputs))
    }
}

impl Cue {
    /// An empty one.
    pub fn new_synth() -> Self {
        Self {
            nodes: vec![CueNode::new(
                OUTPUT,
                CueKind::Synth(SynthKind::Output),
                [0.0; 2],
            )],
        }
    }

    /// What a new one is: a tone that is heard at once.
    pub fn first_synth() -> Self {
        let mut new = Self::new_synth();
        let wave = new.add(
            CueKind::Synth(SynthKind::Wave {
                shape: Shape::Triangle,
            }),
            [0.0, 0.0],
        );
        new.nodes[0].at = [240.0, 0.0];
        new.nodes[0].inputs[0].from = wave;
        new
    }

    /// If it computes a sound, instead of playing others.
    pub fn is_synth(&self) -> bool {
        let output = self.node(OUTPUT);
        output.is_some_and(|node| node.kind == CueKind::Synth(SynthKind::Output))
    }

    /// If a wire from this node carries a sound. The others carry numbers.
    pub fn is_sound(&self, id: u32) -> bool {
        self.carries_sound(id, 0)
    }

    fn carries_sound(&self, id: u32, deep: usize) -> bool {
        let Some((_, kind, inputs)) = self.node(id).and_then(CueNode::made) else {
            return false;
        };
        let first = inputs.first().and_then(|input| input.from);
        match kind {
            SynthKind::Envelope | SynthKind::Multiply => first
                .is_some_and(|from| deep < self.nodes.len() && self.carries_sound(from, deep + 1)),
            SynthKind::SlowWave
            | SynthKind::Trigger { .. }
            | SynthKind::Random
            | SynthKind::Add
            | SynthKind::MapRange => false,
            _ => true,
        }
    }

    /// What a node gives while nothing plays, if that is always the same.
    pub fn still(&self, id: u32, values: &Values) -> Option<f32> {
        self.node_still(id, values, 0)
    }

    fn node_still(&self, id: u32, values: &Values, deep: usize) -> Option<f32> {
        let node = self.node(id).filter(|_| deep <= self.nodes.len())?;
        if let CueKind::Parameter { .. } = node.kind {
            return Some(node.kind.value(values));
        }
        let line = |place: usize| {
            let input = node.inputs.get(place)?;
            match input.from {
                Some(from) => self.node_still(from, values, deep + 1),
                None => Some(input.value),
            }
        };
        match node.kind.synth()? {
            SynthKind::Add => Some(line(0)? + line(1)?),
            SynthKind::Multiply if !self.is_sound(id) => Some(line(0)? * line(1)?),
            SynthKind::MapRange => Some(map_range([
                line(0)?,
                line(1)?,
                line(2)?,
                line(3)?,
                line(4)?,
            ])),
            _ => None,
        }
    }

    /// How long it takes until it is over by itself. Nothing if it never is.
    pub fn lasts(&self, of_file: &mut dyn FnMut(u32) -> f32) -> Option<f32> {
        let mut known = std::collections::HashMap::new();
        self.node_lasts(OUTPUT, of_file, &mut known)
    }

    fn node_lasts(
        &self,
        id: u32,
        of_file: &mut dyn FnMut(u32) -> f32,
        known: &mut std::collections::HashMap<u32, Option<f32>>,
    ) -> Option<f32> {
        if let Some(length) = known.get(&id) {
            return *length;
        }
        // Until it is known, for a file that was made by hand and has a circle.
        known.insert(id, Some(0.0));
        let node = self.node(id);
        let Some((_, kind, inputs)) = node.and_then(CueNode::made) else {
            // The number of a parameter is always there.
            let length = node.map_or(Some(0.0), |_| None);
            known.insert(id, length);
            return length;
        };
        let mut first = |of_file: &mut dyn FnMut(u32) -> f32| match inputs.first()?.from {
            Some(from) => self.node_lasts(from, of_file, known),
            None => Some(0.0),
        };
        let length = match kind {
            SynthKind::Sound { sound, repeats } => match (sound, inputs[0].from, repeats) {
                (None, ..) => Some(0.0),
                (_, Some(_), _) | (_, _, true) => None,
                (Some(sound), None, false) => {
                    let pitch = inputs[2].from.map_or(inputs[2].value, |_| 1.0);
                    Some(of_file(*sound) / pitch.max(0.01))
                }
            },
            SynthKind::Envelope => {
                let own = inputs[1].from.is_none();
                let own = own.then(|| inputs[2..5].iter().map(|input| input.value).sum::<f32>());
                let sound = match inputs[0].from {
                    Some(_) => first(of_file),
                    None => None,
                };
                shorter(own, sound)
            }
            SynthKind::Multiply => {
                let a = first(of_file);
                let b = inputs[1].from;
                let b = b.and_then(|from| self.node_lasts(from, of_file, known));
                shorter(a, b)
            }
            SynthKind::Output | SynthKind::Filter { .. } | SynthKind::Distort => first(of_file),
            SynthKind::Delay => {
                let (time, echo) = (inputs[1].value, inputs[2].value);
                first(of_file).map(|length| length + rings(time, echo))
            }
            SynthKind::Mix => {
                let mut most = Some(0f32);
                for from in inputs.iter().filter_map(|input| input.from) {
                    let length = self.node_lasts(from, of_file, known);
                    most = most.zip(length).map(|(most, length)| most.max(length));
                }
                most
            }
            _ => None,
        };
        known.insert(id, length);
        length
    }

    /// The names that scripts can hit.
    pub fn triggers(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().filter_map(|node| match &node.kind {
            CueKind::Synth(SynthKind::Trigger { name }) => Some(name.as_str()),
            _ => None,
        })
    }
}

/// Turns a number between two others into one between two more.
pub fn map_range([value, from, to, low, high]: [f32; 5]) -> f32 {
    let way = match to == from {
        true => f32::from(u8::from(value >= to)),
        false => ((value - from) / (to - from)).clamp(0.0, 1.0),
    };
    low + (high - low) * way
}

/// How long an echo is heard after its sound, in seconds.
pub fn rings(time: f32, echo: f32) -> f32 {
    /// What nobody hears any more.
    const SILENT: f32 = 0.001;
    match echo > SILENT {
        true => (time * (SILENT.ln() / echo.min(0.95).ln()).ceil()).min(60.0),
        false => 0.0,
    }
}

fn shorter(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Checks the numbers of a node.
pub fn check(kind: &SynthKind, inputs: &[CueInput]) -> Result<(), String> {
    if kind.name().is_some_and(|name| name.trim().is_empty()) {
        return Err("a trigger needs a name".into());
    }
    for (line, input) in kind.lines().iter().zip(inputs) {
        if line.takes == Takes::Fixed && input.from.is_some() {
            return Err(format!("nothing can be connected to {}", line.name));
        }
        let [low, high] = line.limits;
        if !(low..=high).contains(&input.value) {
            return Err(format!("{} should be from {low} to {high}", line.name));
        }
    }
    Ok(())
}
