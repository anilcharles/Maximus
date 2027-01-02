//! Music that changes with the game: sections such as calm and fight, each with a loop for every layer
//! such as drums and bass. It goes from one section to another on the beat, and a layer gets louder with a
//! number that scripts set. It is a sound of the assets, so everything that plays a sound can play it.
//! music_player.rs plays it.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{
    cues::{Value, Values, word},
    sounds::VOLUME,
    synth::hit_word,
};

pub const TEMPO: [f32; 2] = [20.0, 400.0];
pub const BEATS: [u32; 2] = [1, 16];
pub const BARS: [u32; 2] = [1, 64];
/// In beats.
pub const FADE: [f32; 2] = [0.0, 32.0];
/// Where a layer is silent and where it is full.
pub const LEVEL: [f32; 2] = [0.0, 1.0];
pub const MOST_SECTIONS: usize = 32;
pub const MOST_LAYERS: usize = 16;
pub const MOST_HITS: usize = 16;
/// What scripts call the section that plays. No parameter can have this name.
pub const SECTION: &str = "Section";

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Music {
    /// Beats in a minute.
    pub tempo: f32,
    /// Beats in a bar.
    pub beats: u32,
    /// It starts with the first.
    pub sections: Vec<Section>,
    pub layers: Vec<Layer>,
    /// The loops, each in one section and one layer.
    #[serde(default)]
    pub cells: Vec<Cell>,
    /// Short sounds that play once on the beat, above everything else.
    #[serde(default)]
    pub hits: Vec<Hit>,
    /// What layers get louder with.
    #[serde(default)]
    pub parameters: Vec<Parameter>,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Section {
    pub id: u32,
    pub name: String,
    /// How long it is.
    pub bars: u32,
    pub then: Then,
    /// How long the music waits before it goes here.
    pub starts: Starts,
    /// How many beats it takes to get loud, while the one before gets silent. After the end of a section, the next
    /// one is loud at once.
    pub fade: f32,
    pub volume: f32,
}

/// What comes after a section.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Then {
    Repeats,
    Goes(u32),
    Ends,
}

/// When something starts that a script asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Starts {
    Now,
    HalfBeat,
    Beat,
    Bar,
    TwoBars,
    FourBars,
    /// At the end of the section that plays.
    End,
}

impl Starts {
    pub const ALL: [(Self, &'static str); 7] = [
        (Self::Now, "At Once"),
        (Self::HalfBeat, "At Next Half Beat"),
        (Self::Beat, "At Next Beat"),
        (Self::Bar, "At Next Bar"),
        (Self::TwoBars, "At Next 2 Bars"),
        (Self::FourBars, "At Next 4 Bars"),
        (Self::End, "At the End"),
    ];

    pub fn name(self) -> &'static str {
        let known = Self::ALL.iter().find(|(known, _)| *known == self);
        known.map_or("", |(_, name)| name)
    }

