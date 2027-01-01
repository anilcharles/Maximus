//! What the editor does with Sound Cues, synths and music: which of them are open, and every change to their nodes.
//! cue_graph.rs draws the nodes, and cue_ui.rs everything around them.

use std::collections::{HashMap, HashSet};

use egui::{Event, Key};

use crate::{
    cue_graph::{Held, Menu, STEP, bounds_of, free_place, rect_of},
    cues::{Cue, CueKind, CueNode, OUTPUT},
    editor::{Below, Command, Editor},
    graph_ui::View,
    material_editor::{Asset, Note},
    music::Music,
    music_ui::MusicPart,
    sound_editor::SoundAct,
    sounds::SoundAsset,
    synth::SynthKind,
};

/// In front of nodes in the clipboard.
const COPIED: &str = "Maximus Sound Cue nodes\n";

/// The cues that are open, and how they are looked at. What they are is in the document.
#[derive(Default)]
pub struct CueTabs {
    /// The ids of the cues with a tab.
    pub open: Vec<u32>,
    /// The one that is seen instead of the scene.
    pub shown: Option<u32>,
    pub views: HashMap<u32, View>,
    /// The selected nodes.
    pub nodes: Vec<u32>,
    pub note: Option<Note>,
    pub show_problems: bool,
    /// What the graph and the palette are searched for.
    pub searches: [String; 2],
    pub held: Option<Held>,
    pub menu: Option<Menu>,
    /// Where the mouse was last, in the graph.
    pub pointer: Option<[f32; 2]>,
    /// The first field in the details should get the keyboard.
    pub rename: bool,
    /// Nodes that have nothing to do with the selected ones are nearly invisible.
    pub only_related: bool,
    /// The preview starts again when it is over.
    pub again: bool,
    /// The cue that the preview plays, for starting it again.
    pub played: Option<u32>,
    /// What is selected in music.
    pub part: Option<MusicPart>,
    /// The sounds that the preview played last, for its picture.
    pub heard: Vec<u32>,
}

impl CueTabs {
    /// Forgets what is no longer there.
    pub fn check(&mut self, document: &crate::document::Document) {
        let cue = |id: u32| document.sound(id).and_then(|sound| sound.cue.as_ref());
        let has_tab = |id: &u32| document.sound(*id).is_some_and(|sound| !sound.has_file());
        self.open.retain(has_tab);
        self.shown = self.shown.filter(has_tab);
        let shown = self.shown.and_then(cue);
        self.nodes
            .retain(|id| shown.is_some_and(|cue| cue.node(*id).is_some()));
    }

    fn say(&mut self, text: impl Into<String>, is_error: bool) {
        let text = text.into();
        self.note = Some(Note { text, is_error });
    }
}

impl Editor {
    /// The cue whose nodes are seen.
    pub fn shown_cue(&self) -> Option<(u32, &Cue)> {
        let id = self.cues.shown?;
        Some((id, self.document.sound(id)?.cue.as_ref()?))
    }

    /// True while the nodes of a cue are seen, and can be changed.
    pub fn is_in_cue(&self) -> bool {
        self.cues.shown.is_some() && self.can_edit()
    }

    /// Changes the cue that is seen, at once. Says what is wrong if that can't be.
    pub fn edit_cue(&mut self, change: impl FnOnce(&mut Cue) -> Result<(), String>) {
        let Some((id, cue)) = self.shown_cue().filter(|_| self.can_edit()) else {
            return;
        };
        let mut cue = cue.clone();
        let result = change(&mut cue).and_then(|()| self.put_cue(id, cue));
        self.cues.note = None;
        if let Err(error) = result {
            self.cues.say(error, true);
        }
    }

    fn put_cue(&mut self, id: u32, cue: Cue) -> Result<(), String> {
        let known = self.document.sound(id).ok_or("There is no such sound.")?;
        if known.cue.as_ref() == Some(&cue) {
            return Ok(());
        }
        let mut new: SoundAsset = (**known).clone();
        new.cue = Some(cue);
        self.sound_act_now(SoundAct::Change(new.into()))?;
        Ok(())
    }

    /// Adds a node, which is then the selected one.
    pub fn add_cue_node(&mut self, kind: CueKind, [x, y]: [f32; 2]) -> Option<u32> {
        let mut new = None;
        self.edit_cue(|cue| {
            new = cue.add(kind, [x, y].map(|at| (at / STEP).round() * STEP));
            new.map(drop).ok_or("A cue has room for 200 nodes.".into())
        });
        if let Some(id) = new {
            self.cues.nodes = vec![id];
        }
        new
    }

