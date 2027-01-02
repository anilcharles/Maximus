//! Where screens are made: their tabs, the tree of their parts, the details of a part, and how they look in
//! the assets. screen_canvas.rs is the picture in the middle.

use std::{collections::HashMap, sync::Arc};

use egui::{
    Align, CentralPanel, Event, Frame, Id, Key, Layout, Margin, Panel, Popup, Rect, ScrollArea,
    Sense, Stroke, TextEdit, Ui, Vec2, vec2,
};

use crate::{
    document::Document,
    editor::{Command, Editor},
    editor_ui::{COMMAND, SCREEN_FOLDER, count, empty, tile},
    icons,
    material_editor::{Asset, Note, free_name},
    material_ui::{asset_name, document_tab, text_field, wide_drop},
    screen_canvas::{Held, SHAPES, View},
    screen_play::{Buttons, Pictures, paint_screen},
    screens::{
        Act, ButtonLook, Extent, Fit, Kind, Look as Surface, Opens, Order, Paint, Part, Place,
        Plan, READY_MADE, ScreenAsset, Side, Slider, Switch, Words, compared, names_in,
    },
    widgets::*,
};

/// The room for the names of values in the details.
const NAMES: f32 = 84.0;
/// The largest number of a slider.
const LARGEST: f32 = 1e6;
/// What parts are written as when they are copied.
const COPIED: &str = "maximus_screen_part";

/// Everything that can be done with screens, apart from changing what is in one that is seen.
#[derive(Clone, PartialEq, Debug)]
pub enum ScreenAct {
    /// One of `READY_MADE`.
    New(usize),
    /// A whole new one.
    Add(Box<ScreenAsset>),
    Change(Box<ScreenAsset>),
    Open(u32),
    Close(u32),
    Duplicate(u32),
    Delete(u32),
}

/// The screens that are open in tabs, and what is seen of them.
pub struct ScreenTabs {
    pub open: Vec<u32>,
    pub shown: Option<u32>,
    /// The selected part.
    pub part: Option<u32>,
    /// The name of what is selected should get the keyboard.
    pub rename: bool,
    /// Nothing while all of it fits into the middle.
    pub view: Option<View>,
    /// How large it was drawn last.
    pub zoom: f32,
    /// One of `SHAPES`.
    pub shape: usize,
    /// Over gray in place of the scene.
    pub over_gray: bool,
    pub snaps: bool,
    /// The buttons work in place of being changed.
    pub tries: bool,
    /// The button that is chosen while it is tried.
    pub tried: Option<u32>,
    /// Which look of a button is seen and changed.
    pub look: usize,
    pub search: String,
    pub held: Option<Held>,
    pub pictures: Pictures,
    pub note: Option<Note>,
    /// What remembered values are in the editor, where no script says so.
    pub values: HashMap<String, String>,
    /// Where each part was drawn last.
    pub placed: Vec<(u32, Rect)>,
}

impl Default for ScreenTabs {
    fn default() -> Self {
        Self {
            open: Vec::new(),
            shown: None,
            part: None,
            rename: false,
            view: None,
            zoom: 1.0,
            shape: 0,
            over_gray: false,
            snaps: true,
            tries: false,
            tried: None,
            look: 0,
            search: String::new(),
            held: None,
            pictures: Pictures::default(),
            note: None,
            values: HashMap::new(),
            placed: Vec::new(),
        }
    }
}

impl ScreenTabs {
    /// Forgets what is no longer there.
    pub fn check(&mut self, document: &Document) {
        self.open.retain(|id| document.screen(*id).is_some());
        let shown = self.shown.and_then(|id| document.screen(id));
        self.shown = shown.map(|screen| screen.id);
        self.part = (self.part).filter(|id| shown.is_some_and(|screen| screen.part(*id).is_some()));
        self.held = None;
    }

    pub fn leave_part(&mut self) {
        self.part = None;
    }

    pub fn select(&mut self, part: Option<u32>) {
        if self.part != part {
            self.part = part;
            self.look = 0;
        }
    }

    pub fn say(&mut self, text: impl Into<String>, is_error: bool) {
        let text = text.into();
        self.note = Some(Note { text, is_error });
    }
}

pub fn part_icon(kind: &Kind) -> icons::Icon {
    match kind {
        Kind::Panel { .. } => icons::PANEL,
        Kind::Text(_) => icons::LETTER,
        Kind::Picture { .. } => icons::IMAGE,
        Kind::Bar { .. } => icons::BAR,
        Kind::Button(_) => icons::BUTTON,
        Kind::Slider(_) => icons::SLIDER,
        Kind::Switch(_) => icons::SWITCH,
    }
}

/// The names of all remembered values that a screen shows or asks for.
pub fn values_of(screen: &ScreenAsset) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let mut add = |name: &str| {
        if !name.is_empty()
            && name.parse::<f64>().is_err()
            && !all.iter().any(|known| known == name)
        {
            all.push(name.into());
        }
    };
    for part in screen.all_parts() {
        add(compared(&part.only_if).0);
        names_in(&part.follows).for_each(&mut add);
        match &part.kind {
            Kind::Bar { value, full, .. } => {
                add(value);
                add(full);
            }
            Kind::Picture { value, .. } => add(value.trim()),
            _ => {}
        }
        if let Some((name, _)) = part.sets() {
            add(name);
        }
        if let Some(words) = part.kind.words() {
            names_in(&words.text).for_each(&mut add);
        }
    }
    all
}

/// What a remembered value is in the editor until somebody says otherwise.
pub fn sample(screen: &ScreenAsset, name: &str) -> String {
    let parts = screen.all_parts();
    let set = parts.iter().filter_map(|part| part.sets());
    if let Some((_, start)) = set.into_iter().find(|(known, _)| *known == name) {
        return start;
    }
    // What is only there with a certain value is seen here.
    let mut asked = parts.iter().map(|part| compared(&part.only_if));
    if let Some((_, Some((_, other)))) =
        asked.find(|(known, other)| *known == name && matches!(other, Some(("=", _))))
    {
        return other.into();
    }
    let is_full = |part: &&Part| matches!(&part.kind, Kind::Bar { full, .. } if full == name);
    match parts.iter().any(is_full) {
        true => "100".into(),
        false => "70".into(),
    }
}

impl Editor {
    pub fn screen_act(&mut self, act: ScreenAct) {
        self.commands.push(Command::Screen(act));
    }

    /// Does something for the person, and shows them if it went wrong.
    pub fn run_screen_act(&mut self, act: ScreenAct) {
        if let Err(error) = self.screen_act_now(act) {
            self.fail(error);
        }
    }

    /// The same for an AI tool, which leaves alone what the person looks at.
    pub fn screen_act_quietly(&mut self, act: ScreenAct) -> Result<Option<u32>, String> {
        self.materials.quiet = true;
        let result = self.screen_act_now(act);
        self.materials.quiet = false;
        result
    }

    /// Returns the id of what was made, if anything was.
    fn screen_act_now(&mut self, act: ScreenAct) -> Result<Option<u32>, String> {
        let known = |editor: &Self, id: u32| {
            let screen = editor.document.screen(id).cloned();
            screen.ok_or_else(|| "There is no such screen.".to_string())
        };
        match act {
            ScreenAct::New(kind) => {
                let scene = self.scene_number(self.scenes.place());
                let mut new = ScreenAsset::ready_made(kind, &self.name(), scene);
                new.folder = self.seen_asset_folder().filter(|_| !self.materials.quiet);
                return self.add_screen(new).map(Some);
            }
            ScreenAct::Add(new) => return self.add_screen(*new).map(Some),
            ScreenAct::Change(new) => {
                let mut new = *new;
                known(self, new.id)?;
                new.check()?;
                new.name = self.free_screen_name(&new.name, new.id);
                let id = new.id;
                *self.document.screen_mut(id)? = new;
            }
            ScreenAct::Open(id) => {
                known(self, id)?;
                if self.materials.quiet {
                    return Ok(None);
                }
                // From now on, the keys are for the parts.
                self.editing = None;
                self.show_viewport();
                let tabs = &mut self.screens;
                if !tabs.open.contains(&id) {
                    tabs.open.push(id);
                }
                (tabs.shown, tabs.part, tabs.view) = (Some(id), None, None);
                (tabs.held, tabs.tries, tabs.note) = (None, false, None);
                tabs.search.clear();
                // The files may have changed since.
                tabs.pictures.clear();
                self.end_drag(false);
                self.timeline.select_nothing();
            }
            ScreenAct::Close(id) => {
                let tabs = &mut self.screens;
                let place = tabs.open.iter().position(|open| *open == id);
                tabs.open.retain(|open| *open != id);
                if tabs.shown == Some(id) {
                    tabs.shown = None;
                    let last = tabs.open.len().saturating_sub(1);
                    if let Some(&next) = place.and_then(|place| tabs.open.get(place.min(last))) {
                        return self.screen_act_now(ScreenAct::Open(next));
                    }
                }
            }
            ScreenAct::Duplicate(id) => {
                let copy = (*known(self, id)?).clone();
                return self.add_screen(copy).map(Some);
            }
            ScreenAct::Delete(id) => {
                let name = known(self, id)?.name.clone();
                let mut others = self.document.screens.iter().filter(|known| known.id != id);
                if let Some(user) = others.find(|known| known.opens_screens().any(|to| to == id)) {
                    let user = &user.name;
                    return Err(format!(
                        "{name} can't be deleted: a button of {user} opens it."
                    ));
                }
                self.document.screens.retain(|known| known.id != id);
                self.screens.check(&self.document);
                self.materials.check(&self.document);
            }
        }
        Ok(None)
    }

