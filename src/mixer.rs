//! The Mixer as it is saved: groups of sounds, one inside another, each with a volume, a limit of how many
//! play at once, effects, and a group that it makes way for. bus.rs does this to the sound itself, and
//! mixer_ui.rs shows it.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use crate::{document::Document, material_editor::free_name};

/// The group that all others are in. It is always there, and the first one.
pub const MASTER: u32 = 0;
/// In decibels. At the lower end, nothing is left.
pub const VOLUME: [f32; 2] = [-60.0, 6.0];
pub const AT_ONCE: [u32; 2] = [1, 256];
pub const MASTER_AT_ONCE: u32 = 128;
/// How much quieter a group gets to make way, in decibels.
pub const QUIETER: [f32; 2] = [0.0, 40.0];
/// How long that takes, in seconds.
pub const GOES_DOWN: [f32; 2] = [0.01, 5.0];
pub const COMES_BACK: [f32; 2] = [0.01, 10.0];
/// Tones, in hertz.
pub const TONES: [f32; 2] = [20.0, 20_000.0];
pub const PART: [f32; 2] = [0.0, 1.0];
pub const COMPRESSES: [f32; 2] = [-60.0, 0.0];
pub const STRENGTH: [f32; 2] = [1.0, 20.0];
pub const LIMITS: [f32; 2] = [-20.0, 0.0];
/// How important a sound is when not all can play.
pub const PRIORITY: [f32; 2] = [1.0, 10.0];
pub const USUAL_PRIORITY: f32 = 5.0;
pub const MOST_GROUPS: usize = 64;

/// What happens when more sounds want to play than a group allows.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhenFull {
    #[default]
    QuietestStops,
    FarthestStops,
    OldestStops,
    NewDontStart,
}

impl WhenFull {
    pub const ALL: [(&'static str, Self); 4] = [
        ("The quietest stops", Self::QuietestStops),
        ("The farthest stops", Self::FarthestStops),
        ("The oldest stops", Self::OldestStops),
        ("New ones don’t start", Self::NewDontStart),
    ];
}

/// A group gets quieter while another one is heard, which is also called ducking.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct MakeWay {
    /// The group that is heard better then.
    pub group: Option<u32>,
    pub by: f32,
    pub down: f32,
    pub back: f32,
}

impl Default for MakeWay {
    fn default() -> Self {
        Self {
            group: None,
            by: 9.0,
            down: 0.15,
            back: 0.8,
        }
    }
}

/// An effect that can be switched off without losing its number.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Effect {
    pub on: bool,
    pub at: f32,
}

impl Effect {
    const fn off(at: f32) -> Self {
        Self { on: false, at }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    /// Takes away deep tones below this, in hertz.
    pub low_cut: Effect,
    /// Takes away high tones above this.
    pub high_cut: Effect,
    /// How much goes to the echo of the place, from 0 to 1.
    pub echo: Effect,
    /// What is louder than this is held back, in decibels.
    pub compressor: Effect,
    /// With 4, one of four decibels is left.
    pub strength: f32,
    /// Nothing gets louder than this.
    pub limiter: Effect,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            low_cut: Effect::off(80.0),
            high_cut: Effect::off(12_000.0),
            echo: Effect::off(0.3),
            compressor: Effect::off(-18.0),
            strength: 4.0,
            limiter: Effect::off(-1.0),
        }
    }
}

