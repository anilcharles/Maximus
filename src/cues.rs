//! Sound Cues: small graphs that say which sounds are heard when something plays, such as one of five
//! steps, a little higher or lower each time. A cue is a sound of the assets that has a graph instead
//! of a file, so everything that plays a sound can play one. cue_player.rs plays them, and
//! hearing.rs brings them into the scene.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{
    document::Document,
    material_editor::free_name,
    music::LEVEL,
    sounds::{Attenuation, PITCH, VOLUME},
    synth::{self, Line, SynthKind},
};

/// The id of the node with what is heard. It is always there.
pub const OUTPUT: u32 = 1;
pub const MOST_NODES: usize = 200;
/// How many sounds one node can take.
pub const MOST_INPUTS: usize = 16;
/// How deep cues can be in each other.
pub const MOST_DEEP: usize = 8;
/// The limits of the times and numbers of nodes.
pub const SECONDS: [f32; 2] = [0.0, 600.0];
/// How often a Loop plays. 0 is without an end.
pub const TIMES: [u32; 2] = [0, 1000];
/// In decibels, up and down.
pub const VARY_VOLUME: [f32; 2] = [0.0, 24.0];
/// A part of the pitch, up and down.
pub const VARY_PITCH: [f32; 2] = [0.0, 0.9];
/// In hertz.
pub const TONES: [f32; 2] = [20.0, 20_000.0];
/// How strong it is, where 1 is as in reality.
pub const DOPPLER: [f32; 2] = [0.0, 5.0];
/// The numbers that a parameter can have.
pub const VALUE: [f32; 2] = [-100_000.0, 100_000.0];

const PLAYS_ITSELF: &str = "A node can't play itself.";
const NO_BY: &str = "It doesn't look at a parameter.";

/// A graph of nodes. Their sounds go from the files to the output, and never in a circle.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Cue {
    pub nodes: Vec<CueNode>,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct CueNode {
    pub id: u32,
    /// Its corner in the graph.
    pub at: [f32; 2],
    #[serde(flatten)]
    pub kind: CueKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<CueInput>,
    /// The parameter that a Switch or a Blend looks at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<u32>,
    /// What a person calls it. Without one, it is called what it is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

/// A sound that a node takes.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct CueInput {
    /// The node that it comes from.
    pub from: Option<u32>,
    /// How often Random takes it, how loud it is in a Mix, or where a Blend has it, such as in meters.
    pub value: f32,
}

impl CueInput {
    pub const EMPTY: Self = Self {
        from: None,
        value: 1.0,
    };
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CueKind {
    Output {
        volume: f32,
        pitch: f32,
    },
    /// One of the assets, which can be another cue.
    Sound {
        sound: Option<u32>,
    },
    Random {
        /// Never the same twice in a row.
        no_repeat: bool,
    },
    InOrder,
    /// What fits a parameter. Without one, the first.
    Switch,
    /// From one to the next, by the distance or a parameter.
    Blend,
    Delay {
        from: f32,
        to: f32,
    },
    Loop {
        /// 0 is without an end.
        times: u32,
    },
    /// One after another.
    Series,
    Mix,
    Vary {
        volume: f32,
        pitch: f32,
    },
    Fade {
        #[serde(rename = "in")]
        rises: f32,
        /// How long it is loud after that. At 0, until it is over by itself.
        hold: f32,
        out: f32,
    },
    Cut {
        low: f32,
        high: f32,
    },
    Attenuation {
        attenuation: Option<u32>,
    },
    Doppler {
        amount: f32,
    },
    Parameter {
        name: String,
        /// The words that it can be. Without any, it is a number.
        choices: Vec<String>,
        /// What it is until a script says something else. The place of one of the choices, if it has any.
        value: f32,
        /// How low and how high scripts can set it. Without this, it can be any number.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limits: Option<[f32; 2]>,
    },
    /// A frame around other nodes, with its text in the label.
    Comment {
        size: [f32; 2],
    },
    /// Computes a sound. Only synths have these, and nothing else but parameters and comments.
    Synth(SynthKind),
}

/// A number of a kind of node, in the order in which they are shown.
pub struct Number {
    pub name: &'static str,
    pub hint: &'static str,
    pub limits: [f32; 2],
    /// Small values have more room on a bar.
    pub fine: bool,
    /// What is written before and after it.
    pub around: [&'static str; 2],
}

const LOUD: Number = Number {
    name: "Volume",
    hint: "1 is as loud as the sounds are",
    limits: VOLUME,
    fine: true,
    around: ["", ""],
};
const HIGH: Number = Number {
    name: "Pitch",
    hint: "2 is twice as fast, and an octave higher",
    limits: PITCH,
    fine: true,
    around: ["", ""],
};
const TIME: Number = Number {
    name: "",
    hint: "",
    limits: SECONDS,
    fine: true,
    around: ["", " s"],
};
const TONE: Number = Number {
    name: "",
    hint: "",
    limits: TONES,
    fine: true,
    around: ["", " Hz"],
};
const OF_OUTPUT: &[Number] = &[LOUD, HIGH];
const OF_DELAY: &[Number] = &[
    Number {
        name: "From",
        hint: "It waits at least as long",
        ..TIME
    },
    Number {
        name: "To",
        hint: "It waits at most as long",
        ..TIME
    },
];
const OF_LOOP: &[Number] = &[Number {
    name: "Times",
    hint: "How often it plays. At 0, until it is stopped",
    limits: [TIMES[0] as f32, TIMES[1] as f32],
    fine: true,
    around: ["", ""],
}];
const OF_VARY: &[Number] = &[
    Number {
        name: "Volume",
        hint: "How much louder or softer it gets at most, in decibels",
        limits: VARY_VOLUME,
        fine: false,
        around: ["±", " dB"],
    },
    Number {
        name: "Pitch",
        hint: "How much higher or lower it gets at most",
        limits: [VARY_PITCH[0] * 100.0, VARY_PITCH[1] * 100.0],
        fine: false,
        around: ["±", " %"],
    },
];
const OF_FADE: &[Number] = &[
    Number {
        name: "In",
        hint: "How long it takes to get loud",
        ..TIME
    },
    Number {
        name: "Hold",
        hint: "How long it is loud after that. At 0, until it is over by itself",
        ..TIME
    },
    Number {
        name: "Out",
        hint: "How long it takes to get silent after Hold",
        ..TIME
    },
];
const OF_CUT: &[Number] = &[
    Number {
        name: "Low Cut",
        hint: "Tones below this are taken away. 20 Hz leaves all of them",
        ..TONE
    },
    Number {
        name: "High Cut",
        hint: "Tones above this are taken away. 20000 Hz leaves all of them",
        ..TONE
    },
];
const OF_DOPPLER: &[Number] = &[Number {
    name: "Amount",
    hint: "1 is as in reality",
    limits: DOPPLER,
    fine: false,
    around: ["", ""],
}];
const OF_PARAMETER: &[Number] = &[Number {
    name: "Value",
    hint: "What it is until a script says something else",
    limits: VALUE,
    fine: false,
    around: ["", ""],
}];

/// How many sounds a kind of node takes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Takes {
    Nothing,
    One,
    Many,
    /// As many as a node of a synth has lines.
    Lines(&'static [Line]),
}

/// What the palette says about a kind of node, and the group that it is listed in.
pub struct KindFacts {
    pub name: &'static str,
    pub group: &'static str,
    pub about: &'static str,
}

impl CueKind {
    /// One of each that can be added, in the order of the palette.
    pub fn all() -> Vec<Self> {
        vec![
            Self::Sound { sound: None },
            Self::Random { no_repeat: true },
            Self::InOrder,
            Self::Switch,
            Self::Blend,
            Self::Delay { from: 0.0, to: 0.5 },
            Self::Loop { times: 0 },
            Self::Series,
            Self::Mix,
            Self::Vary {
                volume: 2.0,
                pitch: 0.08,
            },
            Self::Fade {
                rises: 0.5,
                hold: 0.0,
                out: 0.5,
            },
            Self::Cut {
                low: TONES[0],
                high: TONES[1],
            },
            Self::Attenuation { attenuation: None },
            Self::Doppler { amount: 1.0 },
            Self::Parameter {
                name: "Value".into(),
                choices: Vec::new(),
                value: 0.0,
                limits: None,
            },
        ]
    }

