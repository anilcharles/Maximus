//! The scenes of a project. All are saved in one file. Only the open one has its models and images on
//! the graphics card. Those of the others stay in memory for a while: see read_files.rs.

use egui::{Context, Id, Modal, Rect, ScrollArea, Sense, Ui, pos2, scroll_area, vec2};

use crate::{
    camera::Camera,
    document::Document,
    editor::{Command, Editor, Level, Play, View},
    editor_windows::{dialog_frame, heading},
    icons,
    material_ui::{document_tab, text_field},
    widgets::*,
};

const DRAWING: &str = "Pictures are being rendered. Wait for them, or cancel them first.";

/// Something to do with the scenes. The numbers are their places in the row of tabs.
#[derive(Clone, PartialEq, Debug)]
pub enum SceneAct {
    Add,
    Duplicate(usize),
    Open(usize),
    /// Lets the person type a name.
    AskName(usize),
    Rename(usize, String),
    /// Asks first, because it can't be undone.
    AskDelete(usize),
    Delete(usize),
    /// Gives a scene another place in the row, which is also the order of the levels of a game.
    Move(usize, usize),
}

/// A scene that isn't open, and what it needs to go on where it was left.
struct Parked {
    document: Document,
    saved: Document,
    /// Kept, because comparing both in every frame takes long for large scenes.
    is_unsaved: bool,
    undo: Vec<Document>,
    redo: Vec<Document>,
    selected: Vec<usize>,
    /// The materials with a tab.
    materials: Vec<u32>,
    /// The code files with a tab.
    codes: Vec<u32>,
    /// The Sound Cues, synths and music with a tab.
    cues: Vec<u32>,
    /// Nothing if it was never looked at.
    seen: Option<(Camera, f32, View)>,
}

impl Parked {
    fn new(mut document: Document) -> Self {
        let seen = document.view.take().map(|view| {
            let distance = view.from.distance(view.to);
            (view.camera(), distance, View::Perspective)
        });
        Self {
            saved: document.clone(),
            is_unsaved: false,
            document,
            undo: Vec::new(),
            redo: Vec::new(),
            selected: Vec::new(),
            materials: Vec::new(),
            codes: Vec::new(),
            cues: Vec::new(),
            seen,
        }
    }

    /// Takes over what the scene that was open until now shares with this one. What was undone there
    /// stays undone, so that is in the steps to undo here too.
    fn take_shared(&mut self, from: &Document) {
        let mut any = self.document.take_shared(from);
        any |= self.saved.take_shared(from);
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            any |= step.take_shared(from);
        }
        if any {
            // A step that only changed what is shared changes nothing now.
            self.undo.dedup();
            self.redo.dedup();
            self.undo.pop_if(|step| *step == self.document);
            self.redo.pop_if(|step| *step == self.document);
            self.is_unsaved = self.document != self.saved;
        }
    }

    /// As it goes into the file of the project, whose open scene is `from`.
    fn for_file(&self, from: &Document) -> Document {
        let view = self.seen.map(|(camera, distance, _)| {
            let from = camera.position;
            let to = from + camera.forward() * distance;
            crate::document::View { from, to }
        });
        let mut file = self.document.clone();
        file.take_shared(from);
        file.view = view;
        file
    }
}

#[derive(Default)]
pub struct SceneTabs {
    /// Without the open one.
    others: Vec<Parked>,
    /// Where the open one is among them.
    place: usize,
    /// A scene that was in the file was deleted, or the project as a whole is in no file yet.
    is_changed: bool,
    /// The scene whose name is typed, and whether its field still has to get the keyboard.
    renaming: Option<(usize, bool)>,
    pub deleting: Option<usize>,
    /// The tab of the open scene should be scrolled to.
    reveal: bool,
}

impl SceneTabs {
    /// The scenes of a file, whose open one is taken out already.
    pub fn new(others: Vec<Document>, place: usize) -> Self {
        Self {
            place: place.min(others.len()),
            others: others.into_iter().map(Parked::new).collect(),
            ..Self::default()
        }
    }

    pub fn place(&self) -> usize {
        self.place
    }

    /// The scenes that aren't open.
    pub fn others(&self) -> impl Iterator<Item = &Document> {
        self.others.iter().map(|other| &other.document)
    }

    pub fn count(&self) -> usize {
        self.others.len() + 1
    }

    fn other(&self, place: usize) -> Option<usize> {
        let index = place.checked_sub(usize::from(place > self.place))?;
        (place != self.place && index < self.others.len()).then_some(index)
    }