impl Effects {
    pub fn count(&self) -> usize {
        let all = [
            self.low_cut,
            self.high_cut,
            self.echo,
            self.compressor,
            self.limiter,
        ];
        all.iter().filter(|effect| effect.on).count()
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Group {
    pub id: u32,
    pub name: String,
    /// The group that it is in. Its volume and effects count for this one too.
    pub inside: u32,
    /// In decibels: 0 leaves it as it is.
    pub volume: f32,
    pub muted: bool,
    /// Only groups with this are heard, if there are any.
    pub solo: bool,
    /// How many of its sounds play at once, with those of the groups in it.
    pub at_once: u32,
    pub when_full: WhenFull,
    pub make_way: MakeWay,
    pub effects: Effects,
}

impl Default for Group {
    fn default() -> Self {
        Self {
            id: MASTER,
            name: "Master".into(),
            inside: MASTER,
            volume: 0.0,
            muted: false,
            solo: false,
            at_once: 32,
            when_full: WhenFull::default(),
            make_way: MakeWay::default(),
            effects: Effects::default(),
        }
    }
}

impl Group {
    fn new(id: u32, name: &str, inside: u32) -> Self {
        Self {
            id,
            name: name.into(),
            inside,
            ..Self::default()
        }
    }

    /// How much its volume is, where 1 leaves it as it is.
    pub fn gain(&self) -> f32 {
        gain(self.volume)
    }

    fn check(&self) -> Result<(), String> {
        let effects = &self.effects;
        let all = [
            (self.volume, VOLUME),
            (self.make_way.by, QUIETER),
            (self.make_way.down, GOES_DOWN),
            (self.make_way.back, COMES_BACK),
            (effects.low_cut.at, TONES),
            (effects.high_cut.at, TONES),
            (effects.echo.at, PART),
            (effects.compressor.at, COMPRESSES),
            (effects.strength, STRENGTH),
            (effects.limiter.at, LIMITS),
        ];
        let fits = |(value, [low, high]): &(f32, [f32; 2])| (*low..=*high).contains(value);
        if !all.iter().all(fits) || !(AT_ONCE[0]..=AT_ONCE[1]).contains(&self.at_once) {
            return Err(format!("the group {:?} has a wrong number", self.name));
        }
        Ok(())
    }
}

/// From decibels. The lowest volume is silent.
pub fn gain(decibels: f32) -> f32 {
    if decibels <= VOLUME[0] {
        0.0
    } else {
        10f32.powf(decibels / 20.0)
    }
}

pub fn decibels(gain: f32) -> f32 {
    (20.0 * gain.log10()).max(-90.0)
}

/// Why a group is not heard.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Off {
    /// The group that is muted: itself, or one around it.
    Muted(u32),
    /// Others have Solo.
    NotInSolo,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Mixer {
    /// `MASTER` is the first.
    pub groups: Vec<Group>,
    /// The highest id that any group had. A new one never gets that of one that was deleted, which objects
    /// in other scenes can still have.
    #[serde(default)]
    last: u32,
    /// The group that was around each deleted one, for what still has that one: other scenes, and a game
    /// that plays.
    #[serde(default)]
    gone: BTreeMap<u32, u32>,
}

impl Default for Mixer {
    /// Only the group with everything, which changes nothing. Projects from before there was a Mixer have it.
    fn default() -> Self {
        let master = Group {
            at_once: AT_ONCE[1],
            ..Group::default()
        };
        Self {
            groups: vec![master],
            last: MASTER,
            gone: BTreeMap::new(),
        }
    }
}

impl Mixer {
    /// What a new project starts with.
    pub fn starter() -> Self {
        let mut new = Self::default();
        let names = ["Music", "Voices", "Ambience", "Effects"];
        let groups = (1..)
            .zip(names)
            .map(|(id, name)| Group::new(id, name, MASTER));
        new.groups.extend(groups);
        new.groups[0].at_once = MASTER_AT_ONCE;
        new.groups[0].effects.limiter.on = true;
        new.last = names.len() as u32;
        new
    }

    /// Files leave it out then.
    pub fn is_plain(mixer: &Arc<Self>) -> bool {
        **mixer == Self::default()
    }

    pub fn group(&self, id: u32) -> Option<&Group> {
        self.groups.iter().find(|group| group.id == id)
    }

    pub fn group_mut(&mut self, id: u32) -> Option<&mut Group> {
        self.groups.iter_mut().find(|group| group.id == id)
    }

    pub fn called(&self, name: &str) -> Option<&Group> {
        self.groups.iter().find(|group| group.name == name)
    }

    /// The group, or the one with everything if it is gone.
    pub fn known(&self, id: Option<u32>) -> u32 {
        id.and_then(|id| self.left_of(id)).unwrap_or(MASTER)
    }

    /// This group, or what is left around it if it was deleted.
    fn left_of(&self, id: u32) -> Option<u32> {
        let mut id = id;
        for _ in 0..=self.gone.len() {
            if self.group(id).is_some() {
                return Some(id);
            }
            id = *self.gone.get(&id)?;
        }
        None
    }

    /// A group and all around it, from the inside. The last is `MASTER`.
    pub fn around(&self, id: u32) -> impl Iterator<Item = &Group> {
        let mut next = self.group(id);
        let all = std::iter::from_fn(move || {
            let group = next?;
            next = (group.id != MASTER)
                .then(|| self.group(group.inside))
                .flatten();
            Some(group)
        });
        // A broken file could have a circle.
        all.take(self.groups.len())
    }

    /// If a group is another one, or somewhere in it.
    pub fn is_in(&self, id: u32, other: u32) -> bool {
        self.around(id).any(|group| group.id == other)
    }

    pub fn inside(&self, id: u32) -> impl Iterator<Item = &Group> {
        let groups = self.groups.iter();
        groups.filter(move |group| group.id != MASTER && group.inside == id)
    }

    /// All groups with how deep each is, every one before those in it.
    pub fn order(&self) -> Vec<(&Group, usize)> {
        let mut found = Vec::new();
        let mut waiting = vec![(MASTER, 0)];
        while let Some((id, depth)) = waiting.pop() {
            found.extend(self.group(id).map(|group| (group, depth)));
            let inside: Vec<_> = self.inside(id).map(|group| (group.id, depth + 1)).collect();
            waiting.extend(inside.into_iter().rev());
        }
        found
    }

    pub fn has_solo(&self) -> bool {
        self.groups.iter().any(|group| group.solo)
    }

    /// Why sounds of a group are not heard, if they aren't.
    pub fn is_off(&self, id: u32) -> Option<Off> {
        if let Some(muted) = self.around(id).find(|group| group.muted) {
            return Some(Off::Muted(muted.id));
        }
        let is_left_out = self.has_solo() && !self.around(id).any(|group| group.solo);
        is_left_out.then_some(Off::NotInSolo)
    }

    /// If nothing of a group is heard, also not what is in groups inside of it.
    pub fn is_quiet(&self, id: u32) -> bool {
        match self.is_off(id) {
            Some(Off::NotInSolo) => {
                let mut groups = self.groups.iter();
                !groups.any(|group| group.solo && self.is_in(group.id, id))
            }
            off => off.is_some(),
        }
    }

    /// If one could make way for the other. Neither can be around the other, which would hear itself.
    pub fn can_make_way(&self, id: u32, other: u32) -> bool {
        !self.is_in(id, other) && !self.is_in(other, id)
    }

    fn free_name(&self, name: &str, except: Option<u32>) -> String {
        let others = self.groups.iter().filter(|group| Some(group.id) != except);
        let others: Vec<_> = others.map(|group| group.name.as_str()).collect();
        let name = match name.trim() {
            "" => "New Group",
            name => name,
        };
        free_name(name, &others)
    }

    pub fn add(&mut self, name: &str, inside: u32) -> Result<u32, String> {
        if self.groups.len() >= MOST_GROUPS {
            return Err(format!("There can be up to {MOST_GROUPS} groups."));
        }
        if self.group(inside).is_none() {
            return Err("There is no such group.".into());
        }
        let most = self.groups.iter().map(|group| group.id).max().unwrap_or(0);
        let id = most
            .max(self.last)
            .checked_add(1)
            .ok_or("There is no number left.")?;
        self.last = id;
        let new = Group::new(id, &self.free_name(name, None), inside);
        self.groups.push(new);
        Ok(id)
    }

    /// Puts this in the place of the group with the same id. Changes nothing if that can't be.
    pub fn change(&mut self, mut new: Group) -> Result<(), String> {
        let known = self.group(new.id).ok_or("There is no such group.")?;
        if new.id == MASTER {
            new.name.clone_from(&known.name);
            new.solo = false;
            new.make_way.group = None;
            new.inside = MASTER;
        } else if new.inside != known.inside {
            if self.group(new.inside).is_none() {
                return Err("There is no such group.".into());
            }
            if self.is_in(new.inside, new.id) {
                return Err("A group can't be inside of itself.".into());
            }
        }
        if new.name != known.name {
            new.name = self.free_name(&new.name, Some(new.id));
        }
        new.check()?;
        let has_moved = known.inside != new.inside;
        let fits = |other: u32| self.group(other).is_some() && self.can_make_way(new.id, other);
        // One that moves stops making way instead, if it can't from there.
        if !has_moved && !new.make_way.group.is_none_or(fits) {
            return Err("It can't make way for this group.".into());
        }
        if has_moved {
            // The last one in its new group.
            self.groups.retain(|group| group.id != new.id);
            self.groups.push(new);
        } else {
            let known = self.group_mut(new.id).expect("it was found");
            *known = new;
        }
        self.forget_ways();
        Ok(())
    }

    /// Takes away what groups can't make way for any more.
    fn forget_ways(&mut self) {
        let wrong = self.groups.iter().filter(|group| {
            let way = group.make_way.group;
            way.is_some_and(|other| {
                self.group(other).is_none() || !self.can_make_way(group.id, other)
            })
        });
        let wrong: HashSet<u32> = wrong.map(|group| group.id).collect();
        for group in &mut self.groups {
            if wrong.contains(&group.id) {
                group.make_way.group = None;
            }
        }
    }

    /// Finds what a file can have wrong.
    fn check(&mut self) -> Result<(), String> {
        if self.groups.first().is_none_or(|group| group.id != MASTER) {
            return Err("the Mixer has no Master".into());
        }
        if self.groups.len() > MOST_GROUPS {
            return Err(format!("the Mixer has more than {MOST_GROUPS} groups"));
        }
        let mut ids = HashSet::new();
        for group in &self.groups {
            group.check()?;
            if !ids.insert(group.id) {
                return Err(format!("the group {:?} has the id of another", group.name));
            }
            if self.around(group.id).last().map(|last| last.id) != Some(MASTER) {
                return Err(format!("the group {:?} is in no other", group.name));
            }
        }
        self.forget_ways();
        Ok(())
    }
}

impl Document {
    /// The group of a sound that plays: what the object says, or else what the sound does.
    pub fn group_of(&self, sound: u32, own: Option<u32>) -> Option<u32> {
        own.or_else(|| self.sound(sound)?.group)
    }

    pub fn check_mixer(&mut self) -> Result<(), String> {
        let mut mixer = Mixer::clone(&self.mixer);
        mixer.check()?;
        if mixer != *self.mixer {
            self.mixer = mixer.into();
        }
        self.forget_groups();
        Ok(())
    }

    /// What has a deleted group gets the one that was around it, and none if that isn't known.
    pub fn forget_groups(&mut self) {
        let mixer = self.mixer.clone();
        self.regroup(|group| mixer.left_of(group));
    }

    /// Gives everything that is in a group another one, or none.
    fn regroup(&mut self, to: impl Fn(u32) -> Option<u32>) {
        for sound in &mut self.sounds {
            let new = sound.group.and_then(&to);
            if new != sound.group {
                Arc::make_mut(sound).group = new;
            }
        }
        for known in &mut self.reusables {
            let group = known.object.sound.as_ref().and_then(|own| own.group);
            if group.and_then(&to) != group {
                let own = Arc::make_mut(known).object.sound.as_mut();
                own.expect("it has a group").group = group.and_then(&to);
            }
        }
        for own in (self.objects.iter_mut()).filter_map(|object| object.sound.as_mut()) {
            own.group = own.group.and_then(&to);
        }
    }

    /// Deletes a group. What was in it is in the one around it then. In other scenes, too, once
    /// they are opened.
    pub fn delete_group(&mut self, id: u32) -> Result<(), String> {
        if id == MASTER {
            return Err("The Master is for everything, so it can't be deleted.".into());
        }
        let group = self.mixer.group(id).ok_or("There is no such group.")?;
        let around = group.inside;
        let mixer = Arc::make_mut(&mut self.mixer);
        mixer.last = mixer.last.max(id);
        mixer.gone.insert(id, around);
        mixer.groups.retain(|group| group.id != id);
        for group in &mut mixer.groups {
            if group.inside == id {
                group.inside = around;
            }
        }
        mixer.forget_ways();
        self.regroup(|group| Some(if group == id { around } else { group }));
        Ok(())
    }

    /// How many sounds of the assets, and objects with a group of their own, are in each group and in
    /// those inside of it.
    pub fn group_users(&self) -> HashMap<u32, usize> {
        let mut users = HashMap::new();
        let sounds = self.sounds.iter().map(|sound| sound.group);
        let objects = self.all_objects();
        let objects = objects.filter_map(|object| Some(Some(object.sound.as_ref()?.group?)));
        for group in sounds.chain(objects) {
            for group in self.mixer.around(self.mixer.known(group)) {
                *users.entry(group.id).or_default() += 1;
            }
        }
        users
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_steps() -> (Mixer, u32) {
        let mut mixer = Mixer::starter();
        let effects = mixer.called("Effects").unwrap().id;
        let steps = mixer.add("Steps", effects).unwrap();
        (mixer, steps)
    }

    #[test]
    fn groups_are_listed_before_those_inside() {
        let (mut mixer, steps) = with_steps();
        mixer.add("Steps", MASTER).unwrap();
        let names = |mixer: &Mixer| -> Vec<(String, usize)> {
            let order = mixer.order().into_iter();
            order
                .map(|(group, depth)| (group.name.clone(), depth))
                .collect()
        };
        let order = names(&mixer);
        assert_eq!(order[4], ("Effects".into(), 1));
        assert_eq!(order[5], ("Steps".into(), 2));
        assert!(order[6].0 != "Steps" && order[6].1 == 1);
        // Into another one, but never into itself.
        let mut moved = mixer.group(steps).unwrap().clone();
        moved.inside = mixer.called("Music").unwrap().id;
        mixer.change(moved).unwrap();
        assert_eq!(names(&mixer)[2], ("Steps".into(), 2));
        let mut music = mixer.called("Music").unwrap().clone();
        music.inside = steps;
        assert!(mixer.change(music).is_err());
    }

    #[test]
    fn mute_and_solo_count_for_what_is_inside() {
        let (mut mixer, steps) = with_steps();
        let effects = mixer.group(steps).unwrap().inside;
        let music = mixer.called("Music").unwrap().id;
        mixer.group_mut(effects).unwrap().muted = true;
        assert_eq!(mixer.is_off(steps), Some(Off::Muted(effects)));
        assert_eq!(mixer.is_off(music), None);
        mixer.group_mut(effects).unwrap().muted = false;
        mixer.group_mut(steps).unwrap().solo = true;
        assert_eq!(mixer.is_off(steps), None);
        assert_eq!(mixer.is_off(effects), Some(Off::NotInSolo));
        // Something in it is heard.
        assert!(!mixer.is_quiet(effects) && mixer.is_quiet(music));
    }

    #[test]
    fn a_group_that_is_deleted_leaves_its_sounds_to_the_one_around_it() {
        let mut document = Document::default();
        let (mut mixer, steps) = with_steps();
        let effects = mixer.group(steps).unwrap().inside;
        let music = mixer.called("Music").unwrap().id;
        mixer.group_mut(music).unwrap().make_way.group = Some(steps);
        document.mixer = mixer.into();
        document.objects[1].sound = Some(crate::sounds::ObjectSound {
            group: Some(steps),
            ..Default::default()
        });
        assert_eq!(document.group_users().get(&effects), Some(&1));
        let mut other = document.clone();
        document.delete_group(steps).unwrap();
        let own = document.objects[1].sound.as_ref().unwrap();
        assert_eq!(own.group, Some(effects));
        assert_eq!(document.mixer.group(music).unwrap().make_way.group, None);
        assert!(document.delete_group(MASTER).is_err());
        // Another scene, which still has it.
        other.mixer = document.mixer.clone();
        assert_eq!(other.mixer.known(Some(steps)), effects);
        document.delete_group(effects).unwrap();
        assert_eq!(document.mixer.known(Some(steps)), MASTER);
        other.forget_groups();
        assert_eq!(
            other.objects[1].sound.as_ref().unwrap().group,
            Some(effects)
        );
        let new = Arc::make_mut(&mut document.mixer)
            .add("Radio", MASTER)
            .unwrap();
        assert!(new > steps, "another scene can still have the old one");
    }

    #[test]
    fn a_group_makes_no_way_for_one_around_it() {
        let (mut mixer, steps) = with_steps();
        let mut group = mixer.group(steps).unwrap().clone();
        group.make_way.group = Some(group.inside);
        group.volume = -12.0;
        let before = mixer.clone();
        assert!(mixer.change(group.clone()).is_err());
        assert!(mixer == before, "nothing of it is taken over");
        group.make_way.group = Some(mixer.called("Music").unwrap().id);
        mixer.change(group.clone()).unwrap();
        // Moved into that one, it would make way for itself.
        group.inside = group.make_way.group.unwrap();
        mixer.change(group).unwrap();
        assert_eq!(mixer.group(steps).unwrap().make_way.group, None);
    }

    #[test]
    fn broken_mixers_are_refused() {
        let broken = |change: &dyn Fn(&mut Mixer)| {
            let mut mixer = Mixer::starter();
            change(&mut mixer);
            mixer.check().is_err()
        };
        assert!(!broken(&|_| {}));
        assert!(broken(&|mixer| mixer.groups.clear()));
        assert!(broken(&|mixer| mixer.groups[1].id = 2));
        assert!(broken(&|mixer| mixer.groups[1].inside = 99));
        assert!(broken(&|mixer| mixer.groups[1].volume = f32::NAN));
        assert!(broken(&|mixer| {
            (mixer.groups[1].inside, mixer.groups[2].inside) = (2, 1);
        }));
    }
}
