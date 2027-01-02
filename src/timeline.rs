//! The Animation tab: choosing a clip, recording, and editing keys along a line of time.

use egui::{
    Align, Color32, DragValue, Id, Layout, Margin, PointerButton, Popup, Pos2, Rect, Response,
    ScrollArea, Sense, Shape as Drawing, Stroke, StrokeKind, TextEdit, Ui, Vec2, pos2, vec2,
};
use glam::Vec3;

use crate::{
    animation::{Easing, Key, LONGEST, Moves, Property, STEP, Track, snapped_time},
    document::{LightType, Object, Shape},
    editor::{Below, Command, Editor, Play},
    editor_ui::{COMMAND, shape_icon},
    icons,
    sounds::VOLUME,
    widgets::*,
};

/// Everything in the Animation menu.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    /// Plays the clip in the viewport, or stops it where it is.
    Preview,
    Record,
    /// For what is animated of the selected object, or for its place if nothing is yet.
    AddKeys,
    /// Adds a key for one property of the selected object, or removes the one that is there.
    ToggleKey(Property),
    /// Lets a sound play at the current time, from the selected object. Without one, it is that of the
    /// object or the first of the assets.
    AddSound(Option<u32>),
    /// Changes the selected keys of sounds.
    SetSound(u32),
    SoundVolume(f32),
    DeleteKeys,
    /// Copies the selected keys to the current time.
    DuplicateKeys,
    Ease(Easing),
    /// To the next key of what is shown, or the one before.
    NextKey,
    PreviousKey,
    /// A step of time forward or back.
    Forward,
    Back,
    NewClip,
    RemoveClip,
    Choose(u32),
}

/// A key of the chosen clip.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct KeyId {
    object: usize,
    property: Property,
    time: f32,
}

/// Keys that follow the mouse until its button is let go.
struct KeyDrag {
    /// The time that the mouse took hold of.
    from: f32,
    keys: Vec<KeyId>,
    /// The keys of every object as they were.
    before: Vec<Vec<Track>>,
}

#[derive(Default)]
pub struct Timeline {
    /// The `id` of the chosen clip. The first one if it doesn't exist.
    clip: Option<u32>,
    pub time: f32,
    pub playing: bool,
    pub recording: bool,
    selected: Vec<KeyId>,
    drag: Option<KeyDrag>,
    /// Where a rectangle around keys was started, and the keys that were selected before.
    boxed: Option<(Pos2, Vec<KeyId>)>,
    /// The part that is seen, in seconds: where it starts and how long it is. Otherwise all of it.
    part: Option<(f32, f32)>,
}

impl Timeline {
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some() || self.boxed.is_some()
    }

    pub fn has_selected_keys(&self) -> bool {
        !self.selected.is_empty()
    }

    pub fn select_nothing(&mut self) {
        self.selected.clear();
        self.drag = None;
        self.boxed = None;
    }

    #[cfg(test)]
    pub fn select_key(&mut self, object: usize, property: Property, time: f32) {
        self.selected.push(KeyId {
            object,
            property,
            time,
        });
    }
}

pub fn track_of(tracks: &[Track], clip: u32, property: Property) -> Option<&Track> {
    let mut tracks = tracks.iter();
    tracks.find(|track| track.clip == clip && track.property == property)
}

/// Adds a key, or changes the one that is there.
pub fn set_key(tracks: &mut Vec<Track>, clip: u32, property: Property, key: Key) {
    let known = |track: &Track| track.clip == clip && track.property == property;
    let index = tracks.iter().position(known).unwrap_or_else(|| {
        tracks.push(Track {
            clip,
            property,
            keys: Vec::new(),
        });
        tracks.len() - 1
    });
    let keys = &mut tracks[index].keys;
    keys.retain(|other| other.time != key.time);
    let place = keys.partition_point(|other| other.time < key.time);
    keys.insert(place, key);
}

/// Removes a key, and its track if that was the last one.
pub fn take_key(tracks: &mut Vec<Track>, clip: u32, property: Property, time: f32) -> Option<Key> {
    let known = |track: &Track| track.clip == clip && track.property == property;
    let index = tracks.iter().position(known)?;
    let keys = &mut tracks[index].keys;
    let key = keys.remove(keys.iter().position(|key| key.time == time)?);
    if keys.is_empty() {
        tracks.remove(index);
    }
    Some(key)
}

/// How long a game goes on under a menu that is there from its start, in seconds.
const STARTS: f32 = 0.1;

impl Editor {
    /// The clip that the Animation tab is about.
    pub fn chosen_clip(&self) -> Option<u32> {
        let clips = &self.document.clips;
        let chosen = |id: &u32| clips.iter().any(|clip| clip.id == *id);
        (self.timeline.clip.filter(chosen)).or_else(|| clips.first().map(|clip| clip.id))
    }

    /// The clip that objects are shown in, while editing.
    pub fn previewed_clip(&self) -> Option<u32> {
        let is_open = self.play == Play::Stopped && self.below == Below::Animation;
        self.chosen_clip()
            .filter(|_| is_open && self.example.is_none())
    }

    pub fn is_recording(&self) -> bool {
        self.timeline.recording && self.previewed_clip().is_some()
    }

    pub fn moves(&self) -> Moves {
        if self.previewed_clip().is_none() && self.is_previewing_characters() {
            // Everything else stays where it was put.
            Moves::Nothing
        } else if self.play != Play::Stopped || self.document.clips.is_empty() {
            Moves::Game
        } else {
            self.previewed_clip().map_or(Moves::Nothing, Moves::Clip)
        }
    }

    /// The time that the scene is drawn at.
    pub fn shown_time(&self) -> f32 {
        match self.previewed_clip() {
            Some(clip) => self.timeline.time.min(self.length(clip)),
            None if self.play == Play::Stopped => self.character_time.unwrap_or(self.time),
            None => self.time,
        }
    }

    fn length(&self, clip: u32) -> f32 {
        self.document.clip(clip).map_or(0.0, |clip| clip.length)
    }

    /// An object with the values that it is seen with.
    pub fn shown(&self, object: &Object) -> Object {
        self.document.posed(object, self.moves(), self.shown_time())
    }

    /// Lets time pass.
    pub fn advance(&mut self, seconds: f32) {
        if self.play == Play::Playing {
            self.overlay.go_on(seconds);
            // At the start, scripts first place the camera and everything else.
            if !self.overlay.pauses() || self.time < STARTS {
                self.time += seconds;
            }
        }
        if let Some(time) = &mut self.character_time {
            *time += seconds;
        }
        if !self.timeline.playing {
            return;
        }
        let Some(clip) = self.previewed_clip().and_then(|id| self.document.clip(id)) else {
            self.timeline.playing = false;
            return;
        };
        let time = self.timeline.time + seconds;
        self.timeline.time = clip.local(time);
        self.timeline.playing = clip.repeats || time < clip.length;
    }

    /// Changes an object to what somebody made of the shown one. Whatever has keys in the clip gets
    /// a key at the current time, and so does everything else while recording.
    pub fn change(&mut self, index: usize, mut new: Object) {
        let Some(clip) = self.previewed_clip() else {
            self.document.objects[index] = new;
            return;
        };
        let shown = self.shown(&self.document.objects[index]);
        if Property::ALL
            .iter()
            .any(|property| property.of(&shown) != property.of(&new))
        {
            self.pause();
        }
        let time = self.shown_time();
        let recording = self.is_recording();
        let known = &self.document.objects[index];
        for property in Property::ALL {
            let (before, value) = (property.of(&shown), property.of(&new));
            let track = track_of(&known.tracks, clip, property);
            let records = recording && value != before && property.fits(new.shape);
            if track.is_none() && !records {
                continue;
            }
            property.set(&mut new, property.of(known));
            if value == before {
                continue;
            }
            let easing = Easing::default();
            if track.is_none() && time > 0.0 {
                // So that it changes from how it was, instead of always being like this.
                let first = Key {
                    time: 0.0,
                    value: before,
                    easing,
                };
                set_key(&mut new.tracks, clip, property, first);
            }
            let known = |track: &&mut Track| track.clip == clip && track.property == property;
            match new.tracks.iter_mut().find(known) {
                Some(track) => track.set(time, value),
                None => set_key(
                    &mut new.tracks,
                    clip,
                    property,
                    Key {
                        time,
                        value,
                        easing,
                    },
                ),
            }
        }
        self.document.objects[index] = new;
    }