    fn free_screen_name(&self, name: &str, id: u32) -> String {
        let others = self.document.screens.iter().filter(|known| known.id != id);
        let others: Vec<_> = others.map(|known| known.name.as_str()).collect();
        free_name(name, &others)
    }

    fn add_screen(&mut self, mut new: ScreenAsset) -> Result<u32, String> {
        new.check()?;
        let ids = self.document.screens.iter().map(|known| known.id);
        new.id = ids.max().unwrap_or(0) + 1;
        new.name = self.free_screen_name(&new.name, new.id);
        let id = new.id;
        self.document.screens.push(Arc::new(new));
        if !self.materials.quiet {
            self.choose(Asset::Screen(id));
        }
        Ok(id)
    }

    /// Changes the screen that is seen, at once. Says what is wrong if that can't be.
    pub fn edit_screen(&mut self, change: impl FnOnce(&mut ScreenAsset)) {
        let shown = self.screens.shown.and_then(|id| self.document.screen(id));
        let Some(known) = shown.filter(|_| self.can_edit()).cloned() else {
            return;
        };
        let mut new = (*known).clone();
        change(&mut new);
        self.keep_screen(&known, new);
    }

    fn keep_screen(&mut self, known: &ScreenAsset, new: ScreenAsset) {
        if *known == new || !self.can_edit() {
            return;
        }
        self.screens.note = None;
        match self.screen_act_now(ScreenAct::Change(new.into())) {
            Ok(_) => {
                let tabs = &mut self.screens;
                let screen = self.document.screen(known.id);
                tabs.part = tabs
                    .part
                    .filter(|id| screen.is_some_and(|new| new.part(*id).is_some()));
            }
            Err(error) => self.screens.say(error, true),
        }
    }

    /// Puts a new part into the selected panel, or next to what is selected.
    pub fn add_part(&mut self, part: Part) {
        let selected = self.screens.part;
        let mut added = None;
        self.edit_screen(|screen| {
            let inside = selected.filter(|id| {
                let part = screen.part(*id);
                part.is_some_and(|part| matches!(part.kind, Kind::Panel { .. }))
            });
            let around = match selected {
                _ if inside.is_some() => inside,
                Some(id) => screen.around(id).map(|panel| panel.id),
                None => None,
            };
            let list = screen.list_mut(around);
            let place =
                list.and_then(|list| list.iter().position(|part| Some(part.id) == selected));
            let place = place.map_or(usize::MAX, |place| place + 1);
            added = Some(screen.put(part, around, place));
        });
        if added.is_some() {
            self.screens.select(added);
        }
    }

    pub fn duplicate_part(&mut self) {
        let shown = self.screens.shown.and_then(|id| self.document.screen(id));
        let part = self.screens.part.and_then(|id| shown?.part(id)).cloned();
        let Some(mut part) = part else { return };
        let mut new = None;
        self.edit_screen(|screen| {
            let Some(around) = screen
                .around(part.id)
                .map(|panel| panel.id)
                .map(Some)
                .or(Some(None))
            else {
                return;
            };
            let Some(list) = screen.list_mut(around) else {
                return;
            };
            let place = list.iter().position(|known| known.id == part.id);
            // Where everything has a place of its own, both are seen.
            part.place.offset = part.place.offset.map(|offset| offset + 20.0);
            new = Some(screen.put(part, around, place.map_or(usize::MAX, |place| place + 1)));
        });
        if new.is_some() {
            self.screens.select(new);
        }
    }

    pub fn delete_part(&mut self) {
        let Some(id) = self.screens.part else { return };
        let mut next = None;
        self.edit_screen(|screen| {
            let Some((around, place, _)) = screen.take(id) else {
                return;
            };
            // The next one, so that several can be deleted one after another.
            let list = screen.list_mut(around);
            let list = list.map(|list| list.iter().map(|part| part.id).collect::<Vec<_>>());
            let list = list.unwrap_or_default();
            next = list.get(place).or(list.last()).copied().or(around);
        });
        self.screens.select(next);
    }

    /// The selected part as a text, for the clipboard.
    pub fn copy_part(&self) -> Option<String> {
        let screen = self.document.screen(self.screens.shown?)?;
        let part = screen.part(self.screens.part?)?;
        serde_json::to_string(&serde_json::json!({ COPIED: part })).ok()
    }

    fn paste_part(&mut self, text: &str) {
        let read = serde_json::from_str::<serde_json::Value>(text).ok();
        let part = read.and_then(|mut read| {
            let part = read.get_mut(COPIED)?.take();
            serde_json::from_value::<Part>(part).ok()
        });
        match part {
            Some(mut part) => {
                // An image or a screen of another project would be another one here.
                self.forget_missing(&mut part);
                self.add_part(part);
            }
            None => self
                .screens
                .say("What was copied is no part of a screen.", true),
        }
    }

    fn forget_missing(&self, part: &mut Part) {
        match &mut part.kind {
            Kind::Picture { image, .. } => {
                *image = image.filter(|id| self.document.image(*id).is_some());
            }
            Kind::Button(button) => {
                if let Act::OpenScreen(id) = button.act
                    && self.document.screen(id).is_none()
                {
                    button.act = Act::Nothing;
                }
            }
            _ => {}
        }
        for inside in &mut part.parts {
            self.forget_missing(inside);
        }
    }

    pub fn is_in_screen(&self) -> bool {
        self.screens.shown.is_some() && !self.full_window
    }

