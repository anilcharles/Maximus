//! Sound Cues: small graphs that say which sounds are heard when something plays, such as one of five
//! steps, a little higher or lower each time. A cue is a sound of the assets that has a graph instead
//! of a file, so everything that plays a sound can play one. cue_player.rs plays them, and
//! hearing.rs brings them into the scene.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{
    document::Document,
    sounds::{PITCH, VOLUME},
};

/// The id of the node with what is heard. It is always there.
pub const OUTPUT: u32 = 1;
pub const MOST_NODES: usize = 200;
/// How many sounds one node can take.
pub const MOST_INPUTS: usize = 16;
/// How deep cues can be in each other.
pub const MOST_DEEP: usize = 8;
pub const SECONDS: [f32; 2] = [0.0, 600.0];
pub const TIMES: [u32; 2] = [0, 1000];
/// In decibels, up and down.
pub const VARY_VOLUME: [f32; 2] = [0.0, 24.0];
/// A part of the pitch, up and down.
pub const VARY_PITCH: [f32; 2] = [0.0, 0.9];
pub const TONES: [f32; 2] = [20.0, 20_000.0];
pub const DOPPLER: [f32; 2] = [0.0, 5.0];
/// The numbers that a parameter can have.
pub const VALUE: [f32; 2] = [-100_000.0, 100_000.0];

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
    },
}