    /// What a copy of an object is, a little to the side of it. Its keys move along.
    pub fn moved_aside(object: &Object, by: Vec3) -> Object {
        let mut object = object.clone();
        object.position += by;
        for track in &mut object.tracks {
            if track.property == Property::Location {
                track.keys.iter_mut().for_each(|key| key.value += by);
            }
        }
        object
    }

    /// Forgets selected keys that are gone.
    pub fn check_selected_keys(&mut self) {
        self.timeline.drag = None;
        let clip = self.chosen_clip();
        self.timeline.recording &= clip.is_some();
        let objects = &self.document.objects;
        self.timeline.selected.retain(|key| {
            let object = objects.get(key.object);
            object
                .zip(clip)
                .and_then(|(object, clip)| track_of(&object.tracks, clip, key.property))
                .is_some_and(|track| track.has(key.time))
        });
    }

    pub fn open_below(&mut self, below: Below) {
        self.below = below;
        self.is_below_folded = false;
        if below != Below::Animation {
            self.timeline.playing = false;
            self.timeline.recording = false;
            self.timeline.select_nothing();
        }
    }

    /// The chosen clip, or a new one if there is none.
    fn need_clip(&mut self) -> u32 {
        self.open_below(Below::Animation);
        self.chosen_clip()
            .unwrap_or_else(|| self.document.add_clip())
    }

    pub fn animate(&mut self, action: Action) {
        match action {
            Action::Preview => {
                let clip = self.need_clip();
                self.timeline.playing = !self.timeline.playing;
                self.still &= !self.timeline.playing;
                if !self.timeline.playing {
                    self.go_to_time(self.timeline.time);
                } else if self.timeline.time >= self.length(clip) {
                    self.timeline.time = 0.0;
                }
            }
            Action::Record => {
                self.need_clip();
                self.timeline.recording = !self.timeline.recording;
            }
            Action::AddKeys => {
                let Some(&index) = self.selected.last() else {
                    return;
                };
                let clip = self.need_clip();
                let object = &self.document.objects[index];
                let own = object.tracks.iter().filter(|track| track.clip == clip);
                // A sound has no value to keep.
                let own = own.filter(|track| track.property != Property::Sound);
                let mut properties: Vec<_> = own.map(|track| track.property).collect();
                if properties.is_empty() {
                    properties.push(Property::Location);
                    properties.extend(match object.shape {
                        Shape::Lamp => match object.light_type {
                            LightType::Point => &[Property::Power][..],
                            LightType::Spot => &[Property::Rotation, Property::Power],
                            LightType::Rectangle => {
                                &[Property::Rotation, Property::Scale, Property::Power]
                            }
                        },
                        _ => &[Property::Rotation, Property::Scale],
                    });
                }
                for property in properties {
                    self.add_key(index, clip, property);
                }
            }
            Action::ToggleKey(property) => {
                let Some(&index) = self.selected.last() else {
                    return;
                };
                let clip = self.need_clip();
                self.pause();
                let time = self.shown_time();
                let object = &self.document.objects[index];
                let track = track_of(&object.tracks, clip, property);
                if track.is_some_and(|track| track.has(time)) {
                    // It stays as it is seen, also without any keys.
                    let value = property.of(&self.shown(object));
                    let object = &mut self.document.objects[index];
                    take_key(&mut object.tracks, clip, property, time);
                    if track_of(&object.tracks, clip, property).is_none() {
                        property.set(object, value);
                    }
                    self.check_selected_keys();
                } else {
                    self.add_key(index, clip, property);
                }
            }
            Action::AddSound(sound) => {
                let Some(&index) = self.selected.last() else {
                    return;
                };
                let object = &self.document.objects[index];
                let sound = sound.or_else(|| object.sounds().next());
                let first = self.document.sounds.first().map(|sound| sound.id);
                let Some(sound) = sound.or(first) else {
                    return;
                };
                let clip = self.need_clip();
                self.pause();
                let time = self.shown_time();
                let key = Key {
                    time,
                    value: Vec3::new(sound as f32, 1.0, 0.0),
                    easing: Easing::Hold,
                };
                let tracks = &mut self.document.objects[index].tracks;
                set_key(tracks, clip, Property::Sound, key);
                self.timeline.selected = vec![KeyId {
                    object: index,
                    property: Property::Sound,
                    time,
                }];
            }
            Action::SetSound(sound) => self.change_sound_keys(|value| value.x = sound as f32),
            Action::SoundVolume(volume) => self.change_sound_keys(|value| value.y = volume),
            Action::DeleteKeys => {
                let Some(clip) = self.chosen_clip() else {
                    return;
                };
                for key in std::mem::take(&mut self.timeline.selected) {
                    let tracks = &mut self.document.objects[key.object].tracks;
                    take_key(tracks, clip, key.property, key.time);
                }
                self.timeline.select_nothing();
            }
            Action::DuplicateKeys => self.duplicate_keys(),
            Action::Ease(easing) => {
                let Some(clip) = self.chosen_clip() else {
                    return;
                };
                for key in &self.timeline.selected {
                    let tracks = &mut self.document.objects[key.object].tracks;
                    let mut tracks = tracks
                        .iter_mut()
                        .filter(|track| track.clip == clip && track.property == key.property);
                    let known = tracks.next().and_then(|track| {
                        track.keys.iter_mut().find(|other| other.time == key.time)
                    });
                    if let Some(known) = known {
                        known.easing = easing;
                    }
                }
            }
            Action::NextKey | Action::PreviousKey => {
                let (now, next) = (self.shown_time(), action == Action::NextKey);
                let times = self.all_keys().into_iter().map(|key| key.time);
                let found = if next {
                    times.filter(|time| *time > now).min_by(f32::total_cmp)
                } else {
                    times.filter(|time| *time < now).max_by(f32::total_cmp)
                };
                self.timeline.playing = false;
                self.timeline.time = found.unwrap_or(now);
            }
            Action::Forward => self.go_to_time(self.shown_time() + STEP),
            Action::Back => self.go_to_time(self.shown_time() - STEP),
            Action::NewClip => {
                self.open_below(Below::Animation);
                let clip = self.document.add_clip();
                self.animate(Action::Choose(clip));
            }
            Action::RemoveClip => {
                if let Some(clip) = self.chosen_clip() {
                    self.document.remove_clip(clip);
                    self.timeline = Timeline::default();
                }
            }
            Action::Choose(clip) => {
                self.timeline = Timeline {
                    clip: Some(clip),
                    ..Timeline::default()
                };
            }
        }
    }

    /// Stops there, at the nearest step.
    pub fn go_to_time(&mut self, time: f32) {
        let length = self.chosen_clip().map_or(0.0, |clip| self.length(clip));
        self.timeline.playing = false;
        self.timeline.time = snapped_time(time).clamp(0.0, length);
    }

    /// Stops the preview, so that what is changed next has a time.
    pub fn pause(&mut self) {
        if self.timeline.playing {
            self.go_to_time(self.timeline.time);
        }
    }

    fn add_key(&mut self, index: usize, clip: u32, property: Property) {
        self.pause();
        let time = self.shown_time();
        let value = property.of(&self.shown(&self.document.objects[index]));
        let tracks = &mut self.document.objects[index].tracks;
        let known = |track: &&mut Track| track.clip == clip && track.property == property;
        match tracks.iter_mut().find(known) {
            Some(track) => track.set(time, value),
            None => {
                let easing = Easing::default();
                let key = Key {
                    time,
                    value,
                    easing,
                };
                set_key(tracks, clip, property, key);
            }
        }
    }

    fn change_sound_keys(&mut self, change: impl Fn(&mut Vec3)) {
        let Some(clip) = self.chosen_clip() else {
            return;
        };
        for id in &self.timeline.selected {
            let tracks = self.document.objects[id.object].tracks.iter_mut();
            let mut own = tracks.filter(|track| {
                track.clip == clip
                    && track.property == id.property
                    && id.property == Property::Sound
            });
            let keys = own.next().map(|track| track.keys.iter_mut());
            let mut keys = keys.into_iter().flatten();
            if let Some(key) = keys.find(|key| key.time == id.time) {
                change(&mut key.value);
            }
        }
    }