    pub fn is_unsaved(&self) -> bool {
        self.is_changed || self.others.iter().any(|other| other.is_unsaved)
    }

    /// The project isn't in a file as it is, whatever happens to its scenes.
    pub fn was_never_saved(&mut self) {
        self.is_changed = true;
    }

    /// Everything is in the file now, with what this open scene shares.
    pub fn was_saved(&mut self, open: &Document) {
        self.is_changed = false;
        for other in &mut self.others {
            other.take_shared(open);
            other.saved = other.document.clone();
            other.is_unsaved = false;
        }
    }

    /// A scene that isn't open, with what it shares with the open one, and from where it is seen.
    pub fn copy(&self, place: usize, open: &Document) -> Option<(Document, Option<Camera>)> {
        let other = &self.others[self.other(place)?];
        let mut document = other.document.clone();
        document.take_shared(open);
        Some((document, other.seen.map(|(camera, ..)| camera)))
    }

    /// Puts the scenes that aren't open into the file of the one that is.
    pub fn write(&self, file: &mut Document) {
        file.place = self.place;
        let others = self.others.iter().map(|other| other.for_file(file));
        file.others = others.collect();
    }
}

impl Editor {
    pub fn scene_name(&self, place: usize) -> Option<&str> {
        if place == self.scenes.place {
            return Some(&self.document.name);
        }
        Some(&self.scenes.others[self.scenes.other(place)?].document.name)
    }

    /// The same as a text, for menus and lists.
    pub fn scene_called(&self, place: usize) -> String {
        self.scene_name(place).unwrap_or_default().into()
    }

    /// What saved games know a scene by.
    pub fn scene_number(&self, place: usize) -> u64 {
        let other = self.scenes.other(place);
        let other = other.map(|other| &self.scenes.others[other].document);
        let scene = other.filter(|_| place != self.scenes.place);
        scene.unwrap_or(&self.document).lasting_number()
    }

    /// The name of what is looked at, also if it is an example.
    pub fn shown_scene(&self) -> String {
        match self.example {
            Some(_) => self.name(),
            None => self.document.name.clone(),
        }
    }

    /// The whole project as it goes into a file, with the first scene on top, whichever is open.
    pub fn in_order(&self) -> Document {
        let mut open = self.with_view();
        let mut scenes = std::mem::take(&mut open.others);
        let place = std::mem::take(&mut open.place);
        scenes.insert(place.min(scenes.len()), open);
        let mut first = scenes.remove(0);
        first.others = scenes;
        first
    }

    /// What the tab of a scene says.
    pub fn scene_tab(&self, place: usize) -> String {
        if self.example.is_some() {
            return format!("{}{}", self.name(), self.play_note());
        }
        let name = self.scene_name(place).unwrap_or_default();
        if place == self.scenes.place && self.play != Play::Stopped {
            return format!("{name}{}", self.play_note());
        }
        let is_unsaved = match self.scenes.other(place) {
            Some(other) => self.scenes.others[other].is_unsaved,
            None => self.document != self.saved,
        };
        format!("{name}{}", if is_unsaved { " *" } else { "" })
    }