    pub fn facts(&self) -> KindFacts {
        let (name, group, about) = match self {
            Self::Output { .. } => ("Output", "Output", "What is heard"),
            Self::Sound { .. } => ("Sound", "Sounds", "A sound or another cue of the assets"),
            Self::Random { .. } => (
                "Random",
                "Choice",
                "Plays one of its sounds, by chance. One with more weight comes more often",
            ),
            Self::InOrder => (
                "In Order",
                "Choice",
                "Plays the next of its sounds each time",
            ),
            Self::Switch => (
                "Switch",
                "Choice",
                "Plays the sound that fits a parameter, such as the ground under the feet",
            ),
            Self::Blend => (
                "Blend",
                "Choice",
                "Goes from one sound to the next with the distance, or with a parameter",
            ),
            Self::Delay { .. } => (
                "Delay",
                "Timing",
                "Waits before it starts, for a time between the two",
            ),
            Self::Loop { .. } => (
                "Loop",
                "Timing",
                "Plays again when it is over, and chooses again each time",
            ),
            Self::Series => (
                "One After Another",
                "Timing",
                "Plays each of its sounds once the one before is over",
            ),
            Self::Mix => ("Mix", "Change", "Plays all of its sounds together"),
            Self::Vary { .. } => (
                "Vary",
                "Change",
                "A little louder or softer, and higher or lower, each time",
            ),
            Self::Fade { .. } => (
                "Fade",
                "Change",
                "Gets louder at its start, and softer after a while",
            ),
            Self::Cut { .. } => (
                "Low and High Cut",
                "Change",
                "Takes away deep tones below the one, and high tones above the other",
            ),
            Self::Attenuation { .. } => (
                "Attenuation",
                "Place",
                "Another attenuation for this part of the cue",
            ),
            Self::Doppler { .. } => (
                "Doppler",
                "Place",
                "Higher while it comes closer, and lower while it goes away",
            ),
            Self::Parameter { .. } => (
                "Parameter",
                "Parameters",
                "A number or a word that scripts change while it plays",
            ),
            Self::Comment { .. } => ("Comment", "", "A frame with a text around other nodes"),
            Self::Synth(kind) => return kind.facts(),
        };
        KindFacts { name, group, about }
    }

    pub fn takes(&self) -> Takes {
        match self {
            Self::Sound { .. } | Self::Parameter { .. } | Self::Comment { .. } => Takes::Nothing,
            Self::Random { .. }
            | Self::InOrder
            | Self::Switch
            | Self::Blend
            | Self::Series
            | Self::Mix
            | Self::Synth(SynthKind::Mix) => Takes::Many,
            Self::Synth(kind) => Takes::Lines(kind.lines()),
            _ => Takes::One,
        }
    }

    /// What one of the inputs of a node of a synth is.
    pub fn line(&self, input: usize) -> Option<&'static Line> {
        match self.takes() {
            Takes::Lines(lines) => lines.get(input),
            _ => None,
        }
    }

    /// The sound of the assets that it plays, if it is for one.
    pub fn sound(&self) -> Option<Option<u32>> {
        match self {
            Self::Sound { sound } | Self::Synth(SynthKind::Sound { sound, .. }) => Some(*sound),
            _ => None,
        }
    }

    pub fn sound_mut(&mut self) -> Option<&mut Option<u32>> {
        match self {
            Self::Sound { sound } | Self::Synth(SynthKind::Sound { sound, .. }) => Some(sound),
            _ => None,
        }
    }

    /// If a parameter can be connected.
    pub fn has_by(&self) -> bool {
        matches!(self, Self::Switch | Self::Blend)
    }