    /// The sound and the volume of the first selected key, if only keys of sounds are selected.
    fn selected_sound(&self) -> Option<(u32, f32)> {
        let clip = self.chosen_clip()?;
        let keys = &self.timeline.selected;
        let first = keys.first()?;
        if keys.iter().any(|key| key.property != Property::Sound) {
            return None;
        }
        let tracks = &self.document.objects.get(first.object)?.tracks;
        let track = track_of(tracks, clip, Property::Sound)?;
        let key = track.keys.iter().find(|key| key.time == first.time)?;
        Some((key.value.x as u32, key.value.y))
    }

    /// Every key of the chosen clip.
    fn all_keys(&self) -> Vec<KeyId> {
        let clip = self.chosen_clip();
        let mut all = Vec::new();
        for (object, known) in self.document.objects.iter().enumerate() {
            let own = known.tracks.iter();
            for track in own.filter(|track| Some(track.clip) == clip) {
                all.extend(track.keys.iter().map(|key| KeyId {
                    object,
                    property: track.property,
                    time: key.time,
                }));
            }
        }
        all
    }

    fn duplicate_keys(&mut self) {
        let Some(clip) = self.chosen_clip() else {
            return;
        };
        let keys = &self.timeline.selected;
        let first = keys
            .iter()
            .map(|key| key.time)
            .fold(f32::INFINITY, f32::min);
        let (offset, length) = (self.shown_time() - first, self.length(clip));
        let mut copies = Vec::new();
        for id in keys {
            let tracks = &self.document.objects[id.object].tracks;
            let key = track_of(tracks, clip, id.property)
                .and_then(|track| track.keys.iter().find(|key| key.time == id.time));
            let time = tidy(id.time + offset);
            if let Some(&key) = key
                && time <= length
            {
                copies.push((KeyId { time, ..*id }, Key { time, ..key }));
            }
        }
        for (id, key) in &copies {
            let tracks = &mut self.document.objects[id.object].tracks;
            set_key(tracks, clip, id.property, *key);
        }
        self.timeline.selected = copies.into_iter().map(|(id, _)| id).collect();
    }

    fn start_key_drag(&mut self, from: f32) {
        self.timeline.playing = false;
        let objects = self.document.objects.iter();
        self.timeline.drag = Some(KeyDrag {
            from,
            keys: self.timeline.selected.clone(),
            before: objects.map(|object| object.tracks.clone()).collect(),
        });
    }

    /// Moves the held keys to where the mouse is. Keys that they land on are replaced, but come back
    /// if the mouse goes on.
    fn drag_keys_to(&mut self, time: f32) {
        let (Some(clip), Some(drag)) = (self.chosen_clip(), self.timeline.drag.take()) else {
            return;
        };
        let times = || drag.keys.iter().map(|key| key.time);
        let first = times().fold(f32::INFINITY, f32::min);
        let last = times().fold(0.0, f32::max);
        let offset = (time - drag.from).clamp(-first, (self.length(clip) - last).max(-first));
        for (object, tracks) in self.document.objects.iter_mut().zip(&drag.before) {
            object.tracks.clone_from(tracks);
        }
        // All are taken first, so that none lands on one that is about to move away.
        let mut taken = Vec::new();
        for id in &drag.keys {
            let tracks = &mut self.document.objects[id.object].tracks;
            if let Some(key) = take_key(tracks, clip, id.property, id.time) {
                let time = tidy(id.time + offset);
                taken.push((KeyId { time, ..*id }, Key { time, ..key }));
            }
        }
        for (id, key) in &taken {
            let tracks = &mut self.document.objects[id.object].tracks;
            set_key(tracks, clip, id.property, *key);
        }
        for (object, tracks) in self.document.objects.iter_mut().zip(&drag.before) {
            // Taking the only key of a track and putting it back must not change their order.
            let place = |track: &Track| {
                tracks
                    .iter()
                    .position(|other| (other.clip, other.property) == (track.clip, track.property))
            };
            object.tracks.sort_by_key(place);
        }
        self.timeline.selected = taken.into_iter().map(|(id, _)| id).collect();
        self.timeline.drag = Some(drag);
    }

    /// Lets go of the held keys, or puts them back.
    pub fn end_key_drag(&mut self, keep: bool) {
        self.timeline.boxed = None;
        if let Some(drag) = self.timeline.drag.take()
            && !keep
        {
            for (object, tracks) in self.document.objects.iter_mut().zip(drag.before) {
                object.tracks = tracks;
            }
            self.timeline.selected = drag.keys;
        }
    }

    /// The way of the selected object through the clip, and the places of its keys.
    pub fn trajectory(&self) -> Option<(Vec<Vec3>, Vec<Vec3>)> {
        let clip = self.previewed_clip()?;
        let object = self.selected_object().filter(|object| !object.hidden)?;
        let track = track_of(&object.tracks, clip, Property::Location)?;
        let (first, last) = (track.keys.first()?.time, track.keys.last()?.time);
        const PARTS: usize = 80;
        let line = (0..=PARTS)
            .map(|part| track.at(first + (last - first) * part as f32 / PARTS as f32))
            .collect();
        Some((line, track.keys.iter().map(|key| key.value).collect()))
    }

    pub fn animation_menu(&mut self, ui: &mut Ui) {
        let editable = self.can_edit();
        let selected = editable && !self.selected.is_empty();
        let keys = editable && self.timeline.has_selected_keys();
        let open = self.previewed_clip().is_some();
        let mut item = |ui: &mut Ui, name: &str, keys: &str, on: bool, enabled, action| {
            if menu_item(ui, name, keys, on, enabled) {
                self.commands.push(Command::Animate(action));
            }
        };
        let (recording, clip) = (self.timeline.recording, !self.document.clips.is_empty());
        item(ui, "New Clip", "", false, editable, Action::NewClip);
        let delete = editable && clip && open;
        item(ui, "Delete Clip", "", false, delete, Action::RemoveClip);
        menu_line(ui);
        item(ui, "Record", "", recording, editable, Action::Record);
        item(
            ui,
            "Preview",
            "Space",
            false,
            editable && clip,
            Action::Preview,
        );
        item(ui, "Next Key", ".", false, open, Action::NextKey);
        item(ui, "Previous Key", ",", false, open, Action::PreviousKey);
        menu_line(ui);
        item(ui, "Add Key", "K", false, selected, Action::AddKeys);
        let sounds = selected && !self.document.sounds.is_empty();
        item(ui, "Add Sound", "", false, sounds, Action::AddSound(None));
        let copy = format!("{COMMAND}D");
        item(
            ui,
            "Duplicate Keys",
            &copy,
            false,
            keys,
            Action::DuplicateKeys,
        );
        item(ui, "Delete Keys", "Delete", false, keys, Action::DeleteKeys);
        for easing in Easing::ALL {
            let name = format!("{} Keys", easing.name());
            item(ui, &name, "", false, keys, Action::Ease(easing));
        }
    }