/// How many sounds a kind of node takes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Takes {
    Nothing,
    One,
    Many,
}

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
        };
        KindFacts { name, group, about }
    }

    pub fn takes(&self) -> Takes {
        match self {
            Self::Sound { .. } | Self::Parameter { .. } => Takes::Nothing,
            Self::Random { .. }
            | Self::InOrder
            | Self::Switch
            | Self::Blend
            | Self::Series
            | Self::Mix => Takes::Many,
            _ => Takes::One,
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
            Self::Parameter {
                name,
                choices,
                value,
            } => {
                let different: HashSet<_> = choices.iter().collect();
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
            Takes::Nothing => 0,
            Takes::One => 1,
            Takes::Many => 2,
        };
        let mut inputs = vec![CueInput::EMPTY; inputs];
        if kind == CueKind::Blend {
            (inputs[0].value, inputs[1].value) = (0.0, 20.0);
        }
        Self {
            id,
            at,
            kind,
            inputs,
            by: None,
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

    /// Connects the sound of a node to an input of another, or takes the wire away.
    pub fn connect(&mut self, to: u32, input: usize, from: Option<u32>) -> Result<(), String> {
        if let Some(from) = from {
            let node = self.node(from).ok_or("There is no such node.")?;
            if matches!(
                node.kind,
                CueKind::Parameter { .. } | CueKind::Output { .. }
            ) {
                return Err("This can't be heard, so it doesn't fit here.".into());
            }
            if self.needs(from, to) {
                return Err("A node can't play itself.".into());
            }
        }
        let node = self.node_mut(to).ok_or("There is no such node.")?;
        let input = node.inputs.get_mut(input).ok_or("It has no such input.")?;
        input.from = from;
        Ok(())
    }

    /// The same for the parameter that a node looks at.
    pub fn connect_by(&mut self, to: u32, from: Option<u32>) -> Result<(), String> {
        let is_right = |id| {
            self.node(id)
                .is_some_and(|node| matches!(node.kind, CueKind::Parameter { .. }))
        };
        if !from.is_none_or(is_right) {
            return Err("Only a Parameter fits here.".into());
        }
        let node = self.node_mut(to).ok_or("There is no such node.")?;
        if !node.kind.has_by() {
            return Err("It doesn't look at a parameter.".into());
        }
        node.by = from;
        Ok(())
    }

    /// What an input is called. Those of a Switch have the names of the choices.
    pub fn input_name(&self, node: &CueNode, input: usize) -> String {
        let by = node.by.and_then(|id| self.node(id)).map(|node| &node.kind);
        let letter = || char::from(b'A' + input.min(25) as u8).to_string();
        match (&node.kind, by) {
            (kind, _) if kind.takes() == Takes::One => "Sound".into(),
            (CueKind::Switch, Some(CueKind::Parameter { choices, .. })) if !choices.is_empty() => {
                choices.get(input).cloned().unwrap_or_else(letter)
            }
            (CueKind::Switch, Some(_)) => input.to_string(),
            _ => letter(),
        }
    }

    /// The sounds and attenuations that it uses.
    pub fn sounds(&self) -> impl Iterator<Item = u32> {
        self.nodes.iter().filter_map(|node| match node.kind {
            CueKind::Sound { sound } => sound,
            _ => None,
        })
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
        let outputs = self.nodes.iter();
        let outputs = outputs.filter(|node| matches!(node.kind, CueKind::Output { .. }));
        let is_output = |node: &CueNode| matches!(node.kind, CueKind::Output { .. });
        if outputs.count() != 1 || !self.node(OUTPUT).is_some_and(is_output) {
            return Err("it needs one output".into());
        }
        if ids.len() != self.nodes.len() || ids.contains(&0) || ids.len() > MOST_NODES {
            return Err("two nodes have the same id, or there are too many".into());
        }
        let mut names = HashSet::new();
        for node in &self.nodes {
            node.kind.check()?;
            let count = node.inputs.len();
            let fits = match node.kind.takes() {
                Takes::Nothing => count == 0,
                Takes::One => count == 1,
                Takes::Many => (1..=MOST_INPUTS).contains(&count),
            };
            if !fits || !node.at.iter().all(|place| place.is_finite()) {
                return Err("a node has the wrong number of inputs, or no place".into());
            }
            let [low, high] = node.kind.input_value().map_or(VALUE, |(_, limits)| limits);
            let mut mine = self.clone();
            for (index, input) in node.inputs.iter().enumerate() {
                if !(low..=high).contains(&input.value) {
                    return Err("a number is too large or too small".into());
                }
                mine.connect(node.id, index, input.from)?;
            }
            if node.by.is_some() {
                mine.connect_by(node.id, node.by)?;
            }
            if let CueKind::Parameter { name, .. } = &node.kind
                && !names.insert(name)
            {
                return Err(format!("two parameters are called {name}"));
            }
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
        } = self
        else {
            return 0.0;
        };
        match values.get(&word(name)) {
            Some(Value::Number(number)) => *number,
            Some(Value::Word(said)) => {
                let place = choices.iter().position(|known| word(known) == *said);
                place.map_or(*usual, |place| place as f32)
            }
            None => *usual,
        }
    }
}

impl Document {
    /// The parameters of a cue and of those in it.
    pub fn cue_parameters(&self, sound: u32) -> Vec<&CueKind> {
        let mut found: Vec<&CueKind> = Vec::new();
        let mut names = HashSet::new();
        for id in self.sounds_within(sound) {
            let cue = self.sound(id).and_then(|sound| sound.cue.as_ref());
            for node in cue.into_iter().flat_map(|cue| &cue.nodes) {
                if let CueKind::Parameter { name, .. } = &node.kind
                    && names.insert(name)
                {
                    found.push(&node.kind);
                }
            }
        }
        found
    }

    /// A sound and all that are played by it.
    pub fn sounds_within(&self, sound: u32) -> Vec<u32> {
        let mut all = vec![sound];
        let mut next = 0;
        while let Some(id) = all.get(next) {
            let cue = self.sound(*id).and_then(|sound| sound.cue.as_ref());
            let inside: Vec<_> = cue.into_iter().flat_map(|cue| cue.sounds()).collect();
            for id in inside {
                if !all.contains(&id) {
                    all.push(id);
                }
            }
            next += 1;
        }
        all
    }

    /// The names of the cues that play a sound.
    pub fn cues_with(&self, sound: u32) -> impl Iterator<Item = &str> {
        let sounds = self.sounds.iter().filter(move |known| {
            let cue = known.cue.as_ref();
            cue.is_some_and(|cue| cue.sounds().any(|id| id == sound))
        });
        sounds.map(|known| known.name.as_str())
    }

    /// How deep cues are in a sound, or nothing if one plays itself.
    fn cue_depth(&self, sound: u32, above: &mut Vec<u32>) -> Option<usize> {
        if above.contains(&sound) || above.len() > MOST_DEEP {
            return None;
        }
        let Some(cue) = self.sound(sound).and_then(|sound| sound.cue.as_ref()) else {
            return Some(0);
        };
        above.push(sound);
        let mut most = 0;
        for inside in cue.sounds().collect::<HashSet<_>>() {
            most = most.max(self.cue_depth(inside, above)?);
        }
        above.pop();
        Some(most + 1)
    }

    /// Says what is wrong with a cue, if it can't be used.
    pub fn check_cue(&self, sound: u32) -> Result<(), String> {
        let Some(known) = self.sound(sound) else {
            return Ok(());
        };
        let Some(cue) = &known.cue else {
            return Ok(());
        };
        cue.check()?;
        match self.cue_depth(sound, &mut Vec::new()) {
            Some(deep) if deep <= MOST_DEEP => Ok(()),
            _ => Err("it plays itself, or has too many cues inside each other".into()),
        }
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
        };
        let said = |value| Values::from([(word("ground"), value)]);
        assert_eq!(ground.value(&Values::new()), 0.0);
        assert_eq!(ground.value(&said(Value::Word(word("GRASS ")))), 1.0);
        assert_eq!(ground.value(&said(Value::Word(word("Lava")))), 0.0);
        assert_eq!(ground.value(&said(Value::Number(1.0))), 1.0);
    }
}