    /// What the number of each of its inputs is, with its limits.
    pub fn input_value(&self) -> Option<(&'static str, [f32; 2])> {
        match self {
            Self::Random { .. } => Some(("Weight", [0.0, 1.0])),
            Self::Mix => Some(("Volume", VOLUME)),
            Self::Blend => Some(("At", VALUE)),
            _ => None,
        }
    }

    /// If what it gives can be heard.
    pub fn is_heard(&self) -> bool {
        !matches!(
            self,
            Self::Output { .. }
                | Self::Parameter { .. }
                | Self::Comment { .. }
                | Self::Synth(SynthKind::Output)
        )
    }

    /// The numbers that it has, apart from those of its inputs.
    pub fn numbers(&self) -> &'static [Number] {
        match self {
            Self::Output { .. } => OF_OUTPUT,
            Self::Delay { .. } => OF_DELAY,
            Self::Loop { .. } => OF_LOOP,
            Self::Vary { .. } => OF_VARY,
            Self::Fade { .. } => OF_FADE,
            Self::Cut { .. } => OF_CUT,
            Self::Doppler { .. } => OF_DOPPLER,
            Self::Parameter { choices, .. } if choices.is_empty() => OF_PARAMETER,
            _ => &[],
        }
    }

    /// One of them, as it is shown.
    pub fn number(&self, place: usize) -> f32 {
        match (self, place) {
            (Self::Output { volume, .. } | Self::Vary { volume, .. }, 0) => *volume,
            (Self::Output { pitch, .. }, _) => *pitch,
            (Self::Vary { pitch, .. }, _) => (pitch * 1e5).round() / 1e3,
            (Self::Delay { from, .. }, 0) => *from,
            (Self::Delay { to, .. }, _) => *to,
            (Self::Loop { times }, _) => *times as f32,
            (Self::Fade { rises, .. }, 0) => *rises,
            (Self::Fade { hold, .. }, 1) => *hold,
            (Self::Fade { out, .. }, _) => *out,
            (Self::Cut { low, .. }, 0) => *low,
            (Self::Cut { high, .. }, _) => *high,
            (Self::Doppler { amount }, _) => *amount,
            (Self::Parameter { value, .. }, _) => *value,
            _ => 0.0,
        }
    }

    pub fn set_number(&mut self, place: usize, new: f32) {
        let Some(facts) = self.numbers().get(place) else {
            return;
        };
        let new = new.clamp(facts.limits[0], facts.limits[1]);
        match (self, place) {
            (Self::Output { volume, .. } | Self::Vary { volume, .. }, 0) => *volume = new,
            (Self::Output { pitch, .. }, _) => *pitch = new,
            (Self::Vary { pitch, .. }, _) => {
                *pitch = (new / 100.0).clamp(VARY_PITCH[0], VARY_PITCH[1]);
            }
            (Self::Delay { from, .. }, 0) => *from = new,
            (Self::Delay { to, .. }, _) => *to = new,
            (Self::Loop { times }, _) => *times = new.round() as u32,
            (Self::Fade { rises, .. }, 0) => *rises = new,
            (Self::Fade { hold, .. }, 1) => *hold = new,
            (Self::Fade { out, .. }, _) => *out = new,
            (Self::Cut { low, .. }, 0) => *low = new,
            (Self::Cut { high, .. }, _) => *high = new,
            (Self::Doppler { amount }, _) => *amount = new,
            (Self::Parameter { value, .. }, _) => *value = new,
            _ => {}
        }
    }

    fn check(&self) -> Result<(), &'static str> {
        let within = |value: f32, [low, high]: [f32; 2]| (low..=high).contains(&value);
        let is_right = match self {
            Self::Output { volume, pitch } => within(*volume, VOLUME) && within(*pitch, PITCH),
            Self::Delay { from, to } => within(*from, SECONDS) && within(*to, SECONDS),
            Self::Loop { times } => (TIMES[0]..=TIMES[1]).contains(times),
            Self::Vary { volume, pitch } => {
                within(*volume, VARY_VOLUME) && within(*pitch, VARY_PITCH)
            }
            Self::Fade { rises, hold, out } => [rises, hold, out]
                .iter()
                .all(|time| within(**time, SECONDS)),
            Self::Cut { low, high } => within(*low, TONES) && within(*high, TONES),
            Self::Doppler { amount } => within(*amount, DOPPLER),
            Self::Comment { size } => size.iter().all(|side| within(*side, [1.0, 1e5])),
            Self::Parameter {
                name,
                choices,
                value,
                limits,
            } => {
                let fits = |[low, high]: &[f32; 2]| {
                    low < high && [low, high].iter().all(|side| within(**side, VALUE))
                };
                if !limits.iter().all(fits) {
                    return Err("the lowest value of a parameter should be below its highest");
                }
                let different: HashSet<_> = choices.iter().map(|name| word(name)).collect();
                if name.trim().is_empty() || choices.iter().any(|name| name.trim().is_empty()) {
                    return Err("a parameter needs a name, and so does each of its choices");
                }
                if choices.len() > MOST_INPUTS || different.len() != choices.len() {
                    return Err("a parameter has too many choices, or the same one twice");
                }
                match choices.len() {
                    0 => within(*value, VALUE),
                    count => *value >= 0.0 && *value < count as f32,
                }
            }
            _ => true,
        };
        is_right
            .then_some(())
            .ok_or("a number is too large or too small")
    }
}

impl CueNode {
    pub fn new(id: u32, kind: CueKind, at: [f32; 2]) -> Self {
        let inputs = match kind.takes() {
            Takes::Nothing | Takes::Lines(_) => 0,
            Takes::One => 1,
            Takes::Many => 2,
        };
        let mut inputs = match &kind {
            CueKind::Synth(kind) => kind.new_inputs(),
            _ => vec![CueInput::EMPTY; inputs],
        };
        if kind == CueKind::Blend {
            (inputs[0].value, inputs[1].value) = (0.0, 20.0);
        }
        Self {
            id,
            at,
            kind,
            inputs,
            by: None,
            label: String::new(),
        }
    }
}

impl Default for Cue {
    fn default() -> Self {
        let output = CueKind::Output {
            volume: 1.0,
            pitch: 1.0,
        };
        Self {
            nodes: vec![CueNode::new(OUTPUT, output, [0.0; 2])],
        }
    }
}