    /// The same where there is room for it, for the palette.
    pub fn add_cue_node_somewhere(&mut self, kind: CueKind) {
        let Some((id, cue)) = self.shown_cue() else {
            return;
        };
        let view = self.cues.views.get(&id).copied();
        let place = free_place(cue, &kind, view, self.graph_rect);
        self.add_cue_node(kind, place);
    }

    /// A node for another cue, if there is one that doesn't play this one.
    pub fn cue_in_cue(&self) -> CueKind {
        let shown = self.cues.shown.unwrap_or(0);
        let mut sounds = self.document.sounds.iter();
        let fits = |sound: &SoundAsset| !sound.has_file() && self.can_be_in(sound.id, shown);
        let sound = sounds.find(|sound| fits(sound)).map(|sound| sound.id);
        CueKind::Sound { sound }
    }

    /// If a cue can play a sound without playing itself.
    pub fn can_be_in(&self, sound: u32, cue: u32) -> bool {
        !self.document.sounds_within(sound).contains(&cue)
    }

    pub fn remove_cue_nodes(&mut self) {
        let nodes = self.cues.nodes.clone();
        if nodes == [OUTPUT] {
            self.cues.say("The Output always stays.", false);
            return;
        }
        if self.shown_music().is_some() {
            return self.remove_music_part();
        }
        self.edit_cue(|cue| {
            cue.remove(&nodes);
            Ok(())
        });
        self.cues.nodes.clear();
    }

    pub fn duplicate_cue_nodes(&mut self) {
        if let Some((_, cue)) = self.shown_cue() {
            let part = cue.copy(&self.cues.nodes);
            self.paste_cue_part(part, [32.0, 32.0]);
        }
    }

    /// Returns what goes to the clipboard.
    pub fn copy_cue_nodes(&mut self) -> Option<String> {
        let part = self.shown_cue()?.1.copy(&self.cues.nodes);
        let text = serde_json::to_string(&part).ok()?;
        let count = crate::editor_ui::count(part.len(), "node");
        (!part.is_empty()).then(|| {
            self.cues.say(format!("{count} copied"), false);
            format!("{COPIED}{text}")
        })
    }

    fn paste_cue_part(&mut self, mut part: Vec<CueNode>, moved: [f32; 2]) {
        // They may come from another project.
        for node in &mut part {
            if let Some(sound) = node.kind.sound_mut() {
                *sound = sound.filter(|id| self.document.sound(*id).is_some());
            }
            if let CueKind::Attenuation { attenuation } = &mut node.kind {
                *attenuation = attenuation.filter(|id| self.document.attenuation(*id).is_some());
            }
        }
        let mut new = None;
        self.edit_cue(|cue| {
            new = cue.paste(&part, moved);
            let pasted = new.as_ref().map(|_| ());
            pasted.ok_or("A cue has room for 200 nodes.".into())
        });
        self.cues.nodes = new.unwrap_or_default();
    }

    fn paste_cue_nodes(&mut self, text: &str) {
        let part = text.strip_prefix(COPIED);
        let part = part.and_then(|part| serde_json::from_str::<Vec<CueNode>>(part).ok());
        let Some(part) = part.filter(|part| !part.is_empty()) else {
            self.cues.say(
                "There are no nodes of a Sound Cue or a synth in the clipboard.",
                false,
            );
            return;
        };
        let corner = bounds_of(part.iter()).min;
        let moved = match self.cues.pointer {
            Some([x, y]) => [x - corner.x, y - corner.y],
            None => [32.0; 2],
        };
        let moved = moved.map(|by| (by / STEP).round() * STEP);
        self.paste_cue_part(part, moved);
    }

    pub fn select_all_cue_nodes(&mut self) {
        let nodes = self.shown_cue();
        let nodes = nodes.map(|(_, cue)| cue.nodes.iter().map(|node| node.id).collect());
        self.cues.nodes = nodes.unwrap_or_default();
    }

    /// Puts a comment around the selected nodes, or an empty one at the mouse.
    pub fn comment_cue_nodes(&mut self) {
        let Some((_, cue)) = self.shown_cue() else {
            return;
        };
        let chosen = cue.nodes.iter().filter(|node| {
            self.cues.nodes.contains(&node.id) && !matches!(node.kind, CueKind::Comment { .. })
        });
        let chosen: Vec<_> = chosen.collect();
        let (place, size) = if chosen.is_empty() {
            let Some(place) = self.cues.pointer else {
                return;
            };
            (place, [240.0, 160.0])
        } else {
            let around = bounds_of(chosen.into_iter());
            let place = [around.left() - 16.0, around.top() - 40.0];
            (place, [around.width() + 32.0, around.height() + 56.0])
        };
        self.add_cue_node(CueKind::Comment { size }, place);
        self.cues.rename = true;
    }