    pub fn animation_tab(&mut self, ui: &mut Ui) {
        if self.example.is_some() {
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.label(soft(
                    "Examples can't be edited. Use File > Edit a Copy to animate a copy of this one.",
                ));
            });
            return;
        }
        let editable = self.can_edit();
        // The panel is as high as what is in it, so this takes all of the room.
        let rect = ui.available_rect_before_wrap();
        ui.allocate_rect(rect, Sense::hover());
        inside(ui, rect, |ui| {
            if !editable {
                ui.disable();
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            self.animation_bar(ui, editable);
            let line = Stroke::new(1.0, LINE);
            let top = ui.cursor().top();
            ui.painter().hline(ui.max_rect().x_range(), top, line);
            match self.chosen_clip() {
                Some(clip) => self.lanes(ui, clip, editable),
                None => {
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.label(soft(
                            "Nothing is animated yet. Select an object, press the red button, choose \
                             a time and move the object.",
                        ));
                    });
                }
            }
        });
    }

    fn animation_bar(&mut self, ui: &mut Ui, editable: bool) {
        let chosen = self.chosen_clip();
        let open = editable && chosen.is_some();
        let mut actions = Vec::new();
        bar(ui, 32.0, PANEL, 6.0, |ui| {
            if let Some(clip) = self
                .document
                .clips
                .iter_mut()
                .find(|clip| Some(clip.id) == chosen)
            {
                let field = TextEdit::singleline(&mut clip.name)
                    .margin(Margin::symmetric(7, 3))
                    .desired_width(100.0);
                let response = ui.add(field).on_hover_text("The name of the clip");
                if response.lost_focus() && clip.name.trim().is_empty() {
                    clip.name = "Clip".into();
                }
            }
            let menu = match chosen {
                Some(_) => icon_button(ui, icons::DOWN, "Clips", Look::Plain, editable),
                None => drop_button(ui, "No clip"),
            };
            Popup::menu(&menu).show(|ui| {
                for clip in &self.document.clips {
                    if menu_item(ui, &clip.name, "", Some(clip.id) == chosen, true) {
                        actions.push(Action::Choose(clip.id));
                    }
                }
                if chosen.is_some() {
                    menu_line(ui);
                }
                if menu_item(ui, "New Clip", "", false, true) {
                    actions.push(Action::NewClip);
                }
                if menu_item(ui, "Delete Clip", "", false, chosen.is_some()) {
                    actions.push(Action::RemoveClip);
                }
            });
            separator(ui);
            let mut button = |ui: &mut Ui, icon, hint: &str, look, enabled, action| {
                if icon_button(ui, icon, hint, look, enabled).clicked() {
                    actions.push(action);
                }
            };
            let recording = self.is_recording();
            let hint = match recording {
                true => "Stop recording",
                false => "Record: changes to an object become keys",
            };
            let look = Look::Filled(HALT);
            button(ui, icons::RECORD, hint, look, editable, Action::Record);
            separator(ui);
            let hint = "Previous key  ,";
            button(
                ui,
                icons::BEFORE,
                hint,
                Look::Plain,
                open,
                Action::PreviousKey,
            );
            let (icon, hint) = match self.timeline.playing {
                true => (icons::PAUSE, "Pause  Space"),
                false => (icons::PLAY, "Preview  Space"),
            };
            button(ui, icon, hint, Look::Plain, open, Action::Preview);
            let hint = "Next key  .";
            button(ui, icons::AFTER, hint, Look::Plain, open, Action::NextKey);
            ui.add_space(4.0);
            if let Some(clip) = chosen {
                let mut time = self.shown_time();
                let field = DragValue::new(&mut time)
                    .speed(0.01)
                    .range(0.0..=self.length(clip))
                    .fixed_decimals(2)
                    .suffix(" s");
                if ui.add(field).on_hover_text("The current time").changed() {
                    self.go_to_time(time);
                }
            }
            separator(ui);
            let selected = editable && !self.selected.is_empty();
            let hint = "Add a key for the selected object  K";
            button(ui, icons::KEY, hint, Look::Plain, selected, Action::AddKeys);
            ui.add_enabled_ui(selected, |ui| {
                let hint = "Play a sound here, from the selected object";
                let menu = icon_button(ui, icons::SOUND, hint, Look::Plain, selected);
                Popup::menu(&menu).show(|ui| {
                    if self.document.sounds.is_empty() {
                        ui.label(soft(
                            "Import a sound first, with File > Import > Import Sound.",
                        ));
                    }
                    ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for sound in &self.document.sounds {
                            if menu_item(ui, &sound.name, "", false, true) {
                                actions.push(Action::AddSound(Some(sound.id)));
                            }
                        }
                    });
                });
            });
            let easing = self.selected_easing();
            if let Some((sound, mut volume)) = self.selected_sound() {
                let name = self.document.sound(sound).map_or("", |sound| &sound.name);
                let menu = drop_button(ui, name);
                Popup::menu(&menu).show(|ui| {
                    ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for known in &self.document.sounds {
                            if menu_item(ui, &known.name, "", known.id == sound, true) {
                                actions.push(Action::SetSound(known.id));
                            }
                        }
                    });
                });
                menu.on_hover_text("The sound that plays at the selected keys");
                let field = DragValue::new(&mut volume)
                    .speed(0.01)
                    .range(VOLUME[0]..=VOLUME[1])
                    .fixed_decimals(2);
                if ui.add(field).on_hover_text("How loud it is").changed() {
                    actions.push(Action::SoundVolume(volume));
                }
            } else if let Some(name) = easing {
                let menu = drop_button(ui, name);
                Popup::menu(&menu).show(|ui| {
                    for easing in Easing::ALL {
                        if menu_item(ui, easing.name(), "", easing.name() == name, true) {
                            actions.push(Action::Ease(easing));
                        }
                    }
                });
                menu.on_hover_text("How the selected keys go on to the next one");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let clip = self.document.clips.iter_mut();
                let Some(clip) = clip.into_iter().find(|clip| Some(clip.id) == chosen) else {
                    return;
                };
                let hint = "The clip starts when the game does";
                check(ui, &mut clip.in_game, "In Game").on_hover_text(hint);
                ui.add_space(10.0);
                let hint = "The clip starts again at its end";
                check(ui, &mut clip.repeats, "Repeat").on_hover_text(hint);
                ui.add_space(10.0);
                let keys = self.document.objects.iter().flat_map(|object| {
                    let own = object.tracks.iter().filter(|track| track.clip == clip.id);
                    own.filter_map(|track| track.keys.last())
                });
                // No key may be left behind.
                let shortest = keys.map(|key| key.time).fold(STEP, f32::max);
                let field = DragValue::new(&mut clip.length)
                    .speed(0.02)
                    .range(shortest..=LONGEST)
                    .fixed_decimals(2)
                    .suffix(" s");
                if ui.add(field).on_hover_text("How long it is").changed() {
                    clip.length = snapped_time(clip.length).max(shortest);
                }
                ui.add_space(4.0);
                ui.label(soft("Length"));
            });
        });
        self.commands
            .extend(actions.into_iter().map(Command::Animate));
    }

    /// The easing of the selected keys, or "Mixed" if it is not always the same.
    fn selected_easing(&self) -> Option<&'static str> {
        let clip = self.chosen_clip()?;
        let mut names = self.timeline.selected.iter().filter_map(|id| {
            let tracks = &self.document.objects.get(id.object)?.tracks;
            let track = track_of(tracks, clip, id.property)?;
            let key = track.keys.iter().find(|key| key.time == id.time)?;
            Some(key.easing.name())
        });
        let first = names.next()?;
        Some(if names.all(|name| name == first) {
            first
        } else {
            "Mixed"
        })
    }

    /// The ruler, and a row for each object and property that has keys.
    fn lanes(&mut self, ui: &mut Ui, clip: u32, editable: bool) {
        let whole = ui.available_rect_before_wrap();
        let (left, right) = whole.split_left_right_at_x(whole.left() + NAMES);
        let length = self.length(clip);
        // The clip may have become shorter.
        let part = self
            .timeline
            .part
            .filter(|(start, seconds)| start + seconds <= length + 1e-3);
        let (start, seconds) = part.unwrap_or((0.0, length));
        let scale = Scale {
            left: right.left() + 12.0,
            width: (right.width() - 28.0).max(50.0),
            start,
            seconds,
        };
        let ruler = right.with_max_y(right.top() + RULER);
        let body = whole.with_min_y(ruler.bottom());
        ui.painter()
            .rect_filled(whole.with_max_y(ruler.bottom()), 0.0, STRIP);

        // Before the rows, so that they lie on top and get the mouse first.
        let id = ui.scope_id().with("lanes");
        let lanes = right.with_min_y(ruler.bottom());
        let background = ui.interact(lanes, id, Sense::click_and_drag());
        self.zoom_time(ui, right, &scale, length);

        let mut rows: Vec<(usize, Option<Property>)> = Vec::new();
        for (index, object) in self.document.objects.iter().enumerate() {
            let has = |property: &Property| track_of(&object.tracks, clip, *property).is_some();
            let properties: Vec<_> = Property::ALL.into_iter().filter(has).collect();
            if !properties.is_empty() {
                rows.push((index, None));
                rows.extend(properties.into_iter().map(|known| (index, Some(known))));
            }
        }
        let mut keys: Vec<(Rect, KeyId)> = Vec::new();
        let area = Rect::from_min_max(body.min, body.max);
        inside(ui, area, |ui| {
            ui.set_clip_rect(area.intersect(ui.clip_rect()));
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (object, property) in &rows {
                    self.lane(ui, clip, *object, *property, &scale, &mut keys);
                }
                if rows.is_empty() {
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.add_space(NAMES + 12.0);
                        ui.label(soft(
                            "This clip has no keys yet. Select an object and press K, or record.",
                        ));
                    });
                }
            });
        });
        self.edit_keys(ui, &background, &scale, &keys, editable);

        let painter = ui.painter_at(right);
        // What is after the end.
        let end = scale.x(length);
        if end < right.right() {
            let after = right.with_min_x(end);
            let dark = Color32::from_black_alpha(70);
            painter.rect_filled(after, 0.0, dark);
        }
        self.ruler(ui, ruler, &scale, length, editable);
        let line = Stroke::new(1.0, LINE);
        ui.painter().vline(left.right(), whole.y_range(), line);
        let now = match self.play {
            Play::Stopped => self.shown_time(),
            _ => self
                .document
                .clip(clip)
                .map_or(0.0, |clip| clip.local(self.time)),
        };
        let color = if self.is_recording() { HALT } else { FOCUS };
        let x = scale.x(now);
        painter.vline(x, right.y_range(), Stroke::new(1.5, color));
        let top = ruler.top() + 4.0;
        let head = [
            (-5.0, 0.0),
            (5.0, 0.0),
            (5.0, 9.0),
            (0.0, 14.0),
            (-5.0, 9.0),
        ]
        .map(|(across, down)| pos2(x + across, top + down));
        painter.add(Drawing::convex_polygon(head.into(), color, Stroke::NONE));
        if let Some((from, _)) = &self.timeline.boxed
            && let Some(to) = ui.input(|input| input.pointer.latest_pos())
        {
            let rect = Rect::from_two_pos(*from, to);
            let fill = FOCUS.gamma_multiply(0.15);
            let stroke = Stroke::new(1.0, FOCUS);
            painter.rect(rect, 0.0, fill, stroke, StrokeKind::Inside);
        }
    }

    /// Shows more or less of the time, or another part of it.
    fn zoom_time(&mut self, ui: &Ui, rect: Rect, scale: &Scale, length: f32) {
        let (point, zoom, moved) = ui.input(|input| {
            let point = input
                .pointer
                .hover_pos()
                .filter(|point| rect.contains(*point));
            (point, input.zoom_delta(), input.smooth_scroll_delta().x)
        });
        let Some(point) = point.filter(|_| zoom != 1.0 || moved != 0.0) else {
            return;
        };
        self.timeline.part = scale.zoomed(point.x, zoom, moved, length);
    }

    fn ruler(&mut self, ui: &mut Ui, rect: Rect, scale: &Scale, length: f32, editable: bool) {
        let painter = ui.painter_at(rect);
        let steps = [
            0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 300.0, 1800.0,
        ];
        let wide = |step: &f32| step / scale.seconds * scale.width >= 55.0;
        let step = steps.into_iter().find(wide).unwrap_or(1800.0);
        let mut number = (scale.start / step).floor().max(0.0) as i32;
        loop {
            let time = number as f32 * step;
            let x = scale.x(time);
            if time > length + 1e-3 || x > rect.right() {
                break;
            }
            let stroke = Stroke::new(1.0, EDGE);
            painter.vline(x, rect.bottom() - 7.0..=rect.bottom(), stroke);
            for part in 1..5 {
                let time = time + step * part as f32 / 5.0;
                if time < length {
                    let stroke = Stroke::new(1.0, LINE);
                    painter.vline(scale.x(time), rect.bottom() - 4.0..=rect.bottom(), stroke);
                }
            }
            let text = short_number(time.into());
            let place = pos2(x + 4.0, rect.center().y - 2.0);
            painter.text(place, egui::Align2::LEFT_CENTER, text, font(SMALL), SOFT);
            number += 1;
        }
        let id = ui.scope_id().with("ruler");
        let sense = if editable {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        };
        let response = ui.interact(rect, id, sense);
        if response.is_pointer_button_down_on()
            && let Some(point) = response.interact_pointer_pos()
        {
            let time = scale.time(point.x);
            self.go_to_time(time);
        }
    }

    fn lane(
        &mut self,
        ui: &mut Ui,
        clip: u32,
        index: usize,
        property: Option<Property>,
        scale: &Scale,
        keys: &mut Vec<(Rect, KeyId)>,
    ) {
        let size = vec2(ui.available_width(), ROW);
        let (row, _) = ui.allocate_exact_size(size, Sense::hover());
        // Each row copies its object, and there can be thousands.
        if !ui.is_rect_visible(row) {
            return;
        }
        let (left, right) = row.split_left_right_at_x(row.left() + NAMES);
        let object = &self.document.objects[index];
        let selected = self.selected.contains(&index);
        let id = Id::unique(("lane", index, property.map(Property::name)));
        let response = ui.interact(left, id, Sense::click());
        let (fill, color, small) = match property {
            None if selected => (SELECTED, Color32::WHITE, ON_SELECTED),
            None => (BAR, TEXT, SOFT),
            Some(_) if response.hovered() => (HOVER, TEXT, SOFT),
            Some(_) => (Color32::TRANSPARENT, TEXT, SOFT),
        };
        ui.painter().rect_filled(left, 0.0, fill);
        if property.is_none() {
            ui.painter()
                .rect_filled(right, 0.0, BAR.gamma_multiply(0.6));
        }
        let line = Stroke::new(1.0, STRIP);
        ui.painter().hline(row.x_range(), row.bottom() - 0.5, line);
        let text = left.with_max_x(left.right() - 8.0);
        match property {
            None => {
                let middle = left.left_center() + vec2(18.0, 0.0);
                let square = Rect::from_center_size(middle, Vec2::splat(16.0));
                shape_icon(object.shape).paint(ui.painter(), square, color);
                let place = text.with_min_x(left.left() + 33.0);
                text_in(ui, place, Align::Min, &object.name, font(13.0), color);
            }
            Some(property) => {
                let place = text.with_min_x(left.left() + 33.0);
                text_in(ui, place, Align::Min, property.name(), font(13.0), color);
                let value = property.of(&self.shown(object));
                let number = |number: f32| short_number(number.into());
                match property {
                    Property::Sound => {}
                    Property::Color => {
                        let square = Rect::from_center_size(
                            text.right_center() - vec2(14.0, 0.0),
                            vec2(28.0, 12.0),
                        );
                        let [r, g, b] = value.to_array();
                        let color = egui::Rgba::from_rgb(r, g, b);
                        ui.painter().rect_filled(square, 2.0, color);
                    }
                    Property::Location | Property::Rotation | Property::Scale => {
                        let numbers = value.to_array().map(number).join("  ");
                        let place = text.with_min_x(left.left() + 90.0);
                        text_in(ui, place, Align::Max, &numbers, font(SMALL), small);
                    }
                    _ => text_in(ui, text, Align::Max, &number(value.x), font(SMALL), small),
                }
            }
        }
        if response.clicked() {
            self.commands.push(Command::Select(Some(index)));
        }

        let painter = ui.painter_at(right);
        let own = object.tracks.iter().filter(|track| track.clip == clip);
        let y = right.center().y;
        let Some(property) = property else {
            // Where any of its keys are.
            for key in own.flat_map(|track| &track.keys) {
                diamond(&painter, pos2(scale.x(key.time), y), 3.0, DIM, Stroke::NONE);
            }
            return;
        };
        for track in own.filter(|track| track.property == property) {
            for pair in track.keys.windows(2) {
                if pair[0].easing != Easing::Hold && pair[0].value != pair[1].value {
                    let across = scale.x(pair[0].time)..=scale.x(pair[1].time);
                    painter.hline(across, y, Stroke::new(2.0, LINE));
                }
            }
            for (place, key) in track.keys.iter().enumerate() {
                let next = track.keys.get(place + 1);
                let sound = self.document.sound(key.value.x as u32);
                let Some(sound) = sound.filter(|_| property == Property::Sound) else {
                    continue;
                };
                // Its name, as far as there is room until the next one.
                let start = scale.x(key.time) + 10.0;
                let end = next.map_or(right.right(), |next| scale.x(next.time) - 9.0);
                if end - start > 20.0 {
                    let room = right.with_min_x(start).with_max_x(end);
                    let clip = ui.painter_at(right.intersect(room));
                    clip.text(
                        pos2(start, y),
                        egui::Align2::LEFT_CENTER,
                        &sound.name,
                        font(SMALL),
                        SOFT,
                    );
                }
            }
            for key in &track.keys {
                let id = KeyId {
                    object: index,
                    property,
                    time: key.time,
                };
                let place = pos2(scale.x(key.time), y);
                let (fill, edge) = match self.timeline.selected.contains(&id) {
                    true => (FOCUS, Stroke::new(1.0, Color32::WHITE)),
                    false => (SOFT, Stroke::new(1.0, GAP)),
                };
                if property == Property::Sound {
                    let square = Rect::from_center_size(place, Vec2::splat(14.0));
                    icons::SOUND.paint(&painter, square, fill);
                } else if key.easing == Easing::Hold {
                    let square = Rect::from_center_size(place, Vec2::splat(9.0));
                    painter.rect(square, 0.0, fill, edge, StrokeKind::Outside);
                } else {
                    diamond(&painter, place, 6.0, fill, edge);
                }
                // Those that can't be seen can't be clicked.
                let rect = Rect::from_center_size(place, vec2(13.0, ROW));
                if ui.clip_rect().contains(place) && right.contains(place) {
                    keys.push((rect, id));
                }
            }
        }
    }

    /// Selecting and moving keys. All of it goes through the background, because keys are small and
    /// close together, and the nearest should be taken.
    fn edit_keys(
        &mut self,
        ui: &Ui,
        lanes: &Response,
        scale: &Scale,
        keys: &[(Rect, KeyId)],
        editable: bool,
    ) {
        if !editable {
            return;
        }
        let (pointer, modifiers) = ui.input(|input| (input.pointer.clone(), input.modifiers));
        let more = modifiers.shift;
        let at = |point: Pos2| {
            let near = keys.iter().filter(|(rect, _)| rect.contains(point));
            let far = |rect: &Rect| (rect.center().x - point.x).abs();
            near.min_by(|a, b| far(&a.0).total_cmp(&far(&b.0)))
                .map(|(_, id)| *id)
        };
        if let Some(point) = lanes.hover_pos()
            && let Some(id) = at(point)
            && !self.timeline.is_dragging()
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            let time = short_number(id.time.into());
            let text = format!("{} at {time} s", id.property.name());
            lanes.clone().on_hover_text_at_pointer(text);
        }
        if lanes.drag_started_by(PointerButton::Primary)
            && let Some(point) = pointer.press_origin()
        {
            match at(point) {
                Some(id) => {
                    if !self.timeline.selected.contains(&id) {
                        self.select_key(id, more);
                    }
                    self.start_key_drag(id.time);
                }
                None => {
                    if !more {
                        self.timeline.selected.clear();
                    }
                    let before = self.timeline.selected.clone();
                    self.timeline.boxed = Some((point, before));
                }
            }
        }
        if let Some(point) = pointer.latest_pos() {
            if self.timeline.drag.is_some() {
                let time = scale.time(point.x);
                let free = modifiers.command;
                self.drag_keys_to(if free { time } else { snapped_time(time) });
            } else if let Some((from, before)) = &self.timeline.boxed {
                let area = Rect::from_two_pos(*from, point);
                let mut selected = before.clone();
                for (rect, id) in keys {
                    if area.contains(rect.center()) && !selected.contains(id) {
                        selected.push(*id);
                    }
                }
                self.timeline.selected = selected;
            }
        }
        if self.timeline.is_dragging() && !pointer.primary_down() {
            self.end_key_drag(true);
        }
        let clicked = lanes.clicked() || lanes.secondary_clicked();
        if clicked && let Some(point) = pointer.interact_pos() {
            match at(point) {
                Some(id) if lanes.double_clicked() => {
                    self.select_key(id, false);
                    self.timeline.playing = false;
                    self.timeline.time = id.time;
                }
                Some(id) if lanes.clicked() || !self.timeline.selected.contains(&id) => {
                    self.select_key(id, more);
                }
                None if !more => self.timeline.selected.clear(),
                _ => {}
            }
        }
        lanes.context_menu(|ui| {
            let some = self.timeline.has_selected_keys();
            let name = self.selected_easing();
            for easing in Easing::ALL {
                let on = Some(easing.name()) == name;
                self.key_item(ui, easing.name(), "", on, some, Action::Ease(easing));
            }
            menu_line(ui);
            let copy = format!("{COMMAND}D");
            let action = Action::DuplicateKeys;
            self.key_item(ui, "Duplicate to Current Time", &copy, false, some, action);
            self.key_item(ui, "Delete", "Delete", false, some, Action::DeleteKeys);
        });
    }

    fn key_item(
        &mut self,
        ui: &mut Ui,
        name: &str,
        keys: &str,
        on: bool,
        enabled: bool,
        action: Action,
    ) {
        if menu_item(ui, name, keys, on, enabled) {
            self.commands.push(Command::Animate(action));
        }
    }

    /// Also selects its object, so that the inspector shows it.
    fn select_key(&mut self, id: KeyId, more: bool) {
        let selected = &mut self.timeline.selected;
        if !more {
            *selected = vec![id];
        } else if let Some(index) = selected.iter().position(|known| *known == id) {
            selected.remove(index);
        } else {
            selected.push(id);
        }
        self.selected = vec![id.object];
    }

    /// Whether a property of the selected object has a key at the current time, or at least at
    /// another one. `None` if the Animation tab is closed.
    pub fn key_state(&self, property: Property) -> Option<KeyState> {
        let clip = self.previewed_clip()?;
        let track = track_of(&self.selected_object()?.tracks, clip, property);
        Some(match track {
            Some(track) if track.has(self.shown_time()) => KeyState::Here,
            Some(_) => KeyState::Elsewhere,
            None => KeyState::Never,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyState {
    Here,
    Elsewhere,
    Never,
}

/// A small button in front of the next property in the inspector. Returns true if it was clicked.
pub fn key_button(ui: &mut Ui, property: Property, state: Option<KeyState>) -> bool {
    let Some(state) = state else { return false };
    let place = ui.cursor().left_top() + vec2(-12.0, 11.0);
    let rect = Rect::from_center_size(place, vec2(16.0, 20.0));
    let id = ui.scope_id().with(("key", property.name()));
    let response = ui.interact(rect, id, Sense::click());
    let lit = response.hovered() && ui.is_enabled();
    let (fill, edge) = match state {
        KeyState::Here => (FOCUS, FOCUS),
        KeyState::Elsewhere => (Color32::TRANSPARENT, FOCUS),
        KeyState::Never if lit => (Color32::TRANSPARENT, BRIGHT),
        KeyState::Never => (Color32::TRANSPARENT, EDGE),
    };
    diamond(ui.painter(), place, 4.5, fill, Stroke::new(1.2, edge));
    let hint = match state {
        KeyState::Here => "Remove the key at this time",
        _ => "Add a key at this time",
    };
    response.on_hover_text(hint).clicked()
}

fn diamond(painter: &egui::Painter, place: Pos2, size: f32, fill: Color32, edge: Stroke) {
    let points = [(0.0, -size), (size, 0.0), (0.0, size), (-size, 0.0)];
    let points = points.map(|(x, y)| place + vec2(x, y));
    painter.add(Drawing::convex_polygon(points.into(), fill, edge));
}

/// The step that a time is at, if rounding is all that keeps it away.
fn tidy(time: f32) -> f32 {
    let step = snapped_time(time);
    if (step - time).abs() < 1e-3 {
        step
    } else {
        time.max(0.0)
    }
}

/// How wide the names are, and how high the ruler and each row.
const NAMES: f32 = 246.0;
const RULER: f32 = 22.0;
const ROW: f32 = 22.0;

/// Where times are in the window.
struct Scale {
    left: f32,
    width: f32,
    start: f32,
    seconds: f32,
}

impl Scale {
    fn x(&self, time: f32) -> f32 {
        self.left + (time - self.start) / self.seconds * self.width
    }

    fn time(&self, x: f32) -> f32 {
        self.start + (x - self.left) / self.width * self.seconds
    }

    /// The part to show after zooming around a place and moving to the side. `None` for all of it.
    fn zoomed(&self, x: f32, zoom: f32, moved: f32, length: f32) -> Option<(f32, f32)> {
        let seconds = self.seconds / zoom;
        if seconds >= length {
            return None;
        }
        let seconds = seconds.max(length.min(0.25));
        // What is under the mouse stays there.
        let part = (x - self.left) / self.width;
        let start = self.time(x) - (part + moved / self.width) * seconds;
        Some((start.clamp(0.0, length - seconds), seconds))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        animation::Clip,
        document::Document,
        editor::{Handle, Mode, Tool},
    };
    use glam::vec3;

    fn run(editor: &mut Editor, command: Command) {
        editor.commands.push(command);
        editor.run_commands();
        editor.finish_frame(false);
    }

    /// With the cube recorded at 0 and 1 seconds, two meters apart.
    fn recorded() -> Editor {
        let mut editor = Editor::new(None, None);
        run(&mut editor, Command::Animate(Action::Record));
        editor.go_to_time(1.0);
        let mut cube = editor.shown(&editor.document.objects[1]);
        cube.position.x = 2.0;
        editor.change(1, cube);
        editor.finish_frame(false);
        editor
    }

    fn times(editor: &Editor) -> Vec<f32> {
        editor.all_keys().iter().map(|key| key.time).collect()
    }

    #[test]
    fn recording_makes_keys_and_leaves_the_object() {
        let mut editor = recorded();
        assert_eq!(times(&editor), [0.0, 1.0]);
        assert_eq!(editor.document.objects[1].position.x, 0.0);
        editor.go_to_time(0.5);
        let shown = editor.shown(&editor.document.objects[1]);
        assert!((shown.position.x - 1.0).abs() < 1e-4);
        // What has keys gets more of them without recording. Everything else is just changed.
        run(&mut editor, Command::Animate(Action::Record));
        let mut cube = shown;
        (cube.position.y, cube.roughness) = (3.0, 0.1);
        editor.change(1, cube);
        assert_eq!(times(&editor), [0.0, 0.5, 1.0]);
        assert_eq!(editor.document.objects[1].roughness, 0.1);
        assert_eq!(editor.document.objects[1].position.y, 0.5);
        // With the tab closed, it is where it was put.
        editor.open_below(Below::Assets);
        let cube = &editor.document.objects[1];
        assert_eq!(editor.shown(cube), *cube);
    }

    #[test]
    fn a_game_plays_the_clips_and_puts_everything_back() {
        let mut editor = recorded();
        let before = editor.document.clone();
        run(&mut editor, Command::Play);
        editor.advance(1.0);
        let cube = |editor: &Editor| editor.shown(&editor.document.objects[1]).position.x;
        assert_eq!(cube(&editor), 2.0);
        editor.document.clips[0].in_game = false;
        assert_eq!(cube(&editor), 0.0);
        editor.document.clips[0].in_game = true;
        run(&mut editor, Command::Stop);
        assert_eq!(editor.document, before);
    }

    #[test]
    fn dragging_with_a_handle_records_once() {
        let mut editor = recorded();
        editor.go_to_time(1.5);
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        editor.set_viewport(rect);
        let steps = |editor: &mut Editor| {
            editor.start_drag(Handle::Middle, pos2(400.0, 300.0), false);
            for x in [410.0, 430.0, 450.0] {
                editor.drag_to(pos2(x, 300.0), false);
                editor.finish_frame(true);
            }
        };
        let before = editor.document.clone();
        steps(&mut editor);
        assert_eq!(times(&editor), [0.0, 1.0, 1.5]);
        editor.end_drag(false);
        assert_eq!(editor.document, before);
        steps(&mut editor);
        editor.end_drag(true);
        editor.finish_frame(false);
        run(&mut editor, Command::Undo);
        assert_eq!(editor.document, before);
    }

    #[test]
    fn a_new_object_stands_next_to_where_an_animated_one_is_seen() {
        let mut editor = recorded();
        // The cube is stored at x = 0 and seen at x = 2.
        editor.go_to_time(1.0);
        editor.document.objects.truncate(2);
        let mut added_at = |x: f32| {
            let target = Vec3::new(x, 0.0, editor.document.objects[1].position.z);
            let moved = target - editor.looks_at();
            editor.camera.position += moved;
            editor.free_place(&Object::new(Shape::Cube), None).x
        };
        assert_eq!(added_at(2.0), 3.5);
        assert_eq!(added_at(0.0), 0.0);
    }

    #[test]
    fn several_objects_are_recorded_together() {
        let mut editor = recorded();
        let start = editor.document.clone();
        assert!(editor.is_recording());
        editor.go_to_time(0.5);
        editor.selected = vec![2, 1];
        editor.tool = Tool::Move;
        let seen = |editor: &Editor| {
            [1, 2].map(|index| editor.shown(&editor.document.objects[index]).position)
        };
        let before = seen(&editor);
        editor.start_drag(Handle::Middle, Pos2::ZERO, false);
        editor.drag_to(pos2(40.0, 0.0), false);
        let after = seen(&editor);
        let moved = [0, 1].map(|index| after[index] - before[index]);
        assert!(moved[0].length() > 0.1 && moved[0].abs_diff_eq(moved[1], 1e-4));
        assert!((1..3).all(|index| !editor.document.objects[index].tracks.is_empty()));
        editor.end_drag(false);
        assert_eq!(editor.document, start);
    }

    #[test]
    fn keys_can_be_moved_copied_and_deleted() {
        let mut editor = recorded();
        let before = editor.document.clone();
        let all = editor.all_keys();
        editor.select_key(all[0], false);
        editor.start_key_drag(0.0);
        // Onto the other one, which comes back when the mouse goes on.
        editor.drag_keys_to(1.0);
        assert_eq!(times(&editor), [1.0]);
        editor.drag_keys_to(1.5);
        assert_eq!(times(&editor), [1.0, 1.5]);
        // Not beyond the end.
        editor.drag_keys_to(9.0);
        assert_eq!(times(&editor), [1.0, 2.0]);
        editor.end_key_drag(false);
        assert_eq!(editor.document, before);

        editor.timeline.selected = editor.all_keys();
        editor.go_to_time(0.5);
        run(&mut editor, Command::Duplicate);
        assert_eq!(times(&editor), [0.0, 0.5, 1.0, 1.5]);
        // The copies are selected. The object itself stays.
        run(&mut editor, Command::Delete);
        assert_eq!(editor.document, before);
        editor.timeline.selected = editor.all_keys();
        run(&mut editor, Command::Delete);
        assert!(times(&editor).is_empty() && editor.document.objects.len() == 5);
        run(&mut editor, Command::Undo);
        assert_eq!(editor.document, before);
    }

    #[test]
    fn delete_takes_away_what_was_selected_last() {
        use crate::mesh_edit::MeshCommand;
        let mut editor = recorded();
        editor.selected = vec![1];
        run(&mut editor, Command::Mesh(MeshCommand::Toggle));
        run(&mut editor, Command::Mesh(MeshCommand::SelectAll));
        editor.timeline.selected = editor.all_keys();
        run(&mut editor, Command::Delete);
        assert!(times(&editor).is_empty() && editor.mesh().unwrap().faces.len() == 6);
        run(&mut editor, Command::Undo);
        editor.timeline.selected = editor.all_keys();
        run(&mut editor, Command::Mesh(MeshCommand::SelectAll));
        run(&mut editor, Command::Delete);
        assert!(!times(&editor).is_empty() && editor.mesh().unwrap().faces.is_empty());
    }

    #[test]
    fn a_key_can_be_added_and_removed_for_one_property() {
        let mut editor = Editor::new(None, None);
        let toggle = Command::Animate(Action::ToggleKey(Property::Color));
        run(&mut editor, toggle.clone());
        assert_eq!(times(&editor), [0.0]);
        assert_eq!(editor.key_state(Property::Color), Some(KeyState::Here));
        editor.go_to_time(0.5);
        assert_eq!(editor.key_state(Property::Color), Some(KeyState::Elsewhere));
        editor.go_to_time(0.0);
        run(&mut editor, toggle);
        assert!(editor.document.objects[1].tracks.is_empty());
        // The usual keys: for its place.
        run(&mut editor, Command::Animate(Action::AddKeys));
        assert_eq!(times(&editor).len(), 3);
    }

    #[test]
    fn copies_and_clips_take_their_keys_along() {
        let mut editor = recorded();
        run(&mut editor, Command::Duplicate);
        let copy = editor.document.objects.last().unwrap();
        assert_eq!(copy.tracks[0].keys[1].value.x, 3.0);
        run(&mut editor, Command::Animate(Action::NewClip));
        assert_eq!(editor.document.clips.len(), 2);
        assert!(times(&editor).is_empty());
        run(&mut editor, Command::Animate(Action::RemoveClip));
        assert_eq!(times(&editor).len(), 4);
        run(&mut editor, Command::Animate(Action::RemoveClip));
        let objects = &editor.document.objects;
        assert!(objects.iter().all(|object| object.tracks.is_empty()));
    }

    #[test]
    fn a_held_object_only_gets_keys_for_what_is_dragged() {
        let mut editor = recorded();
        run(&mut editor, Command::Animate(Action::Record));
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        editor.set_viewport(rect);
        editor.tool = crate::editor::Tool::Scale;
        editor.go_to_time(0.2);
        run(&mut editor, Command::Animate(Action::Preview));
        editor.advance(0.111);
        editor.start_drag(Handle::Middle, pos2(400.0, 300.0), false);
        editor.advance(0.1);
        editor.drag_to(pos2(440.0, 300.0), false);
        assert_eq!(times(&editor), [0.0, 1.0]);
        assert!(editor.document.objects[1].scale.x > 1.0);
        assert_eq!(editor.shown_time(), snapped_time(0.311));
    }

    #[test]
    fn zooming_stays_in_the_clip() {
        for length in [0.05, 0.3, 2.0, 100.0] {
            let mut scale = Scale {
                left: 10.0,
                width: 500.0,
                start: 0.0,
                seconds: length,
            };
            for (zoom, moved) in [
                (1.5, 0.0),
                (3.0, 40.0),
                (9.0, -900.0),
                (1.0, 900.0),
                (0.5, 0.0),
            ] {
                let under = scale.time(200.0);
                let Some((start, seconds)) = scale.zoomed(200.0, zoom, moved, length) else {
                    continue;
                };
                assert!(start >= 0.0 && start + seconds <= length * 1.001);
                (scale.start, scale.seconds) = (start, seconds);
                if length == 100.0 && zoom == 1.5 {
                    assert!((scale.time(200.0) - under).abs() < 1e-3);
                }
            }
            assert_eq!(scale.zoomed(200.0, 1e-3, 0.0, length), None);
        }
    }

    #[test]
    fn keys_between_steps_can_be_removed() {
        let mut editor = recorded();
        let last = editor.all_keys()[1];
        editor.select_key(last, false);
        editor.start_key_drag(1.0);
        editor.drag_keys_to(0.92);
        editor.end_key_drag(true);
        editor.go_to_time(0.0);
        run(&mut editor, Command::Animate(Action::NextKey));
        assert_eq!(editor.key_state(Property::Location), Some(KeyState::Here));
        let toggle = Action::ToggleKey(Property::Location);
        run(&mut editor, Command::Animate(toggle));
        assert_eq!(times(&editor), [0.0]);
    }

    #[test]
    fn selected_keys_are_forgotten_when_something_else_is_done() {
        let mut editor = recorded();
        editor.timeline.selected = editor.all_keys();
        run(&mut editor, Command::Add(Shape::Tree, None));
        run(&mut editor, Command::Delete);
        assert!(editor.document.objects.len() == 5 && times(&editor).len() == 2);
        editor.timeline.selected = editor.all_keys();
        run(&mut editor, Command::Play);
        assert!(!editor.timeline.has_selected_keys());
    }

    #[test]
    fn undoing_the_clip_stops_recording() {
        let mut editor = Editor::new(None, None);
        run(&mut editor, Command::Animate(Action::Record));
        assert!(editor.is_recording());
        run(&mut editor, Command::Undo);
        run(&mut editor, Command::Animate(Action::Record));
        assert!(editor.is_recording());
    }

    #[test]
    fn a_preview_repeats_or_ends() {
        let mut editor = recorded();
        editor.go_to_time(1.5);
        run(&mut editor, Command::Animate(Action::Preview));
        editor.advance(1.0);
        assert!(editor.timeline.playing && (editor.shown_time() - 0.5).abs() < 1e-5);
        editor.document.clips[0].repeats = false;
        editor.advance(5.0);
        assert!(!editor.timeline.playing && editor.shown_time() == 2.0);
        assert_eq!(editor.time, 0.0);
        // It stands still for a static picture, and goes on without it.
        editor.can_path_trace = true;
        for expected in [Mode::Realtime, Mode::Static] {
            editor.timeline.playing = false;
            editor.set_mode(Mode::Static);
            run(&mut editor, Command::Animate(Action::Preview));
            assert!(editor.timeline.playing && editor.mode() == Mode::Realtime);
            editor.set_mode(expected);
            assert_eq!(editor.timeline.playing, expected == Mode::Realtime);
        }
    }

    #[test]
    fn the_scene_moves_like_the_editor_shows_it() {
        let mut document = Document::default();
        let clip = document.add_clip();
        document.clips[0] = Clip {
            length: 1.0,
            ..document.clips[0].clone()
        };
        let mut key = |object: usize, property, time, value| {
            let easing = Easing::Linear;
            let key = Key {
                time,
                value,
                easing,
            };
            set_key(&mut document.objects[object].tracks, clip, property, key);
        };
        key(1, Property::Rotation, 0.0, Vec3::ZERO);
        key(1, Property::Rotation, 1.0, vec3(0.0, 90.0, 40.0));
        key(1, Property::Glow, 0.0, Vec3::ZERO);
        key(1, Property::Glow, 1.0, Vec3::splat(4.0));
        key(2, Property::Power, 0.0, Vec3::ZERO);
        key(2, Property::Power, 1.0, Vec3::splat(10.0));
        document.objects[1].turning = 30.0;
        (document.objects[2].circle, document.objects[2].circling) = ([1.0, 2.0], 90.0);
        let mut editor = Editor::new(None, None);
        editor.document = document;
        for (moves, time) in [(Moves::Game, 1.25), (Moves::Clip(clip), 0.25)] {
            let scene = editor.library.scene(&editor.document, moves);
            let moving = scene.objects.iter().find(|object| object.motion.is_some());
            let moving = moving.unwrap();
            let shown = editor
                .document
                .posed(&editor.document.objects[1], moves, time);
            let turned = if moves == Moves::Game { time } else { 0.0 };
            let expected = shown.transform_at(turned);
            assert!(moving.transform_at(time).abs_diff_eq(expected, 1e-5));
            assert!((shown.rotation.y - 22.5).abs() < 1e-4);
            assert!((scene.materials_at(time)[moving.material].emission - 1.0).abs() < 1e-5);
            let lamp = editor
                .document
                .posed(&editor.document.objects[2], moves, time);
            let place = lamp.transform_at(turned).w_axis.truncate();
            let light = scene.lights[0].at(time);
            assert!(light.position.abs_diff_eq(place, 1e-4));
            let light = light.color;
            let whole = scene.lights[0].at(1.0).color;
            assert!((light * 4.0).abs_diff_eq(whole, 1e-4));
            assert!(!scene.is_same_at(0.0, 0.5));
        }
        let still = editor.library.scene(&editor.document, Moves::Nothing);
        assert!(still.is_same_at(0.0, 0.5));
    }

    #[test]
    fn sounds_have_keys_too() {
        let mut editor = recorded();
        for (id, name) in [(3, "Creak"), (4, "Slam")] {
            let text = format!(r#"{{"id": {id}, "name": "{name}", "file": "a.ogg"}}"#);
            let sound = serde_json::from_str::<crate::sounds::SoundAsset>(&text).unwrap();
            editor.document.sounds.push(std::sync::Arc::new(sound));
        }
        editor.keep_step();
        run(&mut editor, Command::Animate(Action::Record));
        run(&mut editor, Command::Select(Some(1)));
        editor.go_to_time(0.5);
        run(&mut editor, Command::Animate(Action::AddSound(None)));
        let keys = |editor: &Editor| {
            let tracks = &editor.document.objects[1].tracks;
            let clip = editor.chosen_clip().unwrap();
            let track = track_of(tracks, clip, Property::Sound);
            track.map_or(Vec::new(), |track| {
                let keys = track.keys.iter();
                keys.map(|key| (key.time, key.value.x, key.value.y))
                    .collect()
            })
        };
        assert_eq!(keys(&editor), [(0.5, 3.0, 1.0)]);
        run(&mut editor, Command::Animate(Action::SetSound(4)));
        run(&mut editor, Command::Animate(Action::SoundVolume(0.5)));
        assert_eq!(editor.selected_sound(), Some((4, 0.5)));
        editor.go_to_time(1.5);
        run(&mut editor, Command::Animate(Action::DuplicateKeys));
        assert_eq!(keys(&editor), [(0.5, 4.0, 0.5), (1.5, 4.0, 0.5)]);
        // Adding keys for the rest leaves the sounds alone, and they move nothing.
        run(&mut editor, Command::Animate(Action::AddKeys));
        assert_eq!(keys(&editor).len(), 2);
        let object = &editor.document.objects[1];
        assert_eq!(editor.shown(object).position.x, 2.0);
        for _ in 0..4 {
            run(&mut editor, Command::Undo);
        }
        assert_eq!(keys(&editor), [(0.5, 3.0, 1.0)]);
    }
}