impl Cue {
    pub fn node(&self, id: u32) -> Option<&CueNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn node_mut(&mut self, id: u32) -> Option<&mut CueNode> {
        self.nodes.iter_mut().find(|node| node.id == id)
    }

    /// Puts the same sounds into a new cue: one of them each time.
    pub fn of_sounds(sounds: &[u32]) -> Self {
        let mut new = Self::default();
        new.nodes[0].at = [480.0, 0.0];
        let mut from = Vec::new();
        for (index, sound) in sounds.iter().take(MOST_INPUTS).enumerate() {
            let kind = CueKind::Sound {
                sound: Some(*sound),
            };
            from.extend(new.add(kind, [0.0, 120.0 * index as f32]));
        }
        let first = match from.as_slice() {
            [] => None,
            [one] => Some(*one),
            all => {
                let random = new.add(CueKind::Random { no_repeat: true }, [240.0, 0.0]);
                let node = random.and_then(|id| new.node_mut(id));
                if let Some(node) = node {
                    let all = all.iter().map(|id| CueInput {
                        from: Some(*id),
                        value: 1.0,
                    });
                    node.inputs = all.collect();
                }
                random
            }
        };
        new.nodes[0].inputs[0].from = first;
        new
    }

    /// Nothing if there are too many.
    pub fn add(&mut self, kind: CueKind, at: [f32; 2]) -> Option<u32> {
        if self.nodes.len() >= MOST_NODES {
            return None;
        }
        let most = self.nodes.iter().map(|node| node.id).max();
        let id = most.unwrap_or(0).checked_add(1)?;
        let kind = match kind {
            CueKind::Parameter {
                name,
                choices,
                value,
                limits,
            } => CueKind::Parameter {
                name: self.free_parameter(&name),
                choices,
                value,
                limits,
            },
            kind => kind,
        };
        self.nodes.push(CueNode::new(id, kind, at));
        Some(id)
    }

    /// The output stays.
    pub fn remove(&mut self, ids: &[u32]) {
        let goes = |id: u32| id != OUTPUT && ids.contains(&id);
        self.nodes.retain(|node| !goes(node.id));
        for node in &mut self.nodes {
            for input in &mut node.inputs {
                input.from = input.from.filter(|id| !goes(*id));
            }
            node.by = node.by.filter(|id| !goes(*id));
        }
    }

    /// If one node gets something from another, also through others.
    fn needs(&self, node: u32, other: u32) -> bool {
        let mut open = vec![node];
        let mut seen = HashSet::new();
        while let Some(id) = open.pop() {
            if id == other {
                return true;
            }
            if seen.insert(id)
                && let Some(node) = self.node(id)
            {
                open.extend(node.inputs.iter().filter_map(|input| input.from));
            }
        }
        false
    }

    /// If some node gets something from itself, also through others.
    fn has_circle(&self) -> bool {
        let mut users: HashMap<u32, Vec<u32>> = HashMap::new();
        // How many of its inputs each node still waits for.
        let mut waits: HashMap<u32, usize> = HashMap::new();
        for node in &self.nodes {
            for from in node.inputs.iter().filter_map(|input| input.from) {
                users.entry(from).or_default().push(node.id);
                *waits.entry(node.id).or_default() += 1;
            }
        }
        let ids = self.nodes.iter().map(|node| node.id);
        let mut ready: Vec<_> = ids.filter(|id| !waits.contains_key(id)).collect();
        while let Some(id) = ready.pop() {
            for user in users.remove(&id).unwrap_or_default() {
                if let Some(left) = waits.get_mut(&user) {
                    *left -= 1;
                    if *left == 0 {
                        ready.push(user);
                    }
                }
            }
        }
        // Those in a circle wait for each other.
        waits.values().any(|left| *left > 0)
    }

    /// Says why what a node gives can't go to an input, if it can't.
    fn check_heard(&self, from: u32) -> Result<(), String> {
        let node = self.node(from).ok_or("There is no such node.")?;
        let is_number = matches!(node.kind, CueKind::Parameter { .. }) && self.is_synth();
        if !node.kind.is_heard() && !is_number {
            return Err("This can't be heard, so it doesn't fit here.".into());
        }
        Ok(())
    }

    /// The same for a line of a synth's node, which may take less than a sound.
    fn check_line(&self, to: u32, input: usize, from: u32) -> Result<(), String> {
        let node = self.node(to).ok_or("There is no such node.")?;
        let Takes::Lines(lines) = node.kind.takes() else {
            return Ok(());
        };
        match lines.get(input).map(|line| (line.name, &line.takes)) {
            Some((name, synth::Takes::Fixed)) => Err(format!("{name} is only a number.")),
            Some((_, synth::Takes::Start)) if self.is_sound(from) => {
                Err("A Trigger or another number fits here, and no sound.".into())
            }
            _ => Ok(()),
        }
    }

    /// The same for what a node looks at.
    fn check_by(&self, from: u32) -> Result<(), String> {
        let node = self.node(from);
        if !node.is_some_and(|node| matches!(node.kind, CueKind::Parameter { .. })) {
            return Err("Only a Parameter fits here.".into());
        }
        Ok(())
    }

    /// Connects the sound of a node to an input of another, or takes the wire away.
    pub fn connect(&mut self, to: u32, input: usize, from: Option<u32>) -> Result<(), String> {
        if let Some(from) = from {
            self.check_heard(from)?;
            self.check_line(to, input, from)?;
            if self.needs(from, to) {
                return Err(PLAYS_ITSELF.into());
            }
        }
        let node = self.node_mut(to).ok_or("There is no such node.")?;
        let input = node.inputs.get_mut(input).ok_or("It has no such input.")?;
        input.from = from;
        Ok(())
    }

    /// The same for the parameter that a node looks at.
    pub fn connect_by(&mut self, to: u32, from: Option<u32>) -> Result<(), String> {
        from.map_or(Ok(()), |from| self.check_by(from))?;
        let node = self.node_mut(to).ok_or("There is no such node.")?;
        if !node.kind.has_by() {
            return Err(NO_BY.into());
        }
        node.by = from;
        self.fill_switches();
        Ok(())
    }