    /// The keys that are for the screen that is seen.
    pub fn screen_shortcut(&mut self, event: &Event) -> bool {
        match event {
            Event::Copy => self.commands.push(Command::CopyNodes),
            Event::Cut => {
                self.commands.push(Command::CopyNodes);
                self.commands.push(Command::Delete);
            }
            Event::Paste(text) => self.paste_part(text),
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                let way = match key {
                    Key::ArrowLeft => vec2(-1.0, 0.0),
                    Key::ArrowRight => vec2(1.0, 0.0),
                    Key::ArrowUp => vec2(0.0, -1.0),
                    Key::ArrowDown => vec2(0.0, 1.0),
                    Key::Enter if self.screens.tries => {
                        self.press_tried();
                        return true;
                    }
                    Key::Escape if self.screens.tries => {
                        self.screens.tries = false;
                        return true;
                    }
                    Key::Escape => {
                        // First the panel around it, and then nothing.
                        let shown = self.screens.shown.and_then(|id| self.document.screen(id));
                        let around = self.screens.part.and_then(|id| shown?.around(id));
                        let around = around.map(|part| part.id);
                        self.screens.held = None;
                        self.screens.select(around);
                        return true;
                    }
                    _ => return false,
                };
                if self.screens.tries {
                    self.move_tried(way);
                } else {
                    self.nudge_part(way * if modifiers.shift { 10.0 } else { 1.0 });
                }
            }
            _ => return false,
        }
        true
    }

    pub fn screen_status(&self) -> String {
        let shown = self.screens.shown.and_then(|id| self.document.screen(id));
        let part = self.screens.part.and_then(|id| shown?.part(id));
        match part {
            _ if self.screens.tries => {
                "Trying the buttons, also with the arrow keys and Enter. Esc ends it".into()
            }
            Some(part) => format!("{} selected", part.name),
            None => "No part selected".into(),
        }
    }

    /// The tabs of the screens that are open.
    pub fn screen_tabs(&mut self, ui: &mut Ui) {
        for id in self.screens.open.clone() {
            let Some(screen) = self.document.screen(id).cloned() else {
                continue;
            };
            let mut close = false;
            let is_shown = self.screens.shown == Some(id);
            let tab = document_tab(
                ui,
                &screen.name,
                is_shown,
                Some((icons::SCREEN, &mut close)),
            );
            if close || tab.middle_clicked() {
                self.screen_act(ScreenAct::Close(id));
            } else if tab.clicked() && !is_shown {
                self.screen_act(ScreenAct::Open(id));
            }
        }
    }

    /// Everything between the toolbar and the status bar while a screen is open.
    pub fn screen_workspace(&mut self, ui: &mut Ui) {
        let shown = self.screens.shown.and_then(|id| self.document.screen(id));
        let Some(known) = shown.cloned() else { return };
        let mut new = (*known).clone();
        let panel = |margin: Margin| Frame::new().fill(PANEL).outer_margin(margin);
        let none = Margin::ZERO;
        let editable = self.can_edit();
        Panel::right("screen details")
            .default_size(314.0)
            .size_range(270.0..=520.0)
            .show_separator_line(false)
            .frame(panel(Margin { left: 2, ..none }))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                tabs(ui, &["Details"], 0);
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.add_enabled_ui(editable, |ui| self.screen_details(ui, &mut new));
                });
            });
        self.below_panel(ui);
        Panel::left("screen parts")
            .default_size(246.0)
            .size_range(170.0..=460.0)
            .show_separator_line(false)
            .frame(panel(Margin { right: 2, ..none }))
            .show(ui, |ui| self.parts_panel(ui, &mut new, editable));
        CentralPanel::no_frame().frame(panel(none)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.document_tabs(ui);
            self.screen_toolbar(ui);
            let size = vec2(
                ui.available_width(),
                (ui.available_height() - 26.0).max(40.0),
            );
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            self.screen_canvas(ui, rect, &mut new, editable);
            bar(ui, 26.0, PANEL, 10.0, |ui| {
                let (text, color) = match &self.screens.note {
                    Some(note) if note.is_error => (note.text.clone(), HALT),
                    Some(note) => (note.text.clone(), BRIGHT),
                    None => (self.screen_note(&new), SOFT),
                };
                let text = egui::RichText::new(text).color(color);
                ui.add(egui::Label::new(text).truncate());
            });
        });
        // Something else may have changed it in the meantime, such as a key.
        if self
            .document
            .screen(known.id)
            .is_some_and(|now| Arc::ptr_eq(now, &known))
        {
            self.keep_screen(&known, new);
        }
    }

    /// What may surprise somebody later, or when the screen is seen.
    fn screen_note(&self, screen: &ScreenAsset) -> String {
        let same =
            |other: &&Arc<ScreenAsset>| other.opens == Opens::WithEsc && other.id != screen.id;
        let other = self.document.screens.iter().find(same);
        let scene = |id: u64| {
            let places = 0..self.scenes.count();
            let mut places = places.filter(|place| self.scene_number(*place) == id);
            places.next().map(|place| self.scene_called(place))
        };
        match &screen.opens {
            Opens::WithEsc => match other {
                Some(other) => format!("{} opens with Esc too. Only one of them will", other.name),
                None => "Opens with Esc, or Start on a controller, while the game plays".into(),
            },
            Opens::WithScenes(scenes) if scenes.is_empty() => "Opens with every scene".into(),
            Opens::WithScenes(scenes) => {
                let names: Vec<_> = scenes.iter().filter_map(|id| scene(*id)).collect();
                match names.is_empty() {
                    true => "The scenes that it opens with are gone. Choose others in the details"
                        .into(),
                    false => format!("Opens with {}", names.join(", ")),
                }
            }
            Opens::WithKeys(keys) if keys.is_empty() => {
                "Choose the key that opens it in the details".into()
            }
            Opens::WithKeys(keys) => format!("{} opens and closes it", keys.join(" or ")),
            Opens::ByCode => format!(
                "Opens when a script says screen::open({:?}), or by a button",
                screen.name
            ),
        }
    }

    fn new_part_items(&mut self, ui: &mut Ui) {
        for (kind, name) in Kind::NAMES.into_iter().enumerate() {
            if menu_item(ui, name, "", false, true) {
                self.screens.held = None;
                self.add_part(Part::new(kind));
            }
        }
    }

    fn parts_panel(&mut self, ui: &mut Ui, screen: &mut ScreenAsset, editable: bool) {
        ui.spacing_mut().item_spacing.y = 0.0;
        tabs(ui, &["Parts"], 0);
        bar(ui, 32.0, PANEL, 6.0, |ui| {
            let add = icon_button(ui, icons::PLUS, "Add a part", Look::Plain, editable);
            Popup::menu(&add).show(|ui| {
                ui.set_width(170.0);
                self.new_part_items(ui);
            });
            let width = ui.available_width();
            search(ui, &mut self.screens.search, width);
        });
        fn lines(parts: &[Part], depth: usize, all: &mut Vec<(Part, usize)>) {
            for part in parts {
                let mut own = part.clone();
                own.parts.clear();
                all.push((own, depth));
                lines(&part.parts, depth + 1, all);
            }
        }
        let mut all = Vec::new();
        lines(&screen.parts, 0, &mut all);
        let total = all.len();
        let wanted = self.screens.search.trim().to_lowercase();
        let searching = !wanted.is_empty();
        all.retain(|(part, _)| !searching || part.name.to_lowercase().contains(&wanted));
        let mut moved = None;
        ScrollArea::vertical()
            .auto_shrink(false)
            .max_height(ui.available_height() - 22.0)
            .show(ui, |ui| {
                if total == 0 {
                    empty(ui, "Nothing in it yet. Add a part with the plus.");
                }
                for (part, depth) in &all {
                    let depth = if searching { 0 } else { *depth };
                    ui.push_id(part.id, |ui| {
                        if let Some(to) = self.part_row(ui, screen, part, depth, editable) {
                            moved = Some(to);
                        }
                    });
                }
                // Dropped below the rows, it leaves its panel.
                let rest = ui.available_rect_before_wrap();
                let rest = ui.interact(rest, ui.scope_id().with("rest"), Sense::click());
                if rest.clicked() {
                    self.screens.select(None);
                }
                if let Some(part) = rest.dnd_release_payload::<DraggedPart>() {
                    moved = Some((part.0, None, usize::MAX));
                }
            });
        if let Some((id, panel, place)) = moved.filter(|_| editable) {
            move_part(screen, id, panel, place);
            self.screens.select(Some(id));
        }
        let y = ui.cursor().top();
        let line = Stroke::new(1.0, LINE);
        ui.painter().hline(ui.max_rect().x_range(), y, line);
        bar(ui, 22.0, PANEL, 10.0, |ui| {
            ui.label(soft(count(total, "part")).size(SMALL));
        });
    }

    /// Returns what should go where, if something was let go on it.
    fn part_row(
        &mut self,
        ui: &mut Ui,
        screen: &mut ScreenAsset,
        part: &Part,
        depth: usize,
        editable: bool,
    ) -> Option<(u32, Option<u32>, usize)> {
        let id = part.id;
        let selected = self.screens.part == Some(id);
        let row = Row {
            icon: Some(part_icon(&part.kind)),
            text: &part.name,
            right: part.kind.name(),
            selected,
            dim: part.hidden,
            indent: depth as f32 * 16.0,
        };
        let response = row.show(ui, 22.0, 34.0);
        let response = match editable {
            true => response.interact(Sense::click_and_drag()),
            false => response,
        };
        response.dnd_set_drag_payload(DraggedPart(id));
        if response.clicked() || response.secondary_clicked() || response.drag_started() {
            self.screens.select(Some(id));
        }
        if response.double_clicked() {
            self.screens.rename = true;
        }
        let eye = Rect::from_center_size(
            response.rect.right_center() - vec2(17.0, 0.0),
            vec2(28.0, 22.0),
        );
        let click = ui.interact(eye, response.id.with("eye"), Sense::click());
        let icon = if part.hidden { icons::SHUT } else { icons::EYE };
        let color = match selected {
            _ if click.hovered() => BRIGHT,
            true => ON_SELECTED,
            false => SOFT,
        };
        let square = Rect::from_center_size(eye.center(), Vec2::splat(14.0));
        icon.paint(ui.painter(), square, color);
        let show = if part.hidden { "Show" } else { "Hide" };
        if click.on_hover_text(show).clicked()
            && editable
            && let Some(part) = screen.part_mut(id)
        {
            part.hidden = !part.hidden;
        }
        response.context_menu(|ui| self.screen_part_menu(ui, screen, editable));
        // Above, into or below the row, as the mouse is.
        let pointer = ui.ctx().pointer_latest_pos()?;
        let dragged = response.dnd_hover_payload::<DraggedPart>();
        let dragged = dragged.filter(|dragged| dragged.0 != id)?;
        let part_of_row = (pointer.y - response.rect.top()) / response.rect.height();
        let is_panel = matches!(part.kind, Kind::Panel { .. });
        let into = is_panel && (0.25..0.75).contains(&part_of_row);
        let below = part_of_row > 0.5;
        let line = Stroke::new(1.5, FOCUS);
        let rect = response.rect;
        match into {
            true => {
                let inside = egui::StrokeKind::Inside;
                ui.painter().rect_stroke(rect, 2.0, line, inside);
            }
            false => {
                let y = if below { rect.bottom() } else { rect.top() };
                let start = rect.left() + 10.0 + depth as f32 * 16.0;
                ui.painter().hline(start..=rect.right(), y, line);
            }
        }
        response.dnd_release_payload::<DraggedPart>()?;
        if into {
            return Some((dragged.0, Some(id), usize::MAX));
        }
        let around = screen.around(id).map(|panel| panel.id);
        let list = screen.list_mut(around)?;
        let place = list.iter().position(|known| known.id == id)?;
        Some((dragged.0, around, place + usize::from(below)))
    }

    /// What a right click on a part offers.
    pub fn screen_part_menu(&mut self, ui: &mut Ui, screen: &mut ScreenAsset, editable: bool) {
        ui.set_width(210.0);
        let Some(id) = self.screens.part else {
            if editable {
                self.new_part_items(ui);
            }
            return;
        };
        ui.add_enabled_ui(editable, |ui| {
            sub_menu(ui, "Add", |ui| self.new_part_items(ui));
        });
        menu_line(ui);
        let key = |key: &str| format!("{COMMAND}{key}");
        self.item(ui, "Copy", &key("C"), true, Command::CopyNodes);
        self.item(ui, "Duplicate", &key("D"), editable, Command::Duplicate);
        self.item(ui, "Rename", "F2", editable, Command::Rename);
        let hidden = screen.part(id).is_some_and(|part| part.hidden);
        let show = if hidden { "Show" } else { "Hide" };
        if menu_item(ui, show, "", false, editable)
            && let Some(part) = screen.part_mut(id)
        {
            part.hidden = !hidden;
        }
        if menu_item(ui, "Put into a Panel", "", false, editable) {
            let panel = into_panel(screen, id);
            self.screens.select(panel);
        }
        menu_line(ui);
        for (name, step) in [("Move Up", -1), ("Move Down", 1)] {
            if menu_item(ui, name, "", false, editable) {
                step_part(screen, id, step);
            }
        }
        menu_line(ui);
        self.item(ui, "Delete", "Delete", editable, Command::Delete);
    }

    fn screen_details(&mut self, ui: &mut Ui, screen: &mut ScreenAsset) {
        let rename = std::mem::take(&mut self.screens.rename);
        let (shown, selected) = (screen.id, self.screens.part);
        // Each part has its own fields, or what is typed would land in another.
        ui.push_id((shown, selected), |ui| {
            let Some(id) = selected.filter(|id| screen.part(*id).is_some()) else {
                return self.whole_screen_details(ui, screen, rename);
            };
            let around = screen.around(id).cloned();
            let Some(mut part) = screen.part(id).cloned() else {
                return;
            };
            let field = Id::unique(("part name", shown, id));
            let icon = part_icon(&part.kind);
            let name = asset_name(ui, icon, &part.name, part.kind.name(), field, rename);
            if let Some(name) = name.filter(|name| !name.trim().is_empty()) {
                part.name = name.trim().into();
            }
            match &mut part.kind {
                Kind::Panel {
                    order,
                    gap,
                    padding,
                    look,
                } => {
                    section(ui, "Parts in It", |ui| {
                        wide_property(ui, "Placed", NAMES, false, |ui| {
                            let orders = [Order::Free, Order::Column, Order::Row];
                            let chosen = orders.iter().position(|known| known == order);
                            if let Some(new) = tight_choices(ui, &["Free", "Column", "Row"], chosen)
                            {
                                *order = orders[new];
                            }
                        });
                        if *order != Order::Free {
                            length(ui, "Gap", gap, 0.0, 100.0);
                        }
                        length(ui, "Sides", &mut padding[0], 0.0, 200.0);
                        length(ui, "Top, bottom", &mut padding[1], 0.0, 200.0);
                    });
                    section(ui, "Look", |ui| look_rows(ui, look));
                }
                Kind::Text(words) => {
                    section(ui, "Text", |ui| {
                        self.words_rows(ui, words);
                        paint_row(ui, "Color", &mut words.color);
                    });
                }
                Kind::Picture {
                    image,
                    value,
                    fit,
                    color,
                    corners,
                } => {
                    section(ui, "Picture", |ui| {
                        self.image_row(ui, image);
                        name_row(
                            ui,
                            "Or named by",
                            value,
                            "A remembered value. While it is the name of an image in the assets, that one is seen",
                        );
                        wide_property(ui, "Fits", NAMES, false, |ui| {
                            let fits = [Fit::Inside, Fit::Fill, Fit::Stretch];
                            let chosen = fits.iter().position(|known| known == fit);
                            if let Some(new) =
                                tight_choices(ui, &["Inside", "Fill", "Stretch"], chosen)
                            {
                                *fit = fits[new];
                            }
                        });
                        paint_row(ui, "Color", color);
                        length(ui, "Corners", corners, 0.0, 200.0);
                    });
                }
                Kind::Bar {
                    value,
                    full,
                    color,
                    look,
                } => {
                    section(ui, "Bar", |ui| {
                        name_row(ui, "Shows", value, "What scripts call it in remember");
                        name_row(
                            ui,
                            "Full at",
                            full,
                            "A number, or the name of another remembered value",
                        );
                        paint_row(ui, "Color", color);
                    });
                    section(ui, "Behind It", |ui| look_rows(ui, look));
                }
                Kind::Slider(slider) => {
                    let Slider {
                        value,
                        from,
                        to,
                        step,
                        start,
                        keeps,
                        color,
                        normal,
                        chosen,
                    } = &mut **slider;
                    section(ui, "Slider", |ui| {
                        name_row(ui, "Sets", value, SETS);
                        for (name, value) in
                            [("From", from), ("To", to), ("Step", step), ("At first", start)]
                        {
                            plain_number(ui, name, value);
                        }
                        // Without a step it would stay where it is.
                        if *step <= 0.0 {
                            *step = 1.0;
                        }
                        keeps_row(ui, keeps);
                        paint_row(ui, "Color", color);
                    });
                    self.control_looks(ui, normal, chosen);
                }
                Kind::Switch(switch) => {
                    let Switch {
                        value,
                        start,
                        keeps,
                        color,
                        normal,
                        chosen,
                    } = &mut **switch;
                    section(ui, "Switch", |ui| {
                        name_row(ui, "Sets", value, SETS);
                        wide_flag(ui, "On at first", NAMES, start, false);
                        keeps_row(ui, keeps);
                        paint_row(ui, "Color", color);
                    });
                    self.control_looks(ui, normal, chosen);
                }
                Kind::Button(button) => {
                    section(ui, "Text", |ui| self.words_rows(ui, &mut button.words));
                    section(ui, "When Pressed", |ui| {
                        self.act_rows(ui, &mut button.act, shown);
                    });
                    section(ui, "Look", |ui| {
                        let names = ["Normal", "Chosen", "Pressed"];
                        if let Some(new) = choices(ui, &names, Some(self.screens.look)) {
                            self.screens.look = new;
                        }
                        ui.add_space(3.0);
                        let own = &mut button.looks_mut()[self.screens.look];
                        let ButtonLook { look, text_color } = &mut **own;
                        paint_row(ui, "Text color", text_color);
                        look_rows(ui, look);
                    });
                }
            }
            section(ui, "Place", |ui| {
                place_rows(ui, &mut part.place, around.as_ref(), self.drawn_size_of(id));
            });
            let is_free = around.as_ref().is_none_or(|panel| {
                matches!(&panel.kind, Kind::Panel { order: Order::Free, .. })
            });
            if is_free {
                section(ui, "Follows an Object", |ui| {
                    name_row(
                        ui,
                        "Object",
                        &mut part.follows,
                        "The name of an object in the scene. {target} is the one that a remembered value names",
                    );
                    if !part.follows.is_empty() {
                        plain_number(ui, "Meters above", &mut part.above);
                        ui.label(soft(
                            "In the game, its middle is over the object, moved by Away by. Here it is where its place says.",
                        ));
                    }
                });
            }
            section(ui, "Only Seen If", |ui| {
                name_row(
                    ui,
                    "Value",
                    &mut part.only_if,
                    "The name of a remembered value that is neither empty, 0 nor false. Or compare it: weapon = bow, health < 30, points >= cost",
                );
            });
            self.sample_section(ui, screen);
            if let Some(known) = screen.part_mut(id)
                && *known != part
            {
                // What is in it may have changed by a menu in the meantime.
                part.parts = std::mem::take(&mut known.parts);
                *known = part;
            }
        });
    }

    /// How large a part is drawn, in the lengths of screens.
    fn drawn_size_of(&self, id: u32) -> Option<Vec2> {
        let placed = self.screens.placed.iter().find(|(known, _)| *known == id);
        placed.map(|(_, rect)| rect.size())
    }

    fn whole_screen_details(&mut self, ui: &mut Ui, screen: &mut ScreenAsset, rename: bool) {
        let field = Id::unique(("screen name", screen.id));
        if let Some(name) = asset_name(ui, icons::SCREEN, &screen.name, "Screen", field, rename) {
            screen.name = name;
        }
        self.screen_rows(ui, screen);
        self.sample_section(ui, screen);
    }

    /// When a screen opens, and what it does to the game.
    fn screen_rows(&mut self, ui: &mut Ui, screen: &mut ScreenAsset) {
        section(ui, "Opens", |ui| {
            let here = self.scene_number(self.scenes.place());
            let chosen = match &screen.opens {
                Opens::WithScenes(_) => 0,
                Opens::WithEsc => 1,
                Opens::WithKeys(_) => 2,
                Opens::ByCode => 3,
            };
            let names = ["Scene", "Esc", "Key", "Code"];
            if let Some(new) = tight_choices(ui, &names, Some(chosen)).filter(|new| *new != chosen)
            {
                screen.opens = match new {
                    0 => Opens::WithScenes(vec![here]),
                    1 => Opens::WithEsc,
                    2 => Opens::WithKeys(vec!["I".into()]),
                    _ => Opens::ByCode,
                };
                // Everybody expects a pause menu to do that.
                screen.pauses |= new == 1;
            }
            ui.add_space(3.0);
            if let Opens::WithScenes(scenes) = &mut screen.opens {
                let mut all = scenes.is_empty();
                if check(ui, &mut all, "All scenes").changed() {
                    *scenes = if all { Vec::new() } else { vec![here] };
                }
                for place in 0..self.scenes.count() {
                    let scene = self.scene_number(place);
                    let mut on = scenes.contains(&scene);
                    let name = self.scene_called(place);
                    ui.add_enabled_ui(!all, |ui| {
                        // The last one can't be taken away, because none means all.
                        if check(ui, &mut on, &name).changed() && (on || scenes.len() > 1) {
                            scenes.retain(|known| *known != scene);
                            if on {
                                scenes.push(scene);
                            }
                        }
                    });
                }
            }
            if let Opens::WithKeys(keys) = &mut screen.opens {
                wide_property(ui, "Keys", NAMES, false, |ui| {
                    let text = match keys.is_empty() {
                        true => "Choose…".into(),
                        false => keys.join(", "),
                    };
                    Popup::menu(&wide_drop(ui, &text)).show(|ui| {
                        tall_menu(ui, |ui| {
                            menu_title(ui, "Open it, and close it again");
                            for (name, _) in crate::game::KEYS {
                                let is_on = keys.iter().any(|key| key == name);
                                if menu_item(ui, name, "", is_on, true) {
                                    match is_on {
                                        true => keys.retain(|key| key != name),
                                        false => keys.push(name.into()),
                                    }
                                }
                            }
                        });
                    });
                });
                ui.label(soft(
                    "The same key closes it. Those that start with Pad are on a controller.",
                ));
            }
            if screen.opens == Opens::ByCode {
                let text = format!("In a script: screen::open({:?})", screen.name);
                ui.label(soft(text));
            }
        });
        section(ui, "The Game Behind It", |ui| {
            let mut closes = !screen.stays;
            wide_flag(ui, "Waits", NAMES, &mut screen.pauses, false);
            wide_flag(ui, "Hides others", NAMES, &mut screen.alone, false);
            if !matches!(screen.opens, Opens::WithScenes(_)) && screen.has_buttons() {
                wide_flag(ui, "Esc closes", NAMES, &mut closes, true);
                screen.stays = !closes;
            }
            wide_number(
                ui,
                "Darker",
                NAMES,
                &mut screen.darkens,
                0.0,
                0.0..=1.0,
                false,
            );
        });
        section(ui, "Feel", |ui| {
            wide_number(
                ui,
                "Fade, s",
                NAMES,
                &mut screen.fades,
                0.0,
                0.0..=1.0,
                false,
            );
            if screen.has_buttons() {
                self.sound_row(ui, "Choosing", &mut screen.choose_sound);
                self.sound_row(ui, "Pressing", &mut screen.press_sound);
            }
        });
    }

    /// A sound of the assets, or none.
    fn sound_row(&mut self, ui: &mut Ui, name: &str, sound: &mut Option<u32>) {
        wide_property(ui, name, NAMES, false, |ui| {
            let known = sound.and_then(|id| self.document.sound(id));
            let text = known.map_or("No sound", |sound| &sound.name).to_string();
            Popup::menu(&wide_drop(ui, &text)).show(|ui| {
                tall_menu(ui, |ui| {
                    if menu_item(ui, "No sound", "", sound.is_none(), true) {
                        *sound = None;
                    }
                    for known in &self.document.sounds {
                        if menu_item(ui, &known.name, "", *sound == Some(known.id), true) {
                            *sound = Some(known.id);
                        }
                    }
                    menu_line(ui);
                    let import = Command::Sound(crate::sound_editor::SoundAct::Import(Vec::new()));
                    self.item(ui, "Import Sound…", "", true, import);
                });
            });
        });
    }

    fn control_looks(&mut self, ui: &mut Ui, normal: &mut Surface, chosen: &mut Surface) {
        section(ui, "Behind It", |ui| {
            let now = self.screens.look.min(1);
            if let Some(new) = choices(ui, &["Normal", "Chosen"], Some(now)) {
                self.screens.look = new;
            }
            ui.add_space(3.0);
            look_rows(ui, if now == 0 { normal } else { chosen });
        });
    }

    /// What the remembered values are here, where no script says so.
    fn sample_section(&mut self, ui: &mut Ui, screen: &ScreenAsset) {
        let names = values_of(screen);
        if names.is_empty() {
            return;
        }
        section(ui, "Try with", |ui| {
            for name in names {
                let usual = sample(screen, &name);
                let known = self.screens.values.get(&name).cloned();
                let shown = known.clone().unwrap_or_else(|| usual.clone());
                let mut new = None;
                let reset = wide_property(ui, &name, NAMES, known.is_some(), |ui| {
                    new = text_field(ui, Id::unique(("sample", &name)), &shown, false);
                });
                if reset {
                    self.screens.values.remove(&name);
                } else if let Some(new) = new {
                    self.screens.values.insert(name, new);
                }
            }
            ui.label(soft(
                "Only for this picture. In the game, scripts say what they are.",
            ));
        });
    }

    fn words_rows(&mut self, ui: &mut Ui, words: &mut Words) {
        let id = ui.scope_id().with("words");
        let field = TextEdit::multiline(&mut words.text)
            .id(id)
            .margin(Margin::symmetric(7, 4))
            .desired_rows(1)
            .desired_width(ui.available_width());
        ui.add(field);
        ui.add_space(2.0);
        wide_property(ui, "Value", NAMES, false, |ui| {
            let mut names: Vec<String> = vec!["points".into(), "health".into(), "time:1".into()];
            for screen in &self.document.screens {
                for name in values_of(screen) {
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
            }
            Popup::menu(&wide_drop(ui, "Put one inside")).show(|ui| {
                tall_menu(ui, |ui| {
                    menu_title(ui, "Remembered by scripts");
                    for name in names {
                        if menu_item(ui, &format!("{{{name}}}"), "", false, true) {
                            words.text += &format!("{{{name}}}");
                        }
                    }
                });
            });
        });
        length(ui, "Size", &mut words.size, 4.0, 300.0);
        wide_flag(ui, "Bold", NAMES, &mut words.bold, false);
        side_row(ui, "Align", &mut words.align, ["Left", "Center", "Right"]);
        paint_row(ui, "Shadow", &mut words.shadow);
    }

    fn image_row(&mut self, ui: &mut Ui, image: &mut Option<u32>) {
        let images = self.document.images.iter();
        let mut images: Vec<_> = images.map(|image| (image.id, image.name.clone())).collect();
        images.sort_by_key(|(_, name)| name.to_lowercase());
        let known = images.iter().find(|(id, _)| Some(*id) == *image);
        let text = known.map_or("Choose…", |(_, name)| name).to_string();
        wide_property(ui, "Image", NAMES, false, |ui| {
            Popup::menu(&wide_drop(ui, &text)).show(|ui| {
                tall_menu(ui, |ui| {
                    for (id, name) in &images {
                        if menu_item(ui, name, "", *image == Some(*id), true) {
                            *image = Some(*id);
                        }
                    }
                    if !images.is_empty() {
                        menu_line(ui);
                    }
                    let import = Command::Material(crate::material_editor::Act::Import(None));
                    self.item(ui, "Import Image…", "", true, import);
                });
            });
        });
        if image.is_none() {
            ui.label(soft("You can also drag an image from the assets onto it."));
        }
    }

    fn act_rows(&mut self, ui: &mut Ui, act: &mut Act, shown: u32) {
        let others = self
            .document
            .screens
            .iter()
            .filter(|known| known.id != shown);
        let others: Vec<_> = others.map(|known| (known.id, known.name.clone())).collect();
        let first = others.first().map(|(id, _)| *id);
        let mut all = vec![
            ("Only tells scripts", Act::Nothing),
            ("Goes back", Act::Back),
        ];
        all.extend(first.map(|id| ("Opens a screen", Act::OpenScreen(id))));
        all.extend([
            ("New game", Act::NewGame(None)),
            ("Goes to a scene", Act::GoToScene(None)),
            ("Continue the last game", Act::Continue),
            ("Shows saved games", Act::SavedGames),
            ("Settings", Act::Settings),
            ("Quits the game", Act::Quit),
        ]);
        let is_same =
            |known: &Act, act: &Act| std::mem::discriminant(known) == std::mem::discriminant(act);
        let now = all.iter().find(|(_, known)| is_same(known, act));
        let text = now.map_or("Opens a screen", |(name, _)| name);
        wide_property(ui, "Does", NAMES, false, |ui| {
            Popup::menu(&wide_drop(ui, text)).show(|ui| {
                ui.set_width(210.0);
                for (name, new) in &all {
                    if menu_item(ui, name, "", is_same(new, act), true) {
                        *act = new.clone();
                    }
                }
            });
        });
        match act {
            Act::OpenScreen(id) => {
                let known = others.iter().find(|(known, _)| known == id);
                let text = known.map_or("Choose…", |(_, name)| name).to_string();
                wide_property(ui, "Screen", NAMES, false, |ui| {
                    Popup::menu(&wide_drop(ui, &text)).show(|ui| {
                        tall_menu(ui, |ui| {
                            for (other, name) in &others {
                                if menu_item(ui, name, "", other == id, true) {
                                    *id = *other;
                                }
                            }
                        });
                    });
                });
            }
            Act::NewGame(scene) | Act::GoToScene(scene) => {
                let scenes = (0..self.scenes.count())
                    .map(|place| (self.scene_number(place), self.scene_called(place)));
                let scenes: Vec<_> = scenes.collect();
                let known = scenes.iter().find(|(id, _)| Some(*id) == *scene);
                let text = known.map_or("The next one", |(_, name)| name).to_string();
                wide_property(ui, "Scene", NAMES, false, |ui| {
                    Popup::menu(&wide_drop(ui, &text)).show(|ui| {
                        tall_menu(ui, |ui| {
                            if menu_item(ui, "The next one", "", scene.is_none(), true) {
                                *scene = None;
                            }
                            for (id, name) in &scenes {
                                if menu_item(ui, name, "", *scene == Some(*id), true) {
                                    *scene = Some(*id);
                                }
                            }
                        });
                    });
                });
            }
            Act::Nothing => {
                ui.label(soft("A script asks: if game.pressed(screen, button)"));
            }
            _ => {}
        }
    }

    /// The screens in the assets, each with its own small picture.
    pub fn screen_tiles(&mut self, ui: &mut Ui, found: &dyn Fn(&str) -> bool) {
        if self.example.is_some() {
            return;
        }
        let own = self.seen_asset_folder();
        if !matches!(self.folder, 0 | SCREEN_FOLDER) && own.is_none() {
            return;
        }
        let editable = self.can_edit();
        let mut screens = self.document.screens.clone();
        screens.retain(|known| (own.is_none() || known.folder == own) && found(&known.name));
        screens.sort_by_key(|known| known.name.to_lowercase());
        for screen in &screens {
            let (id, asset) = (screen.id, Asset::Screen(screen.id));
            let response = tile(ui, &screen.name, None, true);
            let picture = response.rect.with_max_y(response.rect.bottom() - 22.0);
            self.small_screen(ui, screen, picture.shrink(3.0));
            if response.double_clicked() {
                self.screen_act(ScreenAct::Open(id));
            }
            self.tile_of(ui, &response, asset);
            response.context_menu(|ui| {
                let open = Command::Screen(ScreenAct::Open(id));
                self.item(ui, "Open", "", true, open);
                let copy = Command::Screen(ScreenAct::Duplicate(id));
                self.item(ui, "Duplicate", &format!("{COMMAND}D"), editable, copy);
                self.item(ui, "Rename", "F2", editable, Command::Rename);
                self.asset_folder_menu(ui, asset, editable);
                let delete = Command::Screen(ScreenAct::Delete(id));
                self.item(ui, "Delete", "Delete", editable, delete);
            });
            response.on_hover_text(format!(
                "{}, a screen. Double click to open it",
                screen.name
            ));
        }
    }

    /// Draws a screen small, as it is in a wide window.
    fn small_screen(&mut self, ui: &Ui, screen: &ScreenAsset, rect: Rect) {
        let (_, size) = SHAPES[0];
        let size = size * (rect.size() / size).min_elem();
        let rect = Rect::from_center_size(rect.center(), size);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(74, 76, 78));
        let mut pictures = std::mem::take(&mut self.screens.pictures);
        let images = |image: Option<u32>, name: &str| self.document.picture_file(image, name);
        let values = |name: &str| Some(sample(screen, name));
        let buttons = Buttons::default();
        paint_screen(
            &painter,
            screen,
            &images,
            &mut pictures,
            rect,
            &values,
            &buttons,
        );
        self.screens.pictures = pictures;
    }

    /// A screen that was chosen in the assets, in the inspector.
    pub fn screen_inspector(&mut self, ui: &mut Ui, id: u32, rename: bool) {
        let Some(known) = self.document.screen(id).cloned() else {
            return;
        };
        let mut new = (*known).clone();
        let field = Id::unique(("screen name", id));
        if let Some(name) = asset_name(ui, icons::SCREEN, &new.name, "Screen", field, rename) {
            new.name = name;
        }
        let size = vec2(ui.available_width(), 150.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        self.small_screen(ui, &new, rect.shrink(8.0));
        bar(ui, 34.0, PANEL, 10.0, |ui| {
            if ui.button("Open").clicked() {
                self.screen_act(ScreenAct::Open(id));
            }
        });
        self.screen_rows(ui, &mut new);
        if new != *known {
            self.screen_act(ScreenAct::Change(new.into()));
        }
    }

    pub fn new_screen_items(&mut self, ui: &mut Ui, editable: bool) {
        for (kind, (name, _)) in READY_MADE.into_iter().enumerate() {
            let command = Command::Screen(ScreenAct::New(kind));
            self.item(ui, &format!("New Screen: {name}"), "", editable, command);
        }
    }

    /// The button above the assets.
    pub fn new_screen_button(&mut self, ui: &mut Ui) {
        Popup::menu(&drop_button(ui, "New Screen")).show(|ui| {
            ui.set_width(230.0);
            for (kind, (name, about)) in READY_MADE.into_iter().enumerate() {
                let item = ui.scope(|ui| menu_item(ui, name, "", false, true));
                item.response.on_hover_text(about);
                if item.inner {
                    self.screen_act(ScreenAct::New(kind));
                }
            }
        });
    }

    /// The choice of window, what is behind the screen, and trying it.
    fn screen_toolbar(&mut self, ui: &mut Ui) {
        let zoom = self.screen_zoom();
        bar(ui, 32.0, PANEL, 6.0, |ui| {
            let tabs = &mut self.screens;
            let button = drop_button(ui, SHAPES[tabs.shape].0);
            Popup::menu(&button.on_hover_text("The shape of the player's window")).show(|ui| {
                ui.set_width(190.0);
                for (shape, (name, _)) in SHAPES.into_iter().enumerate() {
                    if menu_item(ui, name, "", tabs.shape == shape, true) {
                        (tabs.shape, tabs.view) = (shape, None);
                    }
                }
            });
            let behind = usize::from(tabs.over_gray);
            if let Some(new) = tight_choices(ui, &["Scene", "Gray"], Some(behind)) {
                tabs.over_gray = new == 1;
            }
            separator(ui);
            let look = |on: bool| if on { Look::Selected } else { Look::Plain };
            let hint = format!("Snap to the edges and middles of others  (or hold {COMMAND})");
            if icon_button(ui, icons::SNAP, &hint, look(tabs.snaps), true).clicked() {
                tabs.snaps = !tabs.snaps;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let width = 62.0;
                let (icon, text) = match tabs.tries {
                    true => (icons::STOP, "End"),
                    false => (icons::PLAY, "Try"),
                };
                let button = wide_button(ui, icon, text, tabs.tries, width);
                if button
                    .on_hover_text("Use its buttons here, without the game")
                    .clicked()
                {
                    (tabs.tries, tabs.tried) = (!tabs.tries, None);
                }
                separator(ui);
                let text = format!("{}%", (zoom * 100.0).round());
                let button = crate::material_ui::flat_button(ui, &text);
                if button.on_hover_text("Show all of it").clicked() {
                    tabs.view = None;
                }
                if icon_button(ui, icons::TARGET, "Show all of it  (F)", Look::Plain, true)
                    .clicked()
                {
                    tabs.view = None;
                }
            });
        });
    }
}