    fn play_note(&self) -> &'static str {
        match self.play {
            Play::Stopped => "",
            Play::Playing => ", playing",
            Play::Paused => ", paused",
        }
    }

    /// A name that no other scene has, such as `Forest 2`.
    fn free_scene_name(&self, name: &str, except: Option<usize>) -> String {
        let is_taken = |name: &str| {
            let mut places = (0..self.scenes.count()).filter(|place| Some(*place) != except);
            places.any(|place| self.scene_name(place) == Some(name))
        };
        if !is_taken(name) {
            return name.into();
        }
        let start = match name.rsplit_once(' ') {
            Some((start, number)) if number.parse::<u32>().is_ok() => start,
            _ => name,
        };
        let mut names = (2..).map(|number| format!("{start} {number}"));
        names
            .find(|name| !is_taken(name))
            .expect("there are more numbers than scenes")
    }

    pub fn scene_act(&mut self, act: SceneAct) {
        if self.example.is_some() {
            return;
        }
        let leaves = match act {
            SceneAct::Add | SceneAct::Duplicate(_) => true,
            SceneAct::Open(place) | SceneAct::AskName(place) | SceneAct::Delete(place) => {
                place != self.scenes.place || matches!(act, SceneAct::Delete(_))
            }
            SceneAct::Rename(..) | SceneAct::AskDelete(_) | SceneAct::Move(..) => false,
        };
        if leaves && self.pictures.is_drawing() {
            self.fail(DRAWING.into());
            return;
        }
        if matches!(
            act,
            SceneAct::Add | SceneAct::Duplicate(_) | SceneAct::Delete(_) | SceneAct::Move(..)
        ) {
            // The places may not be the same after that.
            self.stop();
        }
        match act {
            SceneAct::Add => {
                let mut document = Document::default();
                document.name = self.free_scene_name("Scene", None);
                document.take_new_number();
                self.insert_scene(Parked {
                    selected: vec![1],
                    ..Parked::new(document)
                });
            }
            SceneAct::Duplicate(place) => {
                if !self.open_scene(place) {
                    return;
                }
                let (camera, distance, view) = (self.camera, self.distance, self.view);
                let mut document = self.document.clone();
                document.name = self.free_scene_name(&document.name, None);
                document.take_new_number();
                self.insert_scene(Parked {
                    seen: Some((camera, distance, view)),
                    ..Parked::new(document)
                });
            }
            SceneAct::Open(place) => {
                self.open_scene(place);
            }
            SceneAct::AskName(place) => {
                if self.play == Play::Stopped && self.open_scene(place) {
                    self.scenes.renaming = Some((place, true));
                }
            }
            SceneAct::Rename(place, name) => self.rename_scene(place, name.trim()),
            SceneAct::AskDelete(place) => {
                if self.scenes.count() > 1 && place < self.scenes.count() {
                    self.scenes.deleting = Some(place);
                }
            }
            SceneAct::Delete(place) => self.delete_scene(place),
            SceneAct::Move(from, to) => self.move_scene(from, to),
        }
    }

    fn move_scene(&mut self, from: usize, to: usize) {
        let count = self.scenes.count();
        if from >= count || to >= count || from == to {
            return;
        }
        // Where the open one is then, and the others without it.
        let open = self.scenes.place;
        let mut order: Vec<usize> = (0..count).collect();
        let moved = order.remove(from);
        order.insert(to, moved);
        let mut others: Vec<_> = (self.scenes.others.drain(..)).map(Some).collect();
        let index = |place: usize| place - usize::from(place > open);
        let without = order.iter().filter(|place| **place != open);
        let sorted = without.filter_map(|place| others[index(*place)].take());
        self.scenes.others = sorted.collect();
        let place = order.iter().position(|place| *place == open);
        self.scenes.place = place.unwrap_or(open);
        self.scenes.renaming = None;
        self.scenes.is_changed = true;
        self.scenes.reveal = true;
    }

    /// Plays the whole game, from the scene that is first in the row. Stop comes back to this one.
    pub fn play_from_first(&mut self) {
        if self.scenes.place != 0 && self.pictures.is_drawing() {
            self.fail(DRAWING.into());
            return;
        }
        self.stop();
        let from = self.scenes.place;
        if from != 0 {
            self.open_scene(0);
            self.played_from = Some(from);
        }
        self.start(false);
    }

    fn rename_scene(&mut self, place: usize, name: &str) {
        if name.is_empty() || self.play != Play::Stopped {
            return;
        }
        let name = self.free_scene_name(name, Some(place));
        if place == self.scenes.place {
            // The next frame makes it a step that can be undone.
            self.document.rename(name);
        } else if let Some(other) = self.scenes.other(place) {
            let other = &mut self.scenes.others[other];
            other.undo.push(other.document.clone());
            other.redo.clear();
            other.document.rename(name);
            other.is_unsaved = other.document != other.saved;
        }
    }

    /// Puts a new scene behind the open one, and opens it.
    fn insert_scene(&mut self, mut scene: Parked) {
        // It is in no file yet.
        scene.saved.name.clear();
        scene.is_unsaved = true;
        let name = scene.document.name.clone();
        let place = self.scenes.place + 1;
        self.scenes.others.insert(self.scenes.place, scene);
        self.open_scene(place);
        self.say(Level::Info, format!("Added the scene {name}"));
    }

    /// Returns false if there is no such scene.
    pub fn open_scene(&mut self, place: usize) -> bool {
        if place == self.scenes.place {
            self.show_viewport();
            return true;
        }
        let Some(index) = self.scenes.other(place) else {
            return false;
        };
        if self.pictures.is_drawing() {
            // Only a game that goes on or stops gets here then, and it can't wait.
            let text = "Another scene is open now, so the pictures in the queue were cancelled.";
            self.say(Level::Warning, text);
        }
        // The camera goes back to where it was before, and what is half done becomes a step.
        self.end_play();
        self.played_from = None;
        self.stop_piloting();
        if self.drag.is_some() {
            self.end_drag(false);
        }
        self.keep_step();
        let mut next = self.scenes.others.remove(index);
        next.take_shared(&self.document);
        let left = Parked {
            document: self.document.clone(),
            is_unsaved: self.document != self.saved,
            saved: std::mem::take(&mut self.saved),
            undo: std::mem::take(&mut self.undo),
            redo: std::mem::take(&mut self.redo),
            selected: self.selected.clone(),
            materials: self.materials.open.clone(),
            codes: self.codes.open.clone(),
            cues: self.cues.open.clone(),
            seen: Some((self.camera, self.distance, self.view)),
        };
        // Without the next one, the scenes behind the open one move up.
        let back = self.scenes.place - usize::from(place < self.scenes.place);
        self.scenes.others.insert(back, left);
        self.scenes.place = place;
        self.go_on_with(next);
        true
    }

    fn go_on_with(&mut self, scene: Parked) {
        self.scenes.renaming = None;
        self.scenes.deleting = None;
        self.scenes.reveal = true;
        let errors = self.show_scene(scene.document, scene.undo, scene.redo);
        self.saved = scene.saved;
        self.selected = scene.selected;
        self.materials.open = scene.materials;
        self.codes.open = scene.codes;
        self.cues.open = scene.cues;
        self.cues.check(&self.document);
        if let Some(seen) = scene.seen {
            (self.camera, self.distance, self.view) = seen;
        }
        if !errors.is_empty() {
            self.fail(errors.join("\n"));
        }
    }

    fn delete_scene(&mut self, place: usize) {
        self.scenes.deleting = None;
        if self.scenes.count() == 1 || place >= self.scenes.count() {
            return;
        }
        if place == self.scenes.place {
            let next = if place == 0 { 1 } else { place - 1 };
            self.open_scene(next);
        }
        let Some(index) = self.scenes.other(place) else {
            return;
        };
        let gone = self.scenes.others.remove(index);
        if place < self.scenes.place {
            self.scenes.place -= 1;
        }
        self.scenes.renaming = None;
        // One that was added since is in no file.
        self.scenes.is_changed |= !gone.saved.name.is_empty();
        let text = format!("Deleted the scene {}", gone.document.name);
        self.say(Level::Info, text);
    }

    fn scene_item(&mut self, ui: &mut Ui, name: &str, keys: &str, enabled: bool, act: SceneAct) {
        self.item(ui, name, keys, enabled, Command::Scene(act));
    }

    /// What can be done with one of the scenes.
    pub fn scene_menu(&mut self, ui: &mut Ui, place: usize) {
        let editable = self.can_edit();
        let several = editable && self.scenes.count() > 1;
        self.scene_item(ui, "Rename Scene", "", editable, SceneAct::AskName(place));
        let duplicate = SceneAct::Duplicate(place);
        self.scene_item(ui, "Duplicate Scene", "", editable, duplicate);
        let (left, right) = (place.saturating_sub(1), place + 1);
        let can_go = editable && place > 0;
        let back = SceneAct::Move(place, left);
        self.scene_item(ui, "Move Scene Left", "", can_go, back);
        let can_go = editable && right < self.scenes.count();
        let on = SceneAct::Move(place, right);
        self.scene_item(ui, "Move Scene Right", "", can_go, on);
        self.scene_item(ui, "Delete Scene…", "", several, SceneAct::AskDelete(place));
    }

    /// The tabs of all scenes, a button for another one, and the tabs of open materials, code files, Sound Cues, synths and music.
    pub fn document_tabs(&mut self, ui: &mut Ui) {
        bar(ui, 26.0, STRIP, 0.0, |ui| {
            ui.style_mut().always_scroll_the_only_direction = true;
            ScrollArea::horizontal()
                .id_salt("tabs")
                .auto_shrink([true, false])
                .scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        self.scene_tabs(ui);
                        self.material_tabs(ui);
                        self.code_tabs(ui);
                        self.cue_tabs(ui);
                        self.screen_tabs(ui);
                    });
                });
        });
    }

    fn scene_tabs(&mut self, ui: &mut Ui) {
        let is_example = self.example.is_some();
        let count = if is_example { 1 } else { self.scenes.count() };
        for place in 0..count {
            if self.scene_name_field(ui, place) {
                continue;
            }
            let is_open = is_example || place == self.scenes.place;
            let is_shown = is_open && !self.is_tab_open();
            let tab = document_tab(ui, &self.scene_tab(place), is_shown, None);
            if is_open && std::mem::take(&mut self.scenes.reveal) {
                tab.scroll_to_me(None);
            }
            if is_example {
                if tab.clicked() {
                    self.show_viewport();
                }
                continue;
            }
            if tab.double_clicked() && self.can_edit() {
                let act = SceneAct::AskName(place);
                self.commands.push(Command::Scene(act));
            } else if tab.clicked() {
                self.commands.push(Command::Scene(SceneAct::Open(place)));
            }
            tab.context_menu(|ui| self.scene_menu(ui, place));
        }
        if !is_example {
            let look = Look::Plain;
            if icon_button(ui, icons::PLUS, "New scene", look, self.can_edit()).clicked() {
                self.commands.push(Command::Scene(SceneAct::Add));
            }
        }
    }

    /// The field for the name in place of the tab. Returns false if this scene isn't being renamed.
    fn scene_name_field(&mut self, ui: &mut Ui, place: usize) -> bool {
        let Some((_, focus)) = self.scenes.renaming.filter(|(known, _)| *known == place) else {
            return false;
        };
        let known = self.scene_name(place).unwrap_or_default().to_owned();
        let (rect, response) = ui.allocate_exact_size(vec2(160.0, 26.0), Sense::hover());
        if focus {
            response.scroll_to_me(None);
        }
        let id = Id::unique("scene name");
        let field = Rect::from_min_max(
            rect.min + vec2(2.0, 2.0),
            pos2(rect.right() - 2.0, rect.bottom() - 1.0),
        );
        let name = inside(ui, field, |ui| text_field(ui, id, &known, focus));
        if let Some(name) = name {
            let act = SceneAct::Rename(place, name);
            self.commands.push(Command::Scene(act));
        }
        let has_keyboard = focus || ui.memory(|memory| memory.has_focus(id));
        self.scenes.renaming = has_keyboard.then_some((place, false));
        true
    }

    pub fn delete_scene_dialog(&mut self, ctx: &Context) {
        let Some(place) = self.scenes.deleting else {
            return;
        };
        let Some(name) = self.scene_name(place) else {
            self.scenes.deleting = None;
            return;
        };
        let question = format!("Delete the scene {name}?");
        let modal = Modal::new(Id::unique("delete scene"))
            .frame(dialog_frame())
            .show(ctx, |ui| {
                ui.set_width(340.0);
                heading(ui, &question);
                ui.label(soft("Its objects and its own materials go too. Code, sounds, screens and reusable objects stay in the other scenes. This can't be undone."));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let delete = wide_button(ui, icons::CLOSE, "Delete", true, 90.0).clicked();
                    let cancel = ui.button("Cancel").clicked();
                    (delete, cancel)
                })
                .inner
            });
        let (delete, cancel) = modal.inner;
        if delete {
            self.commands.push(Command::Scene(SceneAct::Delete(place)));
            self.scenes.deleting = None;
        } else if cancel || modal.should_close() {
            self.scenes.deleting = None;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_scene_keeps_its_number_and_shares_it_with_none() {
        let mut editor = Editor::new(None, None);
        editor.document.name = "Scene".into();
        let first = editor.scene_number(0);
        for name in ["B", "Scene", "C"] {
            editor.document.rename(name.into());
            assert_eq!(editor.scene_number(0), first);
        }
        editor.scene_act(SceneAct::Add);
        assert_eq!(editor.scene_name(1), Some("Scene"));
        editor.document.rename("D".into());
        editor.scene_act(SceneAct::Duplicate(1));
        editor.scene_act(SceneAct::Add);
        let numbers: std::collections::HashSet<_> =
            (0..4).map(|place| editor.scene_number(place)).collect();
        assert_eq!(numbers.len(), 4);
        assert!(numbers.contains(&first));
    }

    use super::*;
    use crate::document::Shape;
    use crate::file_assets::FileAct;
    use crate::model::tests::write_square;
    use crate::tools::scene_names as names;
    use std::sync::Arc;

    fn editor() -> Editor {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        editor
    }

    fn act(editor: &mut Editor, act: SceneAct) {
        editor.commands.push(Command::Scene(act));
        editor.run_commands();
        editor.finish_frame(false);
    }

    #[test]
    fn a_new_project_has_a_scene_that_can_be_renamed() {
        let mut editor = editor();
        assert_eq!(names(&editor), ["Scene"]);
        assert!(!editor.is_unsaved());
        act(&mut editor, SceneAct::Rename(0, " Forest ".into()));
        assert_eq!(names(&editor), ["Forest"]);
        assert_eq!(editor.scene_tab(0), "Forest *");
        editor.run_now(Command::Undo);
        assert_eq!(names(&editor), ["Scene"]);
        act(&mut editor, SceneAct::Rename(0, "  ".into()));
        assert_eq!(names(&editor), ["Scene"]);
    }

    #[test]
    fn each_scene_goes_on_where_it_was_left() {
        let mut editor = editor();
        editor.run_now(Command::Add(Shape::Tree, None));
        editor.finish_frame(false);
        let first = (editor.document.clone(), editor.camera);
        act(&mut editor, SceneAct::Add);
        assert_eq!(names(&editor), ["Scene", "Scene 2"]);
        assert!(editor.scenes.place() == 1 && !editor.can_undo());
        editor.camera.position.x += 3.0;
        let camera = editor.camera;
        editor.run_now(Command::Delete);
        editor.finish_frame(false);
        assert_eq!(editor.document.objects.len(), 4);

        act(&mut editor, SceneAct::Open(0));
        assert!((editor.document.clone(), editor.camera) == first);
        editor.run_now(Command::Undo);
        assert_eq!(editor.document.objects.len(), 5);
        act(&mut editor, SceneAct::Open(1));
        assert!(editor.camera == camera);
        editor.run_now(Command::Undo);
        assert_eq!(editor.document.objects.len(), 5);
        // A scene that isn't open can be renamed too, but never to a name that is taken.
        act(&mut editor, SceneAct::Rename(0, "Scene 2".into()));
        assert_eq!(names(&editor), ["Scene 3", "Scene 2"]);
    }

    #[test]
    fn new_scenes_come_behind_the_open_one_and_can_be_deleted() {
        let mut editor = editor();
        act(&mut editor, SceneAct::Add);
        act(&mut editor, SceneAct::Delete(1));
        assert!(!editor.is_unsaved());
        for name in ["A", "B", "C"] {
            act(&mut editor, SceneAct::Add);
            let place = editor.scenes.place();
            act(&mut editor, SceneAct::Rename(place, name.into()));
        }
        act(&mut editor, SceneAct::Open(1));
        act(&mut editor, SceneAct::Duplicate(1));
        assert_eq!(names(&editor), ["Scene", "A", "A 2", "B", "C"]);
        assert_eq!(editor.document.name, "A 2");
        act(&mut editor, SceneAct::Delete(0));
        assert_eq!(names(&editor), ["A", "A 2", "B", "C"]);
        assert_eq!(editor.document.name, "A 2");
        act(&mut editor, SceneAct::Delete(1));
        assert_eq!(names(&editor), ["A", "B", "C"]);
        assert_eq!(editor.document.name, "A");
        act(&mut editor, SceneAct::Delete(0));
        assert_eq!(editor.document.name, "B");
        act(&mut editor, SceneAct::Delete(1));
        act(&mut editor, SceneAct::Delete(0));
        // One is always left.
        assert_eq!(names(&editor), ["B"]);
    }

    #[test]
    fn all_scenes_are_saved_in_one_file() {
        let folder = std::env::temp_dir().join(format!("maximus-tabs-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("Castle.json");
        let mut editor = editor();
        act(&mut editor, SceneAct::Add);
        act(&mut editor, SceneAct::Rename(1, "Cellar".into()));
        editor.run_now(Command::Add(Shape::Rock, None));
        act(&mut editor, SceneAct::Add);
        act(&mut editor, SceneAct::Open(1));
        editor.camera.position.y += 2.0;
        assert!(editor.is_unsaved());
        editor.save_file(file.clone()).unwrap();
        assert!(!editor.is_unsaved());
        let cellar = editor.document.clone();

        let mut opened = self::editor();
        opened.open_file(&file).unwrap();
        assert_eq!(names(&opened), ["Scene", "Cellar", "Scene 2"]);
        assert!(opened.document == cellar && !opened.is_unsaved());
        assert_eq!(opened.name(), "Castle");
        act(&mut opened, SceneAct::Open(2));
        assert!(!opened.is_unsaved());
        // A change stays unsaved when another scene is opened.
        opened.run_now(Command::Add(Shape::Tree, None));
        act(&mut opened, SceneAct::Open(0));
        assert!(opened.is_unsaved() && opened.scene_tab(2) == "Scene 2 *");
        opened.save_file(file.clone()).unwrap();
        act(&mut opened, SceneAct::Delete(2));
        assert!(opened.is_unsaved());
        opened.save_file(file.clone()).unwrap();
        opened.open_file(&file).unwrap();
        assert_eq!(names(&opened), ["Scene", "Cellar"]);

        // A file from before scenes had names is called like the file.
        let old = r#"{"version": 7, "objects": [{"shape": "cube"}]}"#;
        std::fs::write(&file, old).unwrap();
        opened.open_file(&file).unwrap();
        assert!(names(&opened) == ["Castle"] && !opened.is_unsaved());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_new_project_leaves_the_scenes_of_the_last_one() {
        let mut editor = editor();
        act(&mut editor, SceneAct::Add);
        editor.commands.push(Command::New);
        editor.run_commands();
        assert_eq!(editor.waiting, Some(Command::New));
        editor.answer(false);
        assert!(names(&editor) == ["Scene"] && !editor.is_unsaved());
    }

    #[test]
    fn files_are_not_read_again_when_a_scene_opens_again() {
        let path = write_square("tab-files", [0, 1, 2, 0, 2, 3]);
        let mut editor = editor();
        editor.run_now(Command::ImportFile(path.clone()));
        let model = editor.document.files[0].id;
        editor.run_now(Command::File(FileAct::Place(model, None)));
        let parts = |editor: &mut Editor| {
            let scene = editor.take_changed_scene().unwrap();
            let own = scene.objects.iter().map(|object| object.mesh).max();
            (scene.meshes[own.unwrap()].clone(), scene.images)
        };
        let (mesh, images) = parts(&mut editor);
        assert_eq!(images.len(), 1);
        // The graphics card only gets what the open scene needs.
        act(&mut editor, SceneAct::Add);
        assert!(editor.take_changed_scene().unwrap().images.is_empty());
        act(&mut editor, SceneAct::Open(0));
        let (again, same_images) = parts(&mut editor);
        assert!(Arc::ptr_eq(&mesh, &again) && Arc::ptr_eq(&images[0], &same_images[0]));
        // Undo brings back what a scene had before it was left.
        editor.selected = vec![editor.document.objects.len() - 1];
        editor.run_now(Command::Delete);
        act(&mut editor, SceneAct::Open(1));
        act(&mut editor, SceneAct::Open(0));
        editor.run_now(Command::Undo);
        assert!(Arc::ptr_eq(&mesh, &parts(&mut editor).0));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    /// Ends the first step of a game in each scene, and goes on to the next one.
    const WALKS_ON: &str = "use maximus::*;
game! { pub struct Rules { steps: i32 = 0, } }
impl Game for Rules {
    fn start(&mut self) {
        show(format!(\"{} {}\", scene_name(), count(\"scenes\", 1)));
    }
    fn update(&mut self, _dt: f32) {
        self.steps += 1;
        if self.steps == 3 && scene_name() != \"Third\" {
            group(\"Music\").volume(0.5);
            next_scene();
        }
    }
}";

    #[test]
    fn a_game_goes_from_scene_to_scene_and_back() {
        let mut editor = editor();
        act(&mut editor, SceneAct::Rename(0, "First".into()));
        editor.document.add_script("rules", Some(WALKS_ON));
        for (place, name) in [(1, "Second"), (2, "Third")] {
            act(&mut editor, SceneAct::Add);
            act(&mut editor, SceneAct::Rename(place, name.into()));
            editor.finish_frame(false);
            // Code is in every scene.
            assert_eq!(editor.document.scripts.len(), 1);
        }
        editor.builds.wait(&editor.document.scripts);
        let before = (
            editor.document.clone(),
            editor.camera,
            editor.scenes.place(),
        );
        let play = |editor: &mut Editor, command| {
            editor.run_now(command);
            assert_eq!(editor.play, Play::Playing, "{:?}", editor.alert);
            let mut seen = Vec::new();
            for _ in 0..12 {
                editor.time += 1.0 / 60.0;
                editor.go_on_playing();
                editor.finish_frame(false);
                let text = editor.game.as_ref().unwrap().shown().to_owned();
                if seen.last() != Some(&text) && !text.is_empty() {
                    seen.push(text);
                }
            }
            seen
        };
        let seen = play(&mut editor, Command::PlayFromFirst);
        assert_eq!(seen, ["First 1", "Second 2", "Third 3"]);
        assert_eq!(editor.document.name, "Third");
        // How loud a script made the music goes along, until the game ends.
        let groups = editor.hearing.take_groups(Vec::new());
        assert_eq!(groups[&1].volume(), 0.5);
        editor.hearing.keep_groups(groups);
        editor.run_now(Command::Stop);
        assert!(editor.hearing.take_groups(Vec::new()).is_empty());
        assert!(
            (
                editor.document.clone(),
                editor.camera,
                editor.scenes.place()
            ) == before
        );
        act(&mut editor, SceneAct::Open(1));
        let seen = play(&mut editor, Command::Play);
        assert_eq!(seen, ["Second 1", "Third 2"]);
        // Someone who opens another scene stays there.
        act(&mut editor, SceneAct::Open(0));
        editor.run_now(Command::Stop);
        assert_eq!(
            (editor.document.name.as_str(), editor.play),
            ("First", Play::Stopped)
        );
        act(&mut editor, SceneAct::Open(1));
        play(&mut editor, Command::Play);
        editor.run_now(Command::Stop);
        assert_eq!(editor.document.name, "Second");
        assert!(!editor.can_undo() || editor.undo.iter().all(|step| step.name != "Third"));
        // What is wrong in the code is shown, also back in the scene where it was started.
        let id = editor.document.scripts[0].id;
        editor.document.script_mut(id).unwrap().code += "\nlet";
        editor.builds.wait(&editor.document.scripts);
        editor.run_now(Command::PlayFromFirst);
        assert_eq!(editor.play, Play::Stopped);
        assert_eq!(editor.document.name, "Second");
        assert_eq!(editor.codes.shown, Some(id));
        assert!(editor.codes.line.is_some() && editor.codes.open.contains(&id));
    }

    #[test]
    fn scenes_change_places() {
        let mut editor = editor();
        for name in ["A", "B", "C"] {
            act(&mut editor, SceneAct::Add);
            let place = editor.scenes.place();
            act(&mut editor, SceneAct::Rename(place, name.into()));
        }
        act(&mut editor, SceneAct::Open(1));
        act(&mut editor, SceneAct::Move(0, 3));
        assert_eq!(names(&editor), ["A", "B", "C", "Scene"]);
        assert_eq!(editor.document.name, "A");
        act(&mut editor, SceneAct::Move(0, 2));
        assert_eq!(names(&editor), ["B", "C", "A", "Scene"]);
        assert_eq!(
            (editor.document.name.as_str(), editor.scenes.place()),
            ("A", 2)
        );
        act(&mut editor, SceneAct::Move(3, 1));
        assert_eq!(names(&editor), ["B", "Scene", "C", "A"]);
        assert_eq!(editor.document.name, "A");
        act(&mut editor, SceneAct::Move(1, 9));
        act(&mut editor, SceneAct::Open(1));
        assert_eq!(editor.document.name, "Scene");
    }

    #[test]
    fn what_scenes_share_is_the_same_after_undo_and_saving() {
        use crate::reusable::ReuseAct;
        let folder = std::env::temp_dir().join(format!("maximus-shared-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("Levels.json");
        let mut editor = editor();
        let run = |editor: &mut Editor, command| {
            editor.run_now(command);
            editor.finish_frame(false);
        };
        run(&mut editor, Command::Add(Shape::Cube, None));
        let cube = editor.document.objects.len() - 1;
        run(&mut editor, Command::Reuse(ReuseAct::Save(cube)));
        let id = editor.document.reusables[0].id;
        act(&mut editor, SceneAct::Add);
        run(&mut editor, Command::Reuse(ReuseAct::Place(id, None)));
        editor.save_file(file.clone()).unwrap();
        assert!(!editor.is_unsaved());
        act(&mut editor, SceneAct::Open(0));
        assert!(!editor.is_unsaved());
        editor.document.objects[cube].glow = 3.0;
        editor.finish_frame(false);
        run(&mut editor, Command::Reuse(ReuseAct::Update(cube)));
        // Saved from here, the scene that isn't open has the change too.
        editor.save_file(file.clone()).unwrap();
        let read = Document::open(&file).unwrap();
        assert_eq!(read.others[0].objects.last().unwrap().glow, 3.0);
        act(&mut editor, SceneAct::Open(1));
        assert_eq!(editor.document.objects.last().unwrap().glow, 3.0);
        assert!(!editor.is_unsaved());
        // A step of this scene takes nothing back that was changed in the other one.
        run(&mut editor, Command::Undo);
        assert!(
            editor
                .document
                .objects
                .iter()
                .all(|object| object.reusable.is_none())
        );
        assert_eq!(editor.document.reusables[0].object.glow, 3.0);
        run(&mut editor, Command::Redo);
        assert_eq!(editor.document.objects.last().unwrap().glow, 3.0);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