    /// Gives each Switch an input for each choice of its parameter.
    fn fill_switches(&mut self) {
        let count = |by: Option<u32>| {
            let by = by.and_then(|id| self.node(id));
            by.map_or(0, |node| match &node.kind {
                CueKind::Parameter { choices, .. } => choices.len().min(MOST_INPUTS),
                _ => 0,
            })
        };
        let counts: Vec<_> = self.nodes.iter().map(|node| count(node.by)).collect();
        for (node, count) in self.nodes.iter_mut().zip(counts) {
            if node.kind == CueKind::Switch && node.inputs.len() < count {
                node.inputs.resize(count, CueInput::EMPTY);
            }
        }
    }

    /// The input of a node that fits best for a wire from another. Nothing if all are taken.
    pub fn best_input(&self, from: u32, to: u32) -> Option<usize> {
        let node = self.node(to)?;
        let Takes::Lines(lines) = node.kind.takes() else {
            return node.inputs.iter().position(|input| input.from.is_none());
        };
        let given = self.node(from).map(|node| &node.kind);
        let order: &[_] = match given {
            _ if self.is_sound(from) => &[synth::Takes::Sound, synth::Takes::Number],
            Some(CueKind::Synth(SynthKind::Trigger { .. })) => &[
                synth::Takes::Start,
                synth::Takes::Number,
                synth::Takes::Sound,
            ],
            _ => &[
                synth::Takes::Number,
                synth::Takes::Sound,
                synth::Takes::Start,
            ],
        };
        order.iter().find_map(|takes| {
            let mut free = lines.iter().zip(&node.inputs);
            free.position(|(line, input)| line.takes == *takes && input.from.is_none())
        })
    }

    /// The first input of a node without a wire. One that takes many gets a new one.
    pub fn free_input(&mut self, to: u32) -> Option<usize> {
        let node = self.node_mut(to)?;
        let free = node.inputs.iter().position(|input| input.from.is_none());
        if free.is_some() {
            return free;
        }
        if node.kind.takes() != Takes::Many || node.inputs.len() >= MOST_INPUTS {
            return None;
        }
        let last = node.inputs.last().copied().unwrap_or(CueInput::EMPTY);
        let value = match node.kind {
            // Further away than the one before.
            CueKind::Blend => (last.value + 20.0).min(VALUE[1]),
            _ => 1.0,
        };
        node.inputs.push(CueInput { from: None, value });
        Some(node.inputs.len() - 1)
    }

    /// The last one stays.
    pub fn remove_input(&mut self, from: u32, input: usize) {
        if let Some(node) = self.node_mut(from)
            && node.kind.takes() == Takes::Many
            && node.inputs.len() > 1
            && input < node.inputs.len()
        {
            node.inputs.remove(input);
        }
    }

    /// Gives a parameter another word, and what looks at it an input for it.
    pub fn add_choice(&mut self, parameter: u32, name: &str) {
        if let Some(node) = self.node_mut(parameter)
            && let CueKind::Parameter { choices, value, .. } = &mut node.kind
            && choices.len() < MOST_INPUTS
        {
            if choices.is_empty() {
                *value = 0.0;
            }
            let known: Vec<_> = choices.iter().map(String::as_str).collect();
            let name = free_word(name, &known);
            choices.push(name);
        }
        self.fill_switches();
    }

    /// Takes a word away, and the sounds that were for it. Without any, it is a number.
    pub fn remove_choice(&mut self, parameter: u32, choice: usize) {
        let Some(node) = self.node_mut(parameter) else {
            return;
        };
        let CueKind::Parameter { choices, value, .. } = &mut node.kind else {
            return;
        };
        if choice >= choices.len() {
            return;
        }
        choices.remove(choice);
        if *value as usize > choice || *value as usize >= choices.len() {
            *value = (*value - 1.0).max(0.0);
        }
        let users = self.nodes.iter();
        let users = users.filter(|node| node.kind == CueKind::Switch && node.by == Some(parameter));
        for id in users.map(|node| node.id).collect::<Vec<_>>() {
            self.remove_input(id, choice);
        }
    }

    /// Copies of nodes, without the output and without wires to others.
    pub fn copy(&self, ids: &[u32]) -> Vec<CueNode> {
        let nodes = self.nodes.iter();
        let nodes = nodes.filter(|node| node.id != OUTPUT && ids.contains(&node.id));
        let mut nodes: Vec<_> = nodes.cloned().collect();
        let inside: HashSet<_> = nodes.iter().map(|node| node.id).collect();
        for node in &mut nodes {
            for input in &mut node.inputs {
                input.from = input.from.filter(|id| inside.contains(id));
            }
            node.by = node.by.filter(|id| inside.contains(id));
        }
        nodes
    }

    /// Adds copies, moved by some way. Returns their ids, or nothing if there is no room for them.
    pub fn paste(&mut self, part: &[CueNode], moved: [f32; 2]) -> Option<Vec<u32>> {
        if self.nodes.len() + part.len() > MOST_NODES {
            return None;
        }
        let most = self.nodes.iter().map(|node| node.id).max().unwrap_or(0);
        let new: HashMap<_, _> = (part.iter().zip(1..))
            .map(|(node, place)| (node.id, most.saturating_add(place)))
            .collect();
        for node in part {
            let mut copy = node.clone();
            copy.id = new[&node.id];
            copy.at = [node.at[0] + moved[0], node.at[1] + moved[1]];
            for input in &mut copy.inputs {
                input.from = input.from.and_then(|id| new.get(&id).copied());
            }
            copy.by = copy.by.and_then(|id| new.get(&id).copied());
            if let CueKind::Parameter { name, .. } = &mut copy.kind {
                *name = self.free_parameter(name);
            }
            self.nodes.push(copy);
        }
        Some(part.iter().map(|node| new[&node.id]).collect())
    }