/// A part that is dragged in the tree.
struct DraggedPart(u32);

/// Moves a part, unless it would be in itself. `place` is counted before it is taken away.
pub fn move_part(screen: &mut ScreenAsset, id: u32, panel: Option<u32>, place: usize) {
    let inside = |part: &Part, wanted: u32| {
        let mut all = vec![part];
        while let Some(part) = all.pop() {
            if part.id == wanted {
                return true;
            }
            all.extend(&part.parts);
        }
        false
    };
    let moved = screen.part(id);
    if moved.is_none_or(|part| panel.is_some_and(|panel| inside(part, panel))) {
        return;
    }
    let Some((from, before, mut part)) = screen.take(id) else {
        return;
    };
    let place = match from == panel && before < place {
        true => place.saturating_sub(1),
        false => place,
    };
    if from != panel {
        // Its old place means nothing there.
        part.place.offset = [0.0; 2];
    }
    screen.put(part, panel, place);
}

pub fn step_part(screen: &mut ScreenAsset, id: u32, step: isize) {
    let around = screen.around(id).map(|panel| panel.id);
    let Some(list) = screen.list_mut(around) else {
        return;
    };
    let Some(place) = list.iter().position(|part| part.id == id) else {
        return;
    };
    let to = place.saturating_add_signed(step).min(list.len() - 1);
    let part = list.remove(place);
    list.insert(to, part);
}