    /// When that is, for a section that started at a beat and takes so many.
    pub fn when(self, now: f64, start: f64, length: f64, bar: f64) -> f64 {
        let end = start + length;
        let every = match self {
            Self::Now => return now,
            Self::End => return end,
            Self::HalfBeat => 0.5,
            Self::Beat => 1.0,
            Self::Bar => bar,
            Self::TwoBars => bar * 2.0,
            Self::FourBars => bar * 4.0,
        };
        let next = ((now - start) / every + 1e-6).floor() + 1.0;
        (start + next * every).min(end)
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Layer {
    pub id: u32,
    pub name: String,
    /// The parameter that makes it louder. Without one, it is always heard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub silent_at: f32,
    pub full_at: f32,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Cell {
    pub section: u32,
    pub layer: u32,
    pub sound: u32,
    pub volume: f32,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Hit {
    pub id: u32,
    pub name: String,
    pub sound: u32,
    pub starts: Starts,
    pub volume: f32,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Parameter {
    pub name: String,
    /// What it is until a script says something else.
    pub value: f32,
}

impl Layer {
    /// How loud it is, from 0 to 1.
    pub fn level(&self, value: f32) -> f32 {
        let wide = self.full_at - self.silent_at;
        match wide == 0.0 {
            true => f32::from(u8::from(value >= self.full_at)),
            false => ((value - self.silent_at) / wide).clamp(0.0, 1.0),
        }
    }
}

impl Default for Music {
    fn default() -> Self {
        let mut new = Self {
            tempo: 120.0,
            beats: 4,
            sections: Vec::new(),
            layers: Vec::new(),
            cells: Vec::new(),
            hits: Vec::new(),
            parameters: Vec::new(),
        };
        new.add_section();
        new.add_layer();
        new
    }
}

/// How many bars a file fills, when it is played again and again on the beat.
pub fn bars_of(seconds: f32, tempo: f32, beats: u32) -> u32 {
    let bars = seconds * tempo / 60.0 / beats.max(1) as f32;
    (bars.round() as u32).max(1)
}

/// A name that none of the others has for scripts.
fn free<'a>(name: &str, taken: impl Iterator<Item = &'a str>) -> String {
    let taken: HashSet<u64> = taken.map(word).collect();
    let mut all = (1..).map(|count| format!("{name} {count}"));
    all.find(|name| !taken.contains(&word(name)))
        .unwrap_or_default()
}

impl Music {
    fn new_id(&self) -> u32 {
        let sections = self.sections.iter().map(|known| known.id);
        let layers = self.layers.iter().map(|known| known.id);
        let hits = self.hits.iter().map(|known| known.id);
        let most = sections.chain(layers).chain(hits).max();
        most.unwrap_or(0).saturating_add(1)
    }

    /// Nothing if there are too many.
    pub fn add_section(&mut self) -> Option<u32> {
        if self.sections.len() >= MOST_SECTIONS {
            return None;
        }
        let id = self.new_id();
        let names = self.sections.iter().map(|known| known.name.as_str());
        let last = self.sections.last();
        let new = Section {
            id,
            name: free("Section", names),
            bars: last.map_or(8, |last| last.bars),
            then: Then::Repeats,
            starts: Starts::Bar,
            fade: 1.0,
            volume: 1.0,
        };
        self.sections.push(new);
        Some(id)
    }

    pub fn add_layer(&mut self) -> Option<u32> {
        if self.layers.len() >= MOST_LAYERS {
            return None;
        }
        let id = self.new_id();
        let names = self.layers.iter().map(|known| known.name.as_str());
        let name = free("Layer", names);
        self.layers.push(Layer {
            id,
            name,
            by: None,
            silent_at: 0.3,
            full_at: 0.7,
        });
        Some(id)
    }

    pub fn add_hit(&mut self, name: &str, sound: u32) -> Option<u32> {
        if self.hits.len() >= MOST_HITS {
            return None;
        }
        let id = self.new_id();
        let is_free = self
            .hits
            .iter()
            .all(|known| word(&known.name) != word(name));
        let name = match is_free && !name.trim().is_empty() {
            true => name.to_string(),
            false => free(name, self.hits.iter().map(|known| known.name.as_str())),
        };
        self.hits.push(Hit {
            id,
            name,
            sound,
            starts: Starts::Beat,
            volume: 1.0,
        });
        Some(id)
    }

    /// Takes away a section, a layer or a short hit. The last section and the last layer stay.
    pub fn remove(&mut self, id: u32) {
        if self.sections.len() > 1 {
            self.sections.retain(|known| known.id != id);
        }
        if self.layers.len() > 1 {
            self.layers.retain(|known| known.id != id);
        }
        self.hits.retain(|known| known.id != id);
        self.tidy();
    }

    /// Takes away what belongs to nothing any more.
    fn tidy(&mut self) {
        let sections: HashSet<_> = self.sections.iter().map(|known| known.id).collect();
        let layers: HashSet<_> = self.layers.iter().map(|known| known.id).collect();
        self.cells
            .retain(|cell| sections.contains(&cell.section) && layers.contains(&cell.layer));
        for section in &mut self.sections {
            if matches!(section.then, Then::Goes(id) if !sections.contains(&id)) {
                section.then = Then::Repeats;
            }
        }
        let used: HashSet<_> = (self.layers.iter())
            .filter_map(|layer| layer.by.as_deref().map(word))
            .collect();
        self.parameters
            .retain(|known| used.contains(&word(&known.name)));
    }

    /// Lets a layer get louder with a parameter, which is made if it is new.
    pub fn louden(&mut self, layer: u32, by: Option<&str>) {
        let known = by.map(|by| {
            let same = self
                .parameters
                .iter()
                .find(|known| word(&known.name) == word(by));
            same.map(|known| known.name.clone()).unwrap_or_else(|| {
                let name = by.trim().to_string();
                self.parameters.push(Parameter {
                    name: name.clone(),
                    value: 0.0,
                });
                name
            })
        });
        if let Some(layer) = self.layers.iter_mut().find(|known| known.id == layer) {
            layer.by = known;
        }
        self.tidy();
    }

    /// Gives a parameter another name, also in the layers.
    pub fn rename_parameter(&mut self, before: &str, name: &str) {
        for layer in &mut self.layers {
            if layer
                .by
                .as_deref()
                .is_some_and(|by| word(by) == word(before))
            {
                layer.by = Some(name.trim().to_string());
            }
        }
        for known in &mut self.parameters {
            if word(&known.name) == word(before) {
                known.name = name.trim().to_string();
            }
        }
    }

    pub fn section(&self, id: u32) -> Option<&Section> {
        self.sections.iter().find(|known| known.id == id)
    }

    pub fn cell(&self, section: u32, layer: u32) -> Option<&Cell> {
        let mut cells = self.cells.iter();
        cells.find(|cell| (cell.section, cell.layer) == (section, layer))
    }

    /// Puts a loop there, or takes it away.
    pub fn put(&mut self, section: u32, layer: u32, sound: Option<u32>) {
        let known = self.cells.iter_mut();
        let mut known = known.filter(|cell| (cell.section, cell.layer) == (section, layer));
        match (known.next(), sound) {
            (Some(cell), Some(sound)) => cell.sound = sound,
            (Some(_), None) => self
                .cells
                .retain(|cell| (cell.section, cell.layer) != (section, layer)),
            (None, Some(sound)) => self.cells.push(Cell {
                section,
                layer,
                sound,
                volume: 1.0,
            }),
            (None, None) => {}
        }
    }

    pub fn sounds(&self) -> impl Iterator<Item = u32> {
        let cells = self.cells.iter().map(|cell| cell.sound);
        cells.chain(self.hits.iter().map(|hit| hit.sound))
    }

    /// Forgets the sounds that are gone.
    pub fn keep_sounds(&mut self, is_there: impl Fn(u32) -> bool) {
        self.cells.retain(|cell| is_there(cell.sound));
        self.hits.retain(|hit| is_there(hit.sound));
    }

    /// How loud a layer is with what scripts said.
    pub fn level(&self, layer: &Layer, values: &Values) -> f32 {
        let Some(by) = &layer.by else { return 1.0 };
        let usual = self.parameters.iter();
        let mut usual = usual.filter(|known| word(&known.name) == word(by));
        layer.level(match values.get(&word(by)) {
            Some(Value::Number(value)) => *value,
            _ => usual.next().map_or(0.0, |known| known.value),
        })
    }

    /// The section that scripts asked for last.
    pub fn wanted(&self, values: &Values) -> Option<u32> {
        let Some(Value::Word(wanted)) = values.get(&word(SECTION)) else {
            return None;
        };
        let mut sections = self.sections.iter();
        let section = sections.find(|known| word(&known.name) == *wanted);
        section.map(|known| known.id)
    }

    /// How long it takes until it is over, in seconds. Nothing if it never is.
    pub fn lasts(&self) -> Option<f32> {
        let mut seen = HashSet::new();
        let mut bars = 0;
        let mut next = self.sections.first()?;
        while seen.insert(next.id) {
            bars += next.bars;
            match next.then {
                Then::Repeats => return None,
                Then::Ends => return Some((bars * self.beats) as f32 * 60.0 / self.tempo),
                Then::Goes(id) => next = self.section(id)?,
            }
        }
        None
    }

    pub fn check(&self) -> Result<(), String> {
        let within =
            |what: &str, value: f32, [low, high]: [f32; 2]| match (low..=high).contains(&value) {
                true => Ok(()),
                false => Err(format!("the {what} should be from {low} to {high}")),
            };
        let whole = |[low, high]: [u32; 2]| [low as f32, high as f32];
        within("tempo", self.tempo, TEMPO)?;
        within("number of beats in a bar", self.beats as f32, whole(BEATS))?;
        let fits = (1..=MOST_SECTIONS).contains(&self.sections.len())
            && (1..=MOST_LAYERS).contains(&self.layers.len())
            && self.hits.len() <= MOST_HITS;
        if !fits {
            return Err(format!(
                "music has 1 to {MOST_SECTIONS} sections, 1 to {MOST_LAYERS} layers and up to {MOST_HITS} short hits"
            ));
        }
        let mut ids = HashSet::from([0]);
        let sections = self.sections.iter().map(|known| (known.id, &known.name));
        let layers = self.layers.iter().map(|known| (known.id, &known.name));
        let hits = self.hits.iter().map(|known| (known.id, &known.name));
        for (what, all) in [
            ("sections", sections.collect::<Vec<_>>()),
            ("layers", layers.collect()),
            ("short hits", hits.collect()),
        ] {
            let mut names = HashSet::new();
            for (id, name) in all {
                if name.trim().is_empty() {
                    return Err(format!("one of the {what} has no name"));
                }
                if !names.insert(word(name)) {
                    return Err(format!("two {what} are called {name}"));
                }
                if !ids.insert(id) {
                    return Err("two parts have the same id".into());
                }
            }
        }
        let mut names = HashSet::from([word(SECTION)]);
        for known in &self.parameters {
            if known.name.trim().is_empty() || !names.insert(word(&known.name)) {
                return Err(format!(
                    "{:?} can't be the name of a parameter here",
                    known.name
                ));
            }
            within("value of a parameter", known.value, LEVEL)?;
        }
        for section in &self.sections {
            within(
                "length of a section in bars",
                section.bars as f32,
                whole(BARS),
            )?;
            within("fade of a section", section.fade, FADE)?;
            within("volume of a section", section.volume, VOLUME)?;
            if matches!(section.then, Then::Goes(id) if self.section(id).is_none()) {
                return Err(format!(
                    "after {} comes a section that isn't there",
                    section.name
                ));
            }
        }
        for layer in &self.layers {
            within("level of a layer", layer.silent_at, LEVEL)?;
            within("level of a layer", layer.full_at, LEVEL)?;
            let by = layer.by.as_deref().map(word);
            let mut known = self.parameters.iter().map(|known| word(&known.name));
            if by.is_some_and(|by| !known.any(|known| known == by)) {
                return Err(format!(
                    "{} gets louder with a parameter that isn't there",
                    layer.name
                ));
            }
        }
        let mut places = HashSet::new();
        for cell in &self.cells {
            within("volume of a loop", cell.volume, VOLUME)?;
            let has_layer = self.layers.iter().any(|known| known.id == cell.layer);
            if self.section(cell.section).is_none()
                || !has_layer
                || !places.insert((cell.section, cell.layer))
            {
                return Err("a loop is in no section or layer, or in the place of another".into());
            }
        }
        for hit in &self.hits {
            within("volume of a short hit", hit.volume, VOLUME)?;
        }
        Ok(())
    }
}

/// One more time that something was hit, by what scripts call it.
pub fn hit(values: &mut Values, name: u64) {
    let before = match values.get(&name) {
        Some(Value::Number(count)) => *count,
        _ => 0.0,
    };
    // Large numbers have no room for one more.
    let next = if before >= 1e6 { 1.0 } else { before + 1.0 };
    values.insert(name, Value::Number(next));
}

/// Where values count how often a section was asked for. No short hit has this number, also not one that is called
/// Section.
pub fn asked() -> u64 {
    !hit_word(SECTION)
}

/// Asks for a section. The same one can be asked for again later.
pub fn go_to(values: &mut Values, section: u64) {
    values.insert(word(SECTION), Value::Word(section));
    hit(values, asked());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_belongs_to_nothing_goes() {
        let mut music = Music::default();
        let first = music.sections[0].id;
        let second = music.add_section().unwrap();
        let layer = music.layers[0].id;
        music.sections[0].then = Then::Goes(second);
        music.put(first, layer, Some(5));
        music.put(second, layer, Some(6));
        music.put(second, layer, Some(7));
        music.louden(layer, Some("Danger"));
        music.check().unwrap();
        assert_eq!(music.sounds().collect::<Vec<_>>(), [5, 7]);
        music.rename_parameter("danger", "Fear");
        assert_eq!(music.layers[0].by.as_deref(), Some("Fear"));
        music.remove(second);
        music.louden(layer, None);
        music.check().unwrap();
        assert_eq!(music.sections[0].then, Then::Repeats);
        assert!(music.parameters.is_empty());
        assert_eq!(music.cells.len(), 1);
        // The last ones stay.
        music.remove(first);
        music.remove(layer);
        music.check().unwrap();
        assert_eq!((music.sections.len(), music.layers.len()), (1, 1));
        music.parameters.push(Parameter {
            name: "section".into(),
            value: 0.0,
        });
        music.check().unwrap_err();
        let text = serde_json::to_string(&music).unwrap();
        assert!(serde_json::from_str::<Music>(&text).unwrap() == music);
    }

    #[test]
    fn things_wait_for_their_beat() {
        let when = |starts: Starts, now: f64| starts.when(now, 8.0, 32.0, 4.0);
        assert_eq!(when(Starts::Beat, 9.2), 10.0);
        assert_eq!(when(Starts::HalfBeat, 9.2), 9.5);
        assert_eq!(when(Starts::Bar, 9.2), 12.0);
        assert_eq!(when(Starts::FourBars, 9.2), 24.0);
        assert_eq!(when(Starts::FourBars, 39.0), 40.0);
        assert_eq!(when(Starts::End, 9.2), 40.0);
        assert_eq!(bars_of(8.1, 120.0, 4), 4);
        assert_eq!(bars_of(0.1, 120.0, 4), 1);
    }
}