    /// A name that no other parameter has.
    pub fn free_parameter(&self, name: &str) -> String {
        let names = self.nodes.iter().filter_map(|node| match &node.kind {
            CueKind::Parameter { name, .. } => Some(name.as_str()),
            _ => None,
        });
        free_word(name, &names.collect::<Vec<_>>())
    }

    /// What an input is called. Those of a Switch have the names of the choices.
    pub fn input_name(&self, node: &CueNode, input: usize) -> String {
        let by = node.by.and_then(|id| self.node(id)).map(|node| &node.kind);
        let letter = || char::from(b'A' + input.min(25) as u8).to_string();
        match (&node.kind, by) {
            (kind, _) if kind.takes() == Takes::One => "Sound".into(),
            (kind, _) if kind.line(input).is_some() => {
                kind.line(input).map_or("", |line| line.name).into()
            }
            (CueKind::Switch, Some(CueKind::Parameter { choices, .. })) if !choices.is_empty() => {
                choices.get(input).cloned().unwrap_or_else(letter)
            }
            (CueKind::Switch, Some(_)) => input.to_string(),
            _ => letter(),
        }
    }

    /// The sounds and attenuations that it uses.
    pub fn sounds(&self) -> impl Iterator<Item = u32> {
        self.nodes
            .iter()
            .filter_map(|node| node.kind.sound().flatten())
    }

    pub fn attenuations(&self) -> impl Iterator<Item = u32> {
        self.nodes.iter().filter_map(|node| match node.kind {
            CueKind::Attenuation { attenuation } => attenuation,
            _ => None,
        })
    }

    /// Says what is wrong with it, if it can't be used.
    pub fn check(&self) -> Result<(), String> {
        let ids: HashSet<_> = self.nodes.iter().map(|node| node.id).collect();

        let is_output = |node: &CueNode| {
            matches!(
                node.kind,
                CueKind::Output { .. } | CueKind::Synth(SynthKind::Output)
            )
        };
        if self.nodes.iter().filter(|node| is_output(node)).count() != 1
            || !self.node(OUTPUT).is_some_and(is_output)
        {
            return Err("it needs one output".into());
        }
        if ids.len() != self.nodes.len() || ids.contains(&0) || ids.len() > MOST_NODES {
            return Err("two nodes have the same id, or there are too many".into());
        }
        let mut names = HashSet::new();
        for node in &self.nodes {
            node.kind.check()?;
            if node.kind.synth().is_some() != self.is_synth()
                && !matches!(
                    node.kind,
                    CueKind::Parameter { .. } | CueKind::Comment { .. }
                )
            {
                return Err("the nodes of a synth and of a sound cue don't fit together".into());
            }
            if let CueKind::Synth(kind) = &node.kind {
                synth::check(kind, &node.inputs)?;
            }
            let count = node.inputs.len();
            let fits = match node.kind.takes() {
                Takes::Nothing => count == 0,
                Takes::One => count == 1,
                Takes::Many => (1..=MOST_INPUTS).contains(&count),
                Takes::Lines(lines) => count == lines.len(),
            };
            if !fits || !node.at.iter().all(|place| place.is_finite()) {
                return Err("a node has the wrong number of inputs, or no place".into());
            }
            let [low, high] = node.kind.input_value().map_or(VALUE, |(_, limits)| limits);
            for (index, input) in node.inputs.iter().enumerate() {
                if !(low..=high).contains(&input.value) {
                    return Err("a number is too large or too small".into());
                }
                if let Some(from) = input.from {
                    self.check_heard(from)?;
                    self.check_line(node.id, index, from)?;
                }
            }
            if let Some(by) = node.by {
                self.check_by(by)?;
                if !node.kind.has_by() {
                    return Err(NO_BY.into());
                }
            }
            if let CueKind::Parameter { name, .. } = &node.kind
                && !names.insert(word(name))
            {
                return Err(format!("two parameters are called {name}"));
            }
        }
        // Only once for all: a cue is checked in every frame in which somebody drags something in it.
        if self.has_circle() {
            return Err(PLAYS_ITSELF.into());
        }
        Ok(())
    }
}

/// What a script says to a parameter. Words are as numbers here, which are the same for the same word.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Value {
    Number(f32),
    Word(u64),
}

/// A name that scripts can tell from those that are taken.
fn free_word(name: &str, taken: &[&str]) -> String {
    let mut taken: Vec<_> = taken.iter().map(|name| name.to_string()).collect();
    loop {
        let known: Vec<_> = taken.iter().map(String::as_str).collect();
        let free = free_name(name, &known);
        if known.iter().all(|known| word(known) != word(&free)) {
            return free;
        }
        // It differs only in its large letters.
        taken.push(free);
    }
}

/// A number for a name or a word, in which large and small letters are the same.
pub fn word(text: &str) -> u64 {
    let mut all = 0xcbf2_9ce4_8422_2325_u64;
    for letter in text.trim().to_lowercase().bytes() {
        all = (all ^ u64::from(letter)).wrapping_mul(0x0100_0000_01b3);
    }
    all
}

/// The parameters of a cue that plays, by the number of their names.
pub type Values = HashMap<u64, Value>;

impl CueKind {
    /// What a parameter is now. A word that it doesn't know changes nothing.
    pub fn value(&self, values: &Values) -> f32 {
        let Self::Parameter {
            name,
            choices,
            value: usual,
            limits,
        } = self
        else {
            return 0.0;
        };
        match values.get(&word(name)) {
            Some(Value::Number(number)) => match limits {
                Some([low, high]) => number.clamp(*low, high.max(*low)),
                None => *number,
            },
            Some(Value::Word(said)) => {
                let place = choices.iter().position(|known| word(known) == *said);
                place.map_or(*usual, |place| place as f32)
            }
            None => *usual,
        }
    }
}

impl Document {
    /// What a node is called.
    pub fn cue_title(&self, node: &CueNode) -> String {
        if !node.label.is_empty() {
            return node.label.clone();
        }
        if let CueKind::Parameter { name, .. } | CueKind::Synth(SynthKind::Trigger { name }) =
            &node.kind
        {
            return name.clone();
        }
        let sound = node.kind.sound().flatten().and_then(|id| self.sound(id));
        sound.map_or_else(|| node.kind.facts().name.into(), |sound| sound.name.clone())
    }