/// Puts a panel around a part, which is where the part was.
fn into_panel(screen: &mut ScreenAsset, id: u32) -> Option<u32> {
    let (around, place, mut part) = screen.take(id)?;
    let mut panel = Part::new(0);
    panel.place = Place {
        extent: [Extent::Content; 2],
        ..part.place.clone()
    };
    for axis in 0..2 {
        if part.place.extent[axis] == Extent::Room {
            panel.place.extent[axis] = Extent::Room;
        }
    }
    part.place.offset = [0.0; 2];
    part.place.anchor = [Side::Start; 2];
    panel.parts.push(part);
    Some(screen.put(panel, around, place))
}

fn length(ui: &mut Ui, name: &str, value: &mut f32, least: f32, most: f32) {
    wide_property(ui, name, NAMES, false, |ui| {
        // More than the bar shows can still be typed elsewhere and must not be lost here.
        value_bar(ui, value, least..=most.max(*value), false, "", None).on_hover_text(BAR_HINT);
    });
}

fn keeps_row(ui: &mut Ui, keeps: &mut bool) {
    wide_flag(ui, "For all games", NAMES, keeps, true);
    if !*keeps {
        ui.label(soft(
            "It belongs to each saved game, and a new game begins without it.",
        ));
    }
}

/// What the field for the value of a slider or a switch says.
const SETS: &str = "The remembered value that players change with it. Scripts read it with recall";