    /// The keys that work while the nodes are seen. Returns false for those that do what they
    /// always do.
    pub fn cue_shortcut(&mut self, event: &Event) -> bool {
        if self.shown_music().is_some() {
            return self.music_shortcut(event);
        }
        match event {
            Event::Copy => self.commands.push(Command::CopyNodes),
            Event::Cut => {
                self.commands.push(Command::CopyNodes);
                self.commands.push(Command::Delete);
            }
            Event::Paste(text) => self.paste_cue_nodes(text),
            Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } => match key {
                Key::Escape => {
                    if !self.cancel_cue() {
                        self.cues.nodes.clear();
                    }
                }
                Key::A if modifiers.command || modifiers.ctrl => self.select_all_cue_nodes(),
                Key::Enter if modifiers.is_none() => self.listen_to_cue(),
                Key::C if modifiers.is_none() => self.comment_cue_nodes(),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    /// Plays the cue that is seen, or stops it.
    pub fn listen_to_cue(&mut self) {
        if let Some(id) = self.cues.shown {
            self.sound_act(SoundAct::Listen(id));
        }
    }

    /// Plays the preview again, and keeps in mind what it plays.
    pub fn follow_cue_preview(&mut self) {
        let Some(id) = self.cues.shown else { return };
        if self.hearing.previews(id) {
            self.cues.played = Some(id);
            let heard = self.heard_sounds(id);
            if !heard.is_empty() {
                self.cues.heard = heard;
            }
        } else if self.cues.played == Some(id) {
            self.cues.played = None;
            if self.cues.again && !self.hearing.is_previewing() {
                self.hearing.preview(Some(id));
            }
        }
    }

    /// The sounds of a cue that the preview plays now, also those in other cues.
    pub fn heard_sounds(&self, id: u32) -> Vec<u32> {
        let seen = self
            .hearing
            .seen_nodes()
            .filter(|_| self.hearing.previews(id));
        let mut seen: Vec<_> = seen.into_iter().flatten().copied().collect();
        seen.sort_unstable();
        let sound = |(cue, node): (u32, u32)| {
            let cue = self.document.sound(cue)?.cue.as_ref()?;
            let CueKind::Sound { sound } = cue.node(node)?.kind else {
                return None;
            };
            let known = self.document.sound(sound?)?;
            known.has_file().then_some(known.id)
        };
        let mut sounds: Vec<_> = seen.into_iter().filter_map(sound).collect();
        sounds.dedup();
        sounds
    }

    /// The nodes of the seen cue that are heard now, if it plays.
    pub fn lit_nodes(&self) -> Option<HashSet<u32>> {
        let id = self.cues.shown.filter(|id| self.hearing.previews(*id))?;
        // All nodes of a synth are heard at the same time.
        if self.shown_cue()?.1.is_synth() {
            return None;
        }
        let seen = self.hearing.seen_nodes()?.iter();
        Some(
            seen.filter(|(cue, _)| *cue == id)
                .map(|(_, node)| *node)
                .collect(),
        )
    }

    /// What keeps the seen cue from being heard, each with its node.
    pub fn cue_problems(&mut self) -> Vec<(u32, String)> {
        // Not with `shown_cue`, because `sound_facts` is changed here.
        let document = &self.document;
        let shown = self.cues.shown.and_then(|id| document.sound(id));
        let Some(cue) = shown.and_then(|sound| sound.cue.as_ref()) else {
            return Vec::new();
        };
        let mut problems = Vec::new();
        for node in &cue.nodes {
            let title = || document.cue_title(node);
            let problem = match node.kind {
                CueKind::Output { .. } | CueKind::Synth(SynthKind::Output)
                    if node.inputs[0].from.is_none() =>
                {
                    "Nothing is connected to the Output, so nothing is heard.".into()
                }
                _ if node.kind.sound().is_some() => match (node.kind.sound().flatten())
                    .and_then(|id| document.sound(id))
                {
                    None => format!("{} has no sound yet. Choose one in the Details.", title()),
                    Some(sound) if sound.has_file() => match self.sound_facts.get(&sound.file) {
                        Some(Err(_)) => format!("The file of {} could not be read.", title()),
                        _ => continue,
                    },
                    Some(_) => continue,
                },
                CueKind::Switch if node.by.is_none() => {
                    format!(
                        "{} always plays its first sound. Connect a Parameter to On.",
                        title()
                    )
                }
                CueKind::Attenuation { attenuation: None } => {
                    format!(
                        "{} changes nothing yet. Choose one in the Details.",
                        title()
                    )
                }
                _ => continue,
            };
            problems.push((node.id, problem));
        }
        problems
    }

    /// Shows a cue in a tab.
    pub fn open_cue(&mut self, id: u32) -> Result<(), String> {
        if self.document.sound(id).is_none_or(|sound| sound.has_file()) {
            return Err("There is no such Sound Cue, synth or music.".into());
        }
        if self.materials.quiet {
            return Ok(());
        }
        // From now on, the keys are for the nodes.
        self.editing = None;
        self.materials.shown = None;
        self.codes.shown = None;
        let tabs = &mut self.cues;
        if !tabs.open.contains(&id) {
            tabs.open.push(id);
        }
        if tabs.shown != Some(id) {
            tabs.shown = Some(id);
            tabs.nodes.clear();
            tabs.part = None;
            tabs.note = None;
            tabs.held = None;
            tabs.menu = None;
            tabs.heard.clear();
            tabs.played = None;
            tabs.searches[0].clear();
            self.hearing.try_values.clear();
        }
        self.end_drag(false);
        self.timeline.select_nothing();
        Ok(())
    }

    pub fn close_cue(&mut self, id: u32) -> Result<(), String> {
        let tabs = &mut self.cues;
        let place = tabs.open.iter().position(|open| *open == id);
        tabs.open.retain(|open| *open != id);
        tabs.views.remove(&id);
        if self.hearing.previews(id) {
            self.hearing.preview(None);
        }
        if tabs.shown == Some(id) {
            tabs.shown = None;
            let last = tabs.open.len().saturating_sub(1);
            if let Some(&next) = place.and_then(|place| tabs.open.get(place.min(last))) {
                return self.open_cue(next);
            }
        }
        Ok(())
    }

    /// Makes a cue that plays one of these sounds each time, and shows it in the assets.
    pub fn new_cue(&mut self, sounds: &[u32]) -> Result<u32, String> {
        if let Some(id) = sounds.iter().find(|id| self.document.sound(**id).is_none()) {
            return Err(format!("There is no sound {id}."));
        }
        let first = sounds.first().and_then(|id| self.document.sound(*id));
        let name = match first {
            Some(first) => format!("{} Cue", first.name),
            None => "Sound Cue".into(),
        };
        let folder = self.seen_asset_folder().filter(|_| !self.materials.quiet);
        let new = SoundAsset::of_cue(name, Cue::of_sounds(sounds), folder);
        let id = self.add_sound(new);
        if let Err(error) = self.document.check_cue(id) {
            self.document.sounds.retain(|sound| sound.id != id);
            return Err(format!("This cue can't be made: {error}."));
        }
        self.show_new_sound(id);
        Ok(id)
    }

    /// Makes a synth with one tone, and shows it in the assets.
    pub fn new_synth(&mut self) -> u32 {
        let folder = self.seen_asset_folder().filter(|_| !self.materials.quiet);
        let new = SoundAsset::of_cue("Synth".into(), Cue::first_synth(), folder);
        let id = self.add_sound(new);
        self.show_new_sound(id);
        id
    }

    /// Makes music with a section, a layer and nothing in them yet.
    pub fn new_music(&mut self) -> u32 {
        let folder = self.seen_asset_folder().filter(|_| !self.materials.quiet);
        let mut new = SoundAsset::of_music("Music".into(), Music::default(), folder);
        new.plays_in_pause = true;
        let id = self.add_sound(new);
        self.show_new_sound(id);
        id
    }

    fn show_new_sound(&mut self, id: u32) {
        if !self.materials.quiet {
            self.choose(Asset::Sound(id));
            // Nothing else says that it was made.
            self.open_below(Below::Assets);
            self.searches[1].clear();
        }
    }

    /// What the status bar says while a cue is open.
    pub fn cue_status(&self) -> String {
        if self.shown_music().is_some() {
            return self.music_status();
        }
        let node = match self.cues.nodes[..] {
            [id] => self.shown_cue().and_then(|(_, cue)| cue.node(id)),
            _ => None,
        };
        match (node, self.cues.nodes.len()) {
            (Some(node), _) => format!("{} selected", self.document.cue_title(node)),
            (None, 0) => "No node selected".into(),
            (None, count) => format!("{} selected", crate::editor_ui::count(count, "node")),
        }
    }

    /// Selects a node and shows it in the middle.
    pub fn go_to_cue_node(&mut self, id: u32) {
        let center = (self.shown_cue())
            .and_then(|(cue, graph)| Some((cue, rect_of(graph.node(id)?).center().to_vec2())));
        if let Some((cue, center)) = center {
            if let Some(view) = self.cues.views.get_mut(&cue) {
                view.offset = self.graph_rect.size() / 2.0 - center * view.zoom;
            }
            self.cues.nodes = vec![id];
        }
    }
}