    /// The parameters of a sound and of those in it.
    pub fn cue_parameters(&self, sound: u32) -> Vec<CueKind> {
        let mut found: Vec<CueKind> = Vec::new();
        let mut names = HashSet::new();
        for id in self.sounds_within(sound) {
            let cue = self.sound(id).and_then(|sound| sound.cue.as_ref());
            for node in cue.into_iter().flat_map(|cue| &cue.nodes) {
                if let CueKind::Parameter { name, .. } = &node.kind
                    && names.insert(word(name))
                {
                    found.push(node.kind.clone());
                }
            }
            let music = self.sound(id).and_then(|sound| sound.music.as_ref());
            for known in music.into_iter().flat_map(|music| &music.parameters) {
                if names.insert(word(&known.name)) {
                    found.push(CueKind::Parameter {
                        name: known.name.clone(),
                        choices: Vec::new(),
                        value: known.value,
                        limits: Some(LEVEL),
                    });
                }
            }
        }
        found
    }

    /// What scripts can hit in a sound: the triggers of synths and the short hits of music.
    pub fn hits_of(&self, sound: u32) -> Vec<String> {
        let sounds = self.sounds_within(sound).into_iter();
        let sounds = sounds.filter_map(|id| self.sound(id));
        let names = sounds.flat_map(|sound| {
            let cue = sound.cue.iter().flat_map(Cue::triggers);
            let music = sound.music.iter().flat_map(|music| &music.hits);
            cue.chain(music.map(|hit| hit.name.as_str()))
        });
        names.map(Into::into).collect()
    }

    /// The names of the sections of music.
    pub fn sections_of(&self, sound: u32) -> Vec<String> {
        let sounds = self.sounds_within(sound).into_iter();
        let music = sounds.filter_map(|id| self.sound(id)?.music.as_ref());
        let sections = music.flat_map(|music| &music.sections);
        sections.map(|section| section.name.clone()).collect()
    }

    /// A sound and all that are played by it.
    pub fn sounds_within(&self, sound: u32) -> Vec<u32> {
        let mut all = vec![sound];
        let mut next = 0;
        while let Some(id) = all.get(next) {
            let inside = self.sound(*id).into_iter().flat_map(|sound| sound.inside());
            let inside: Vec<_> = inside.collect();
            for id in inside {
                if !all.contains(&id) {
                    all.push(id);
                }
            }
            next += 1;
        }
        all
    }

    /// The attenuations that are used in a cue, and in those in it.
    pub fn attenuations_within(&self, sound: u32) -> impl Iterator<Item = &Attenuation> {
        let cues = self.sounds_within(sound).into_iter();
        let cues = cues.filter_map(|id| self.sound(id)?.cue.as_ref());
        let all = cues.flat_map(|cue| cue.attenuations());
        all.filter_map(|id| self.attenuation(id).map(|known| &known.settings))
    }

    /// The names of the cues, the synths and the music that play a sound.
    pub fn cues_with(&self, sound: u32) -> impl Iterator<Item = &str> {
        let sounds = self
            .sounds
            .iter()
            .filter(move |known| known.inside().any(|id| id == sound));
        sounds.map(|known| known.name.as_str())
    }

    /// How deep cues are in a sound, or nothing if one plays itself.
    fn cue_depth(
        &self,
        sound: u32,
        above: &mut Vec<u32>,
        known: &mut HashMap<u32, usize>,
    ) -> Option<usize> {
        if let Some(depth) = known.get(&sound) {
            return Some(*depth);
        }
        if above.contains(&sound) || above.len() > MOST_DEEP {
            return None;
        }
        let Some(cue) = self.sound(sound).and_then(|sound| sound.cue.as_ref()) else {
            return Some(0);
        };
        above.push(sound);
        let mut most = 0;
        for inside in cue.sounds().collect::<HashSet<_>>() {
            most = most.max(self.cue_depth(inside, above, known)?);
        }
        above.pop();
        known.insert(sound, most + 1);
        Some(most + 1)
    }

    /// Says what is wrong with a cue, if it can't be used.
    pub fn check_cue(&self, sound: u32) -> Result<(), String> {
        let Some(known) = self.sound(sound) else {
            return Ok(());
        };
        let has_file = |id: u32| self.sound(id).is_none_or(|sound| sound.has_file());
        if known.is_computed() && !known.inside().all(has_file) {
            return Err("synths and music can only play files".into());
        }
        if let Some(music) = &known.music {
            return music.check();
        }
        let Some(cue) = &known.cue else {
            return Ok(());
        };
        cue.check()?;
        match self.cue_depth(sound, &mut Vec::new(), &mut HashMap::new()) {
            Some(deep) if deep <= MOST_DEEP => Ok(()),
            _ => Err("it plays itself, or has too many cues inside each other".into()),
        }
    }