/// A number without limits, so without a bar.
fn plain_number(ui: &mut Ui, name: &str, value: &mut f32) {
    wide_property(ui, name, NAMES, false, |ui| {
        let width = ui.available_width();
        let field = egui::DragValue::new(value)
            .speed(0.1)
            .range(-LARGEST..=LARGEST)
            .custom_formatter(|number, _| short_number(number));
        number_field(ui, None, width, field);
    });
}

fn name_row(ui: &mut Ui, name: &str, value: &mut String, hint: &str) {
    wide_property(ui, name, NAMES, false, |ui| {
        let id = ui.scope_id().with(("field", name));
        let response = ui.scope(|ui| text_field(ui, id, value, false));
        response.response.on_hover_text(hint);
        if let Some(new) = response.inner {
            *value = new.trim().into();
        }
    });
}

/// A color with a field for its name in files, such as #FF8800.
fn paint_row(ui: &mut Ui, name: &str, paint: &mut Paint) {
    wide_property(ui, name, NAMES, false, |ui| {
        ui.spacing_mut().interact_size = vec2(54.0, 20.0);
        let mut shown = paint.0;
        if ui
            .color_edit_button_srgba_unmultiplied(&mut shown)
            .changed()
        {
            paint.0 = shown;
        }
        let id = ui.scope_id().with(("paint", name));
        if let Some(new) = text_field(ui, id, &paint.text(), false)
            && let Some(new) = Paint::read(&new)
        {
            *paint = new;
        }
    });
}