    /// The same, also for the cues that it is in.
    pub fn check_cues_with(&self, sound: u32) -> Result<(), String> {
        self.check_cue(sound)?;
        let mut depths = HashMap::new();
        for known in self.sounds.iter().filter(|known| known.cue.is_some()) {
            let depth = self.cue_depth(known.id, &mut Vec::new(), &mut depths);
            if depth.is_none_or(|depth| depth > MOST_DEEP) {
                let name = &known.name;
                return Err(format!("{name} would have too many cues inside each other"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_can_not_play_itself() {
        let mut cue = Cue::of_sounds(&[1, 2]);
        cue.check().unwrap();
        let random = cue.nodes[0].inputs[0].from.unwrap();
        let again = cue.add(CueKind::Loop { times: 2 }, [0.0; 2]).unwrap();
        cue.connect(again, 0, Some(random)).unwrap();
        cue.connect(random, 0, Some(again)).unwrap_err();
        cue.connect(again, 0, Some(again)).unwrap_err();
        cue.connect(again, 0, Some(OUTPUT)).unwrap_err();
        // A file can have what `connect` refuses.
        let mut broken = cue.clone();
        broken.node_mut(random).unwrap().inputs[0].from = Some(again);
        assert_eq!(broken.check().unwrap_err(), PLAYS_ITSELF);
        broken.node_mut(random).unwrap().inputs[0].from = Some(OUTPUT);
        broken.check().unwrap_err();
        broken.node_mut(random).unwrap().inputs[0].from = Some(99);
        broken.check().unwrap_err();
        // A parameter is no sound, and a sound no parameter.
        let value = CueKind::all().pop().unwrap();
        let value = cue.add(value, [0.0; 2]).unwrap();
        cue.connect(again, 0, Some(value)).unwrap_err();
        cue.connect_by(random, Some(value)).unwrap_err();
        let switch = cue.add(CueKind::Switch, [0.0; 2]).unwrap();
        cue.connect_by(switch, Some(again)).unwrap_err();
        cue.connect_by(switch, Some(value)).unwrap();
        cue.check().unwrap();
        cue.remove(&[value, random, OUTPUT]);
        assert_eq!(cue.node(switch).unwrap().by, None);
        assert_eq!(cue.node(OUTPUT).unwrap().inputs[0].from, None);
        cue.check().unwrap();
    }

    #[test]
    fn every_node_is_kept_in_the_file() {
        let mut cue = Cue::default();
        for kind in CueKind::all() {
            cue.add(kind, [1.0, 2.0]).unwrap();
        }
        cue.check().unwrap();
        let text = serde_json::to_string(&cue).unwrap();
        assert!(serde_json::from_str::<Cue>(&text).unwrap() == cue);
    }

    #[test]
    fn a_switch_has_an_input_for_each_choice() {
        let mut cue = Cue::default();
        let ground = cue.add(CueKind::all().pop().unwrap(), [0.0; 2]).unwrap();
        for name in ["Stone", "Grass", "Wood"] {
            cue.add_choice(ground, name);
        }
        let switch = cue.add(CueKind::Switch, [0.0; 2]).unwrap();
        cue.connect_by(switch, Some(ground)).unwrap();
        let sound = cue.add(CueKind::Sound { sound: None }, [0.0; 2]).unwrap();
        cue.connect(switch, 2, Some(sound)).unwrap();
        let name = |cue: &Cue, input| cue.input_name(cue.node(switch).unwrap(), input);
        assert_eq!(name(&cue, 2), "Wood");
        cue.remove_choice(ground, 0);
        assert_eq!(cue.node(switch).unwrap().inputs[1].from, Some(sound));
        assert_eq!(name(&cue, 1), "Wood");
        cue.add_choice(ground, "Wood");
        assert_eq!(name(&cue, 2), "Wood 2");
        cue.check().unwrap();
        // A copy has its own parameter, and no wires to what wasn't copied.
        let part = cue.copy(&[OUTPUT, ground, switch]);
        let new = cue.paste(&part, [10.0, 0.0]).unwrap();
        assert_eq!(new.len(), 2);
        let copy = cue.node(new[1]).unwrap();
        assert_eq!((copy.by, copy.inputs[1].from), (Some(new[0]), None));
        cue.check().unwrap();
    }

    #[test]
    fn numbers_are_read_and_set_by_their_place() {
        for mut kind in CueKind::all()
            .into_iter()
            .chain([Cue::default().nodes[0].kind.clone()])
        {
            for (place, facts) in kind.numbers().iter().enumerate() {
                let new = (facts.limits[0] + 3.0).min(facts.limits[1]);
                kind.set_number(place, new);
                assert!((kind.number(place) - new).abs() < 1e-3, "{}", facts.name);
                kind.check().unwrap();
            }
        }
    }

    #[test]
    fn broken_cues_are_refused() {
        let broken = |change: &dyn Fn(&mut Cue)| {
            let mut cue = Cue::of_sounds(&[1, 2]);
            change(&mut cue);
            cue.check().is_err()
        };
        assert!(!broken(&|_| {}));
        assert!(broken(&|cue| cue.nodes.clear()));
        assert!(broken(&|cue| cue.nodes[1].id = OUTPUT));
        assert!(broken(&|cue| cue.nodes[0].inputs.clear()));
        assert!(broken(&|cue| cue.nodes[0].inputs[0].from = Some(99)));
        assert!(broken(&|cue| cue.nodes[3].inputs[0].value = f32::NAN));
        assert!(broken(&|cue| cue.nodes[3].inputs[0].from = Some(4)));
    }

    #[test]
    fn a_word_is_found_with_any_letters() {
        let ground = CueKind::Parameter {
            name: "Ground".into(),
            choices: vec!["Stone".into(), "Grass".into()],
            value: 0.0,
            limits: None,
        };
        let said = |value| Values::from([(word("ground"), value)]);
        assert_eq!(ground.value(&Values::new()), 0.0);
        assert_eq!(ground.value(&said(Value::Word(word("GRASS ")))), 1.0);
        assert_eq!(ground.value(&said(Value::Word(word("Lava")))), 0.0);
        assert_eq!(ground.value(&said(Value::Number(1.0))), 1.0);
    }

    #[test]
    fn only_numbers_start_something_in_a_synth() {
        let mut cue = Cue::first_synth();
        let wave = cue.nodes[1].id;
        let mut add = |kind| cue.add(CueKind::Synth(kind), [0.0; 2]).unwrap();
        let envelope = add(SynthKind::Envelope);
        let name = "Bang".into();
        let trigger = add(SynthKind::Trigger { name });
        let lines = SynthKind::Envelope.lines();
        let is_start = |line: &Line| line.takes == synth::Takes::Start;
        let start = lines.iter().position(is_start).unwrap();
        cue.connect(envelope, start, Some(wave)).unwrap_err();
        cue.check().unwrap();
        cue.connect(envelope, start, Some(trigger)).unwrap();
        cue.check().unwrap();
        // As it could be in a file that was made by hand.
        cue.node_mut(envelope).unwrap().inputs[start].from = Some(wave);
        cue.check().unwrap_err();
    }
}