fn look_rows(ui: &mut Ui, look: &mut Surface) {
    // What is in front of it can have a color too.
    ui.push_id("look", |ui| {
        paint_row(ui, "Color", &mut look.color);
        length(ui, "Corners", &mut look.corners, 0.0, 100.0);
        length(ui, "Outline", &mut look.outline, 0.0, 20.0);
        if look.outline > 0.0 {
            paint_row(ui, "Line color", &mut look.outline_color);
        }
    });
}

fn side_row(ui: &mut Ui, name: &str, side: &mut Side, names: [&str; 3]) {
    wide_property(ui, name, NAMES, false, |ui| {
        let chosen = Side::ALL.iter().position(|known| known == side);
        if let Some(new) = tight_choices(ui, &names, chosen) {
            *side = Side::ALL[new];
        }
    });
}

/// Nine places in the picture or the panel, of which one is chosen.
fn anchor_field(ui: &mut Ui, anchor: &mut [Side; 2]) {
    let (rect, _) = ui.allocate_exact_size(vec2(84.0, 54.0), Sense::hover());
    let line = Stroke::new(1.0, LINE);
    let inside = egui::StrokeKind::Inside;
    ui.painter().rect(rect, 3.0, FIELD, line, inside);
    for (row, down) in Side::ALL.into_iter().enumerate() {
        for (column, along) in Side::ALL.into_iter().enumerate() {
            let cell = rect.size() / 3.0;
            let start = rect.min + cell * vec2(column as f32, row as f32);
            let cell = Rect::from_min_size(start, cell);
            let id = ui.scope_id().with(("anchor", row, column));
            let response = ui.interact(cell, id, Sense::click());
            let is_chosen = *anchor == [along, down];
            let (size, color) = match is_chosen {
                true => (10.0, FOCUS),
                false if response.hovered() => (8.0, BRIGHT),
                false => (5.0, DIM),
            };
            let square = Rect::from_center_size(cell.center(), Vec2::splat(size));
            ui.painter().rect_filled(square, 1.5, color);
            if response.clicked() {
                *anchor = [along, down];
            }
        }
    }
}

fn place_rows(ui: &mut Ui, place: &mut Place, around: Option<&Part>, size: Option<Vec2>) {
    let order = around.map_or(Order::Free, |panel| match &panel.kind {
        Kind::Panel { order, .. } => *order,
        _ => Order::Free,
    });
    let name = around.map_or("", |panel| &panel.name);
    let field = |ui: &mut Ui, axis: usize, value: &mut f32, width: f32, most: f32| {
        let field = egui::DragValue::new(value)
            .speed(1.0)
            .range(-most..=most)
            .clamp_existing_to_range(false)
            .custom_formatter(|number, _| short_number(number));
        number_field(ui, Some(axis), width, field);
    };
    match order {
        Order::Free => {
            wide_property(ui, "Stays at", NAMES, false, |ui| {
                anchor_field(ui, &mut place.anchor);
            });
            wide_property(ui, "Away by", NAMES, false, |ui| {
                let width = (ui.available_width() - 6.0) / 2.0;
                for (axis, offset) in place.offset.iter_mut().enumerate() {
                    field(ui, axis, offset, width, 5000.0);
                }
            });
        }
        Order::Column | Order::Row => {
            let way = if order == Order::Column {
                "column"
            } else {
                "row"
            };
            let text = format!("{name} places its parts in a {way}. Drag to change the order.");
            ui.label(soft(text));
            match order {
                Order::Column => {
                    side_row(
                        ui,
                        "Stays",
                        &mut place.anchor[0],
                        ["Left", "Center", "Right"],
                    );
                }
                _ => side_row(
                    ui,
                    "Stays",
                    &mut place.anchor[1],
                    ["Top", "Middle", "Bottom"],
                ),
            }
        }
    }
    for (axis, name) in ["Width", "Height"].into_iter().enumerate() {
        wide_property(ui, name, NAMES, false, |ui| {
            let extents = [Extent::Fixed, Extent::Room, Extent::Content];
            let extent = &mut place.extent[axis];
            let now = extents.iter().position(|known| known == extent);
            let is_fixed = *extent == Extent::Fixed;
            let mut shown = match size {
                Some(size) if !is_fixed => size[axis].round(),
                _ => place.size[axis],
            };
            let width = (ui.available_width() - 132.0).max(40.0);
            ui.add_enabled_ui(is_fixed, |ui| {
                let field = egui::DragValue::new(&mut shown)
                    .speed(1.0)
                    .range(1.0..=5000.0)
                    .clamp_existing_to_range(false)
                    .custom_formatter(|number, _| short_number(number));
                number_field(ui, None, width, field);
            });
            if is_fixed {
                place.size[axis] = shown;
            }
            let names = ["Set", "Room", "Fits"];
            if let Some(new) = tight_choices(ui, &names, now) {
                // It stays as large as it was until it is changed.
                if extents[new] == Extent::Fixed {
                    place.size[axis] = shown.max(1.0);
                }
                *extent = extents[new];
            }
        })
        .then_some(());
    }
    ui.label(soft(
        "Set is a length of its own, Room takes what is free, and Fits is as large as what is in it.",
    ));
}

/// How long the sides of the picture are for a window of this shape.
pub fn room_of(shape: usize) -> Vec2 {
    Plan::room(SHAPES[shape].1)
}

#[cfg(test)]
mod tests {
    use egui::Pos2;

    use super::*;
    use crate::editor_ui::tests::{click, draw};

    fn opened() -> (Editor, egui::Context) {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::Screen(ScreenAct::New(3)));
        // It is made without opening it, as materials are.
        assert!(editor.is_scene_seen() && editor.materials.asset == Some(Asset::Screen(1)));
        editor.run_now(Command::Screen(ScreenAct::Open(1)));
        assert!(!editor.is_scene_seen());
        let context = egui::Context::default();
        apply_style(&context);
        draw(&mut editor, &context, Vec::new());
        draw(&mut editor, &context, Vec::new());
        (editor, context)
    }

    fn names(editor: &Editor) -> Vec<String> {
        let screen = editor.document.screen(1).unwrap();
        let all = screen.all_parts();
        all.iter().map(|part| part.name.clone()).collect()
    }

    fn drag(editor: &mut Editor, context: &egui::Context, from: Pos2, to: Pos2) {
        let button = |pos: Pos2, pressed: bool| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        draw(editor, context, vec![Event::PointerMoved(from)]);
        draw(editor, context, vec![button(from, true)]);
        for step in 1..=4 {
            let at = from + (to - from) * step as f32 / 4.0;
            draw(editor, context, vec![Event::PointerMoved(at)]);
        }
        draw(editor, context, vec![button(to, false)]);
        editor.finish_frame(false);
    }

    #[test]
    fn parts_are_added_moved_copied_and_deleted() {
        let (mut editor, context) = opened();
        let mut button = Part::new(4);
        button.place.offset = [400.0, 300.0];
        editor.screens.snaps = false;
        editor.add_part(button);
        editor.finish_frame(false);
        draw(&mut editor, &context, Vec::new());
        let texts = draw(&mut editor, &context, Vec::new());
        let at = texts.iter().filter(|(text, _)| text == "Button");
        // Not the one in the tree, which is at the left.
        let at = at
            .map(|(_, at)| *at)
            .find(|at| at.x > 260.0 && at.x < 960.0);
        let at = at.unwrap();
        editor.screens.select(None);
        click(&mut editor, &context, at, egui::PointerButton::Primary);
        assert!(editor.screens.part.is_some());
        let zoom = editor.screens.zoom;
        drag(&mut editor, &context, at, at + vec2(50.0, 20.0));
        let offset = |editor: &Editor| editor.document.screen(1).unwrap().parts[0].place.offset;
        let moved = offset(&editor);
        let wanted = [400.0 + 50.0 / zoom, 300.0 + 20.0 / zoom];
        assert!((moved[0] - wanted[0]).abs() <= 1.0 && (moved[1] - wanted[1]).abs() <= 1.0);
        // The whole way is one step.
        editor.run_now(Command::Undo);
        assert_eq!(offset(&editor), [400.0, 300.0]);
        editor.run_now(Command::Redo);

        editor.run_now(Command::Duplicate);
        assert_eq!(names(&editor), ["Button", "Button"]);
        let copied = editor.copy_part().unwrap();
        editor.run_now(Command::Delete);
        editor.run_now(Command::Delete);
        assert!(names(&editor).is_empty());
        editor.paste_part(&copied);
        assert_eq!(names(&editor), ["Button"]);
        editor.nudge_part(vec2(-1.0, 0.0));
        editor.paste_part("something else");
        assert!(editor.screens.note.as_ref().unwrap().is_error);
        assert_eq!(names(&editor), ["Button"]);
    }

    #[test]
    fn the_tree_puts_parts_into_panels() {
        let (mut editor, context) = opened();
        for kind in [1, 0] {
            editor.screens.select(None);
            editor.add_part(Part::new(kind));
        }
        draw(&mut editor, &context, Vec::new());
        let texts = draw(&mut editor, &context, Vec::new());
        let row = |name: &str| {
            let found = texts.iter().find(|(text, at)| text == name && at.x < 120.0);
            found.unwrap().1
        };
        drag(&mut editor, &context, row("Text"), row("Panel"));
        let screen = editor.document.screen(1).unwrap();
        assert_eq!(screen.parts.len(), 1);
        assert_eq!(screen.parts[0].parts[0].name, "Text");
        // And a panel never gets into itself.
        let mut screen = (**screen).clone();
        let (panel, text) = (screen.parts[0].id, screen.parts[0].parts[0].id);
        move_part(&mut screen, panel, Some(panel), 0);
        move_part(&mut screen, text, None, 0);
        assert_eq!(screen.parts.len(), 2);
    }

    #[test]
    fn a_screen_that_a_button_opens_stays() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::Screen(ScreenAct::New(3)));
        editor.run_now(Command::Screen(ScreenAct::New(0)));
        let mut menu = (**editor.document.screen(2).unwrap()).clone();
        let id = menu
            .all_parts()
            .iter()
            .find(|part| part.is_control())
            .unwrap()
            .id;
        if let Kind::Button(button) = &mut menu.part_mut(id).unwrap().kind {
            button.act = Act::OpenScreen(1);
        }
        editor.run_now(Command::Screen(ScreenAct::Change(menu.into())));
        editor.run_now(Command::Screen(ScreenAct::Delete(1)));
        assert_eq!(editor.document.screens.len(), 2);
        editor.run_now(Command::Screen(ScreenAct::Delete(2)));
        editor.run_now(Command::Screen(ScreenAct::Delete(1)));
        assert!(editor.document.screens.is_empty());
    }
}
