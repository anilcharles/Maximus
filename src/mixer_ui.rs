//! The Mixer below the viewport, with a strip for each group of sounds, the list of what is heard
//! now, and a group in the inspector. mixer.rs has the groups themselves.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use egui::{
    Align, Color32, CornerRadius, CursorIcon, DragValue, Id, Key, Layout, Popup, Rect, Response,
    ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::{
    document::Document,
    editor::{Below, Command, Editor, Play},
    editor_ui::{count, empty},
    hearing::{At, Fate, Playing},
    icons,
    material_editor::Asset,
    material_ui::{asset_name, text_field},
    mixer::{
        AT_ONCE, COMES_BACK, COMPRESSES, Effect, GOES_DOWN, Group, LIMITS, MASTER, Mixer, PART,
        QUIETER, STRENGTH, TONES, VOLUME, WhenFull,
    },
    widgets::*,
};

/// The room for the names in the inspector.
const NAMES: f32 = 92.0;
const TREE: f32 = 164.0;
const STRIP_WIDTH: f32 = 122.0;
/// From this height on, the strips have room for their effects.
const TALL: f32 = 250.0;
/// The room that those take at the lower end.
const EFFECTS: f32 = 111.0;
const METER: Color32 = Color32::from_rgb(126, 178, 206);
/// What a group would be without making way.
const WOULD_BE: Color32 = Color32::from_rgb(38, 57, 78);
const BACK: Color32 = Color32::from_rgb(28, 29, 31);
/// How long the line at the loudest stays, in seconds, and how fast it falls then, in decibels.
const STAYS: f32 = 1.1;
const FALLS: f32 = 25.0;

/// What a new group is made for.
#[derive(Clone, PartialEq, Debug)]
pub enum Users {
    Nothing,
    Objects(Vec<usize>),
    Sound(u32),
}

/// What a menu, a button or a key can do with groups.
#[derive(Clone, PartialEq, Debug)]
pub enum MixerAct {
    /// Adds a group inside of this one.
    New(u32, Users),
    /// Puts this in the place of the group with the same id.
    Change(Box<Group>),
    Delete(u32),
    /// All groups are heard again.
    SoloOff,
    /// Opens the Mixer with this group chosen.
    Show(u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Column {
    #[default]
    Sound,
    Object,
    Group,
    Loudness,
    Distance,
    Now,
}

const COLUMNS: [(&str, Column, f32); 6] = [
    ("Sound", Column::Sound, 0.2),
    ("Object", Column::Object, 0.18),
    ("Group", Column::Group, 0.14),
    ("Loudness", Column::Loudness, 0.17),
    ("Distance", Column::Distance, 0.11),
    ("Now", Column::Now, 0.2),
];

/// What the person looks at in the Mixer. It isn't saved.
#[derive(Default)]
pub struct MixerView {
    /// The list of what is heard, instead of the groups.
    pub lists: bool,
    folded: HashSet<u32>,
    /// The group whose name is typed, and if that only starts.
    renaming: Option<(u32, bool)>,
    reveal: Option<u32>,
    /// By what the list is sorted, and if backwards.
    sort: Option<(Column, bool)>,
    hides_heard: bool,
    hides_silent: bool,
    search: String,
    /// The loudest that each group was, and how long ago.
    peaks: HashMap<u32, (f32, f32)>,
}

/// A row of the inspector with a menu of groups.
pub struct GroupRow {
    pub own: Option<u32>,
    /// What it has without one of its own, if that isn't the one with everything.
    pub other: Option<(&'static str, Option<u32>)>,
    pub users: Users,
}

/// One line of the list.
struct Line {
    playing: Playing,
    sound: String,
    object: String,
    group: String,
    loud: f32,
    now: String,
}

fn decibels_text(value: f32) -> String {
    match value <= VOLUME[0] {
        true => "Silent".into(),
        false => format!("{} dB", short_number(f64::from(value))),
    }
}

fn hertz_text(value: f32) -> String {
    match value >= 1000.0 {
        true => format!("{} kHz", short_number(f64::from(value / 1000.0))),
        false => format!("{} Hz", value.round()),
    }
}

fn limits([low, high]: [f32; 2]) -> std::ops::RangeInclusive<f32> {
    low..=high
}

fn volume_scale() -> Scale {
    Scale {
        limits: limits(VOLUME),
        room: Room::Loud,
    }
}

/// Whole decibels, as a meter that changes all the time can be read then.
fn whole(value: f32) -> i32 {
    value.round() as i32
}

/// A menu with groups, each as far to the right as it is deep. Returns the one that was chosen.
fn group_items(
    ui: &mut Ui,
    mixer: &Mixer,
    chosen: Option<u32>,
    fits: impl Fn(&Group) -> bool,
) -> Option<u32> {
    let mut clicked = None;
    for (group, depth) in mixer.order() {
        let name = format!("{}{}", "   ".repeat(depth), group.name);
        if fits(group) && menu_item(ui, &name, "", chosen == Some(group.id), true) {
            clicked = Some(group.id);
        }
    }
    clicked
}

/// A small button with words that stays pressed.
fn toggle(ui: &mut Ui, rect: Rect, id: Id, text: &str, on: Option<Color32>) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    let (fill, color) = match on {
        Some(fill) => (fill, Color32::WHITE),
        None if response.hovered() => (HOVER, BRIGHT),
        None => (BAR, TEXT),
    };
    let line = Stroke::new(1.0, LINE);
    ui.painter().rect(rect, 3.0, fill, line, StrokeKind::Inside);
    text_in(ui, rect, Align::Center, text, font(SMALL), color);
    show_focus(ui, &response);
    response
}

const MUTED: Color32 = Color32::from_rgb(150, 66, 62);
const ALONE: Color32 = Color32::from_rgb(138, 106, 38);

impl Mixer {
    /// The effects of a strip with a switch: their names, if they are on, and what to say.
    fn switches(group: &Group) -> [(&'static str, Effect); 5] {
        let effects = &group.effects;
        [
            ("Low Cut", effects.low_cut),
            ("High Cut", effects.high_cut),
            ("Echo", effects.echo),
            ("Compressor", effects.compressor),
            ("Limiter", effects.limiter),
        ]
    }
}

impl Editor {
    pub fn mixer_act(&mut self, act: MixerAct) {
        self.commands.push(Command::Mixer(act));
    }

    /// Does something for the person, and shows them if it went wrong.
    pub fn run_mixer_act(&mut self, act: MixerAct) {
        if let Err(error) = self.mixer_act_now(act) {
            self.fail(error);
        }
    }

    fn mixer_act_now(&mut self, act: MixerAct) -> Result<(), String> {
        let document = &mut self.document;
        match act {
            MixerAct::New(inside, users) => {
                let id = Arc::make_mut(&mut document.mixer).add("New Group", inside)?;
                match users {
                    Users::Nothing => {
                        self.mixer.folded.remove(&inside);
                        self.mixer.lists = false;
                        self.mixer.renaming = Some((id, true));
                        self.show_group(id);
                    }
                    // What it is made for stays in the inspector.
                    Users::Sound(sound) => document.sound_mut(sound)?.group = Some(id),
                    Users::Objects(objects) => {
                        for index in objects {
                            let object = document.objects.get_mut(index);
                            if let Some(own) = object.and_then(|object| object.sound.as_mut()) {
                                own.group = Some(id);
                            }
                        }
                    }
                }
            }
            MixerAct::Change(new) => Arc::make_mut(&mut document.mixer).change(*new)?,
            MixerAct::Delete(id) => {
                let around = document.mixer.group(id).map(|group| group.inside);
                document.delete_group(id)?;
                if let (Some(Asset::Group(_)), Some(around)) = (self.materials.asset, around) {
                    self.materials.asset = Some(Asset::Group(around));
                }
                self.materials.check(&self.document);
            }
            MixerAct::SoloOff => {
                for group in &mut Arc::make_mut(&mut document.mixer).groups {
                    group.solo = false;
                }
            }
            MixerAct::Show(id) => {
                self.mixer.lists = false;
                self.show_group(id);
            }
        }
        Ok(())
    }

    fn show_group(&mut self, id: u32) {
        self.open_below(Below::Mixer);
        self.mixer.reveal = Some(id);
        let around: Vec<_> = (self.document.mixer.around(id).skip(1))
            .map(|group| group.id)
            .collect();
        for id in around {
            self.mixer.folded.remove(&id);
        }
        self.choose(Asset::Group(id));
    }

    fn chosen_group(&self) -> Option<u32> {
        match self.materials.asset {
            Some(Asset::Group(id)) if self.selected.is_empty() => Some(id),
            _ => None,
        }
    }

    /// The group that Delete and F2 are for while the scene plays, when nothing else can be changed. Only
    /// with the Mixer in sight, so that no key meant for the game takes a group away.
    pub fn group_in_play(&self) -> Option<u32> {
        let is_seen = self.below == Below::Mixer && !self.is_below_folded && !self.full_window;
        let is_seen = is_seen && self.play != Play::Stopped && !self.is_tab_open();
        self.chosen_group().filter(|_| is_seen)
    }

    /// The document with everything that plays, also what scripts brought in.
    fn played(&self) -> &Document {
        self.game
            .as_ref()
            .map_or(&self.document, |game| game.document())
    }

    /// How many sounds are heard in a group, and how many are silent because it is full.
    fn heard_in(&self, id: u32) -> (usize, usize) {
        let mixer = &self.document.mixer;
        let all = self.hearing.playing().iter();
        let heard = all
            .clone()
            .filter(|playing| playing.fate.is_heard() && mixer.is_in(playing.group, id));
        let full = all.filter(|playing| playing.fate == Fate::NoRoom(id));
        (heard.count(), full.count())
    }

    pub fn mixer_tab(&mut self, ui: &mut Ui) {
        // Else the panel would get as low as what is in it.
        ui.set_min_height(ui.available_height());
        if self.example.is_some() {
            return empty(ui, "An example can't be changed. Edit a copy of it.");
        }
        self.mixer_bar(ui);
        let top = ui.cursor().top();
        let line = Stroke::new(1.0, LINE);
        ui.painter().hline(ui.max_rect().x_range(), top, line);
        ui.add_space(1.0);
        if self.hearing.is_loud() {
            ui.ctx().request_repaint();
        }
        if self.mixer.lists {
            return self.heard_now(ui);
        }
        let area = ui.available_rect_before_wrap();
        let tree = area.with_max_x(area.left() + TREE);
        inside(ui, tree, |ui| self.group_tree(ui));
        let gap = Rect::from_x_y_ranges(tree.right()..=tree.right() + 3.0, area.y_range());
        ui.painter().rect_filled(gap, 0.0, GAP);
        let strips = area.with_min_x(gap.right());
        inside(ui, strips, |ui| self.strips(ui));
    }

    fn mixer_bar(&mut self, ui: &mut Ui) {
        let playing = self.hearing.playing();
        let heard = playing.iter().filter(|known| known.fate.is_heard()).count();
        let silent = playing.len() - heard;
        bar(ui, 32.0, PANEL, 8.0, |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let chosen = Some(usize::from(self.mixer.lists));
            if let Some(clicked) = choices(ui, &["Groups", "Heard Now"], chosen) {
                self.mixer.lists = clicked == 1;
            }
            if self.mixer.lists {
                for (text, number, icon, hidden) in [
                    ("Heard", heard, icons::SOUND, &mut self.mixer.hides_heard),
                    ("Silent", silent, icons::SHUT, &mut self.mixer.hides_silent),
                ] {
                    if filter(ui, icon, &format!("{text}  {number}"), !*hidden) {
                        *hidden = !*hidden;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    search(ui, &mut self.mixer.search, 200.0);
                });
                return;
            }
            let new = wide_button(ui, icons::PLUS, "New Group", false, 112.0);
            if new.on_hover_text("Added inside the chosen group").clicked() {
                let inside = self.chosen_group().unwrap_or(MASTER);
                self.mixer_act(MixerAct::New(inside, Users::Nothing));
            }
            if self.document.mixer.has_solo() {
                let (rect, _) = ui.allocate_exact_size(vec2(64.0, 24.0), Sense::hover());
                let id = ui.scope_id().with("solo off");
                let off = toggle(ui, rect, id, "Solo Off", Some(ALONE));
                if off.on_hover_text("Hear all groups again").clicked() {
                    self.mixer_act(MixerAct::SoloOff);
                }
            }
            if self.play == Play::Stopped {
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let text = soft(format!("{heard} heard, {silent} silent")).size(SMALL);
                let label = ui.add(egui::Label::new(text).sense(Sense::click()));
                if label.on_hover_text("Show which ones").clicked() {
                    self.mixer.lists = true;
                }
            });
        });
    }

    fn group_tree(&mut self, ui: &mut Ui) {
        let mixer = self.document.mixer.clone();
        let users = self.document.group_users();
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical()
            .id_salt("groups")
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.add_space(3.0);
                for (group, depth) in self.seen_groups(&mixer) {
                    let number = users.get(&group.id).copied().unwrap_or(0);
                    self.tree_row(ui, &mixer, group, depth, number);
                }
            });
    }

    /// All groups that aren't inside of a folded one.
    fn seen_groups<'a>(&self, mixer: &'a Mixer) -> Vec<(&'a Group, usize)> {
        let folded = &self.mixer.folded;
        let mut all = mixer.order();
        all.retain(|(group, _)| {
            let mut around = mixer.around(group.id).skip(1);
            !around.any(|group| folded.contains(&group.id))
        });
        all
    }

    fn tree_row(&mut self, ui: &mut Ui, mixer: &Mixer, group: &Group, depth: usize, users: usize) {
        let id = group.id;
        let indent = 12.0 * depth as f32;
        if let Some((_, starts)) = self.mixer.renaming.filter(|(known, _)| *known == id) {
            let size = vec2(ui.available_width(), 22.0);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let place = rect.with_min_x(rect.left() + 28.0 + indent);
            let field = Id::unique(("group in the mixer", id));
            self.mixer.renaming = Some((id, false));
            let name = inside(ui, place, |ui| text_field(ui, field, &group.name, starts));
            let goes_on = starts || ui.memory(|memory| memory.has_focus(field));
            if !goes_on {
                self.mixer.renaming = None;
            }
            if let Some(name) = name {
                self.mixer_act(MixerAct::Change(Box::new(Group {
                    name,
                    ..group.clone()
                })));
            }
            return;
        }
        let number = users.to_string();
        let row = Row {
            icon: Some(icons::GROUP),
            text: &group.name,
            right: &number,
            selected: self.chosen_group() == Some(id),
            dim: mixer.is_quiet(id),
            indent: 12.0 + indent,
        };
        let response = row.show(ui, 22.0, 10.0).interact(Sense::drag());
        if mixer.inside(id).next().is_some() {
            let middle = pos2(
                response.rect.left() + 12.0 + indent,
                response.rect.center().y,
            );
            let square = Rect::from_center_size(middle, vec2(16.0, 22.0));
            let fold = ui.interact(square, response.id.with("fold"), Sense::click());
            let is_folded = self.mixer.folded.contains(&id);
            let icon = if is_folded {
                icons::CLOSED
            } else {
                icons::DOWN
            };
            let color = if fold.hovered() { BRIGHT } else { SOFT };
            let square = Rect::from_center_size(middle, Vec2::splat(12.0));
            icon.paint(ui.painter(), square, color);
            if fold.clicked() {
                if !self.mixer.folded.remove(&id) {
                    self.mixer.folded.insert(id);
                }
                return;
            }
        }
        if self.mixer.reveal == Some(id) {
            response.scroll_to_me(None);
        }
        self.group_clicks(&response, group);
        if id != MASTER {
            response.dnd_set_drag_payload(DraggedGroup(id));
            if response.dragged()
                && let Some(point) = ui.ctx().pointer_latest_pos()
            {
                let layer = egui::LayerId::new(egui::Order::Tooltip, response.id);
                let square = Rect::from_center_size(point, Vec2::splat(20.0));
                icons::GROUP.paint(&ui.ctx().layer_painter(layer), square, Color32::WHITE);
            }
        }
        if let Some(dragged) = response.dnd_hover_payload::<DraggedGroup>()
            && !mixer.is_in(id, dragged.0)
        {
            let line = Stroke::new(1.0, FOCUS);
            let rect = response.rect;
            ui.painter()
                .rect_stroke(rect, 3.0, line, StrokeKind::Inside);
            if let Some(dropped) = response.dnd_release_payload::<DraggedGroup>()
                && let Some(moved) = mixer.group(dropped.0)
                && moved.inside != id
            {
                self.mixer.folded.remove(&id);
                self.mixer_act(MixerAct::Change(Box::new(Group {
                    inside: id,
                    ..moved.clone()
                })));
            }
        }
        response.on_hover_text(format!("{} use it", count(users, "sound")));
    }

    /// What clicks on the name of a group do.
    fn group_clicks(&mut self, response: &Response, group: &Group) {
        let id = group.id;
        if response.clicked() || response.secondary_clicked() {
            self.choose(Asset::Group(id));
        }
        if response.double_clicked() && id != MASTER {
            self.mixer.renaming = Some((id, true));
        }
        response.context_menu(|ui| {
            let new = Command::Mixer(MixerAct::New(id, Users::Nothing));
            self.item(ui, "New Group Inside", "", true, new);
            if menu_item(ui, "Rename", "F2", false, id != MASTER) {
                self.mixer.renaming = Some((id, true));
            }
            menu_line(ui);
            let change = |group: Group| Command::Mixer(MixerAct::Change(Box::new(group)));
            if menu_item(ui, "Mute", "", group.muted, true) {
                let muted = !group.muted;
                self.commands.push(change(Group {
                    muted,
                    ..group.clone()
                }));
            }
            if menu_item(ui, "Solo", "", group.solo, id != MASTER) {
                let solo = !group.solo;
                self.commands.push(change(Group {
                    solo,
                    ..group.clone()
                }));
            }
            menu_line(ui);
            let delete = Command::Mixer(MixerAct::Delete(id));
            self.item(ui, "Delete", "Delete", id != MASTER, delete);
        });
    }

    fn strips(&mut self, ui: &mut Ui) {
        let mixer = self.document.mixer.clone();
        let passed = ui.input(|input| input.stable_dt).min(0.1);
        ScrollArea::horizontal()
            .id_salt("strips")
            .auto_shrink(false)
            .show(ui, |ui| {
                let height = ui.available_height() - 12.0;
                let size = |width: f32| vec2(width, height.max(60.0));
                ui.add_space(6.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(6.0);
                    ui.spacing_mut().item_spacing.x = 5.0;
                    for (group, depth) in self.seen_groups(&mixer) {
                        let (rect, _) = ui.allocate_exact_size(size(STRIP_WIDTH), Sense::hover());
                        if self.mixer.reveal == Some(group.id) {
                            ui.scroll_to_rect(rect, None);
                        }
                        // Those that aren't in sight take no time.
                        if ui.is_rect_visible(rect) {
                            self.strip(ui, &mixer, group, depth, rect, passed);
                        }
                    }
                    let (rect, _) = ui.allocate_exact_size(size(28.0), Sense::hover());
                    let add = ui.interact(rect, ui.scope_id().with("add"), Sense::click());
                    let color = if add.hovered() { BRIGHT } else { SOFT };
                    let corners = [
                        rect.left_top(),
                        rect.right_top(),
                        rect.right_bottom(),
                        rect.left_bottom(),
                        rect.left_top(),
                    ];
                    let line = Stroke::new(1.0, EDGE);
                    let dashes = egui::Shape::dashed_line(&corners, line, 3.0, 3.0);
                    ui.painter().extend(dashes);
                    let square = Rect::from_center_size(rect.center(), Vec2::splat(14.0));
                    icons::PLUS.paint(ui.painter(), square, color);
                    show_focus(ui, &add);
                    if add.on_hover_text("New group").clicked() {
                        self.mixer_act(MixerAct::New(MASTER, Users::Nothing));
                    }
                });
            });
        self.mixer.reveal = None;
    }

    fn strip(
        &mut self,
        ui: &mut Ui,
        mixer: &Mixer,
        group: &Group,
        depth: usize,
        rect: Rect,
        passed: f32,
    ) {
        let id = group.id;
        let salt = ui.scope_id().with(("strip", id));
        let is_chosen = self.chosen_group() == Some(id);
        let is_quiet = mixer.is_quiet(id);
        let edge = Stroke::new(1.0, if is_chosen { FOCUS } else { LINE });
        ui.painter().rect_filled(rect, 3.0, BACK);
        let head = rect.with_max_y(rect.top() + 22.0);
        let corners = CornerRadius {
            nw: 3,
            ne: 3,
            ..CornerRadius::ZERO
        };
        let fill = if is_chosen { SELECTED } else { BAR };
        ui.painter().rect_filled(head, corners, fill);
        let square =
            Rect::from_center_size(head.left_center() + vec2(14.0, 0.0), Vec2::splat(14.0));
        let (small, color) = match (is_chosen, is_quiet) {
            (true, false) => (ON_SELECTED, Color32::WHITE),
            (true, true) => (ON_SELECTED, ON_SELECTED),
            (false, true) => (DIM, DIM),
            (false, false) => (SOFT, TEXT),
        };
        icons::GROUP.paint(ui.painter(), square, small);
        let place = Rect::from_x_y_ranges(head.left() + 26.0..=head.right() - 6.0, head.y_range());
        text_in(ui, place, Align::Min, &group.name, font(NORMAL), color);
        let name = ui.interact(head, salt.with("name"), Sense::click());
        self.group_clicks(&name, group);
        if depth > 1
            && let Some(around) = mixer.group(group.inside)
        {
            name.on_hover_text(format!("Inside {}", around.name));
        }

        let mut new = group.clone();
        let whole = rect.shrink2(vec2(6.0, 7.0)).with_min_y(head.bottom() + 7.0);
        let is_tall = rect.height() >= TALL;
        let end = if is_tall { EFFECTS } else { 0.0 };
        let low = whole.with_max_y(whole.bottom() - end);
        let meter = Rect::from_x_y_ranges(low.left() + 25.0..=low.left() + 55.0, low.y_range());
        self.volume_bar(ui, &mut new, meter, salt.with("volume"), passed);
        let side = Rect::from_x_y_ranges(meter.right() + 6.0..=low.right(), low.y_range());
        let row = |top: f32, height: f32| {
            Rect::from_min_size(
                pos2(side.left(), side.top() + top),
                vec2(side.width(), height),
            )
        };
        inside(ui, row(0.0, 22.0), |ui| {
            let field = DragValue::new(&mut new.volume)
                .range(limits(VOLUME))
                .speed(0.2)
                .custom_formatter(|value, _| decibels_text(value as f32))
                .custom_parser(|text| {
                    let text = text
                        .to_lowercase()
                        .replace(',', ".")
                        .replace('\u{2212}', "-");
                    text.trim().trim_end_matches("db").trim().parse().ok()
                });
            number_field(ui, None, side.width(), field);
        });
        let on = group.muted.then_some(MUTED);
        let mute = toggle(ui, row(25.0, 19.0), salt.with("mute"), "Mute", on);
        if mute.clicked() {
            new.muted = !group.muted;
        }
        if id != MASTER && side.height() >= 66.0 {
            let on = group.solo.then_some(ALONE);
            let solo = toggle(ui, row(47.0, 19.0), salt.with("solo"), "Solo", on);
            if solo
                .on_hover_text("Only groups with Solo are heard")
                .clicked()
            {
                new.solo = !group.solo;
            }
        }
        if is_tall {
            let area = whole.with_min_y(low.bottom() + 7.0);
            self.strip_effects(ui, mixer, &mut new, area, salt);
        } else if side.height() >= 88.0 {
            self.strip_note(ui, mixer, group, row(69.0, 19.0), salt);
        }
        ui.painter()
            .rect_stroke(rect, 3.0, edge, StrokeKind::Inside);
        if new != *group {
            self.mixer_act(MixerAct::Change(new.into()));
        }
    }

    /// How many effects a group has, or how much quieter it is to make way.
    fn strip_note(&self, ui: &mut Ui, mixer: &Mixer, group: &Group, rect: Rect, salt: Id) {
        let way = self.hearing.meter(group.id).way;
        let note = ui.interact(rect, salt.with("note"), Sense::hover());
        let other = group.make_way.group.and_then(|id| mixer.group(id));
        if let Some(other) = other.filter(|_| way > 0.5) {
            let square =
                Rect::from_center_size(rect.left_center() + vec2(6.0, 0.0), Vec2::splat(12.0));
            icons::LOWER.paint(ui.painter(), square, METER);
            let place = rect.with_min_x(rect.left() + 15.0);
            let text = format!("{} dB", whole(way));
            text_in(ui, place, Align::Min, &text, font(SMALL), METER);
            let name = &other.name;
            note.on_hover_text(format!("Quieter now, because {name} is heard"));
            return;
        }
        let number = group.effects.count() + usize::from(other.is_some());
        if number > 0 {
            let text = count(number, "effect");
            text_in(ui, rect, Align::Min, &text, font(SMALL), SOFT);
            note.on_hover_text("In the Inspector, or make this panel taller");
        }
    }

    /// Switches for the effects, where there is room for them.
    fn strip_effects(&self, ui: &mut Ui, mixer: &Mixer, group: &mut Group, area: Rect, salt: Id) {
        let meter = self.hearing.meter(group.id);
        let mut top = area.top();
        let mut next = || {
            let row = Rect::from_min_size(pos2(area.left(), top), vec2(area.width(), 19.0));
            top += 21.0;
            row
        };
        for (index, (name, effect)) in Mixer::switches(group).into_iter().enumerate() {
            // Others rarely need a limiter, so it is only in the inspector. The echo goes through the
            // Master itself.
            let is_master = group.id == MASTER;
            if name == "Limiter" && !is_master || name == "Echo" && is_master {
                continue;
            }
            let row = next();
            let on = effect.on.then_some(SELECTED);
            let button = toggle(ui, row, salt.with(name), "", on);
            let (value, about) = match name {
                "Low Cut" => (hertz_text(effect.at), "Takes away deep tones below this"),
                "High Cut" => (hertz_text(effect.at), "Takes away high tones above this"),
                "Echo" => (
                    format!("{} %", whole(effect.at * 100.0)),
                    "How much goes to the echo of the place",
                ),
                "Compressor" => (
                    decibels_text(effect.at),
                    "What is louder than this is held back",
                ),
                _ => (decibels_text(effect.at), "Nothing gets louder than this"),
            };
            let place = row.shrink2(vec2(6.0, 0.0));
            let (color, small) = match effect.on {
                true => (Color32::WHITE, ON_SELECTED),
                false => (TEXT, DIM),
            };
            text_in(ui, place, Align::Min, name, font(SMALL), color);
            let value = if effect.on { value } else { String::new() };
            text_in(ui, place, Align::Max, &value, font(11.0), small);
            let about = match meter.held > 0.5 && index >= 3 && effect.on {
                true => format!("{about}. Now {} dB", whole(meter.held)),
                false => about.into(),
            };
            if button.on_hover_text(about).clicked() {
                let effects = &mut group.effects;
                let all = [
                    &mut effects.low_cut,
                    &mut effects.high_cut,
                    &mut effects.echo,
                    &mut effects.compressor,
                    &mut effects.limiter,
                ];
                for (place, known) in all.into_iter().enumerate() {
                    known.on ^= place == index;
                }
            }
        }
        let other = group.make_way.group.and_then(|id| mixer.group(id));
        if let Some(other) = other {
            let row = next().shrink2(vec2(6.0, 0.0));
            let text = format!("Makes way for {}", other.name);
            let (text, color) = match meter.way > 0.5 {
                true => (
                    format!("{} dB for {}", -whole(meter.way), other.name),
                    METER,
                ),
                false => (text, SOFT),
            };
            text_in(ui, row, Align::Min, &text, font(SMALL), color);
        }
    }

    /// The volume of a group as an upright bar, with how loud it is in it.
    fn volume_bar(&mut self, ui: &mut Ui, group: &mut Group, rect: Rect, id: Id, passed: f32) {
        let scale = volume_scale();
        let meter = self.hearing.meter(group.id);
        let response = ui.interact(rect, id, Sense::click_and_drag());
        let small = ui.input(|input| input.modifiers.shift);
        let dragging = id.with("dragging");
        if response.dragged() {
            let known = ui.data(|data| data.get_temp::<f32>(dragging));
            let known = known.filter(|_| !response.drag_started());
            let known = known.unwrap_or_else(|| scale.place(group.volume));
            let step = -response.drag_delta().y / rect.height() * if small { 0.1 } else { 1.0 };
            let place = (known + step).clamp(0.0, 1.0);
            ui.data_mut(|data| data.insert_temp(dragging, place));
            if step != 0.0 {
                let is_near = !small && (scale.place(0.0) - place).abs() < 1.0 / 60.0;
                group.volume = match is_near {
                    true => 0.0,
                    false => scale.value(place, if small { 4 } else { 3 }),
                };
            }
        }
        if response.clicked() {
            response.request_focus();
        }
        if response.double_clicked() {
            group.volume = 0.0;
        }
        if response.has_focus() {
            let filter = egui::EventFilter {
                vertical_arrows: true,
                ..Default::default()
            };
            ui.memory_mut(|memory| memory.set_focus_lock_filter(id, filter));
            let presses = |key| ui.input(|input| input.num_presses(key)) as f32;
            let steps = presses(Key::ArrowUp) - presses(Key::ArrowDown);
            if steps != 0.0 {
                let step = steps * if small { 0.1 } else { 1.0 };
                group.volume = (group.volume + step).clamp(VOLUME[0], VOLUME[1]);
            }
        }
        let held = response.is_pointer_button_down_on() || response.dragged();
        let painter = ui.painter_at(rect.expand(1.0));
        let edge = if held || response.has_focus() {
            FOCUS
        } else {
            LINE
        };
        painter.rect_filled(rect, 3.0, FIELD);
        let inner = rect.shrink(1.0);
        let height = |value: f32| inner.bottom() - scale.place(value) * inner.height();
        let filled = |value: f32| inner.with_min_y(height(value));
        let now = match group.volume <= VOLUME[0] {
            true => VOLUME[0],
            false => group.volume - meter.way - meter.held,
        };
        painter.rect_filled(filled(group.volume), 2.0, WOULD_BE);
        let color = match (held, response.hovered()) {
            (true, _) => BAR_HELD,
            (_, true) => BAR_LIT,
            _ => BAR_FILL,
        };
        painter.rect_filled(filled(now), 2.0, color);
        painter.hline(inner.x_range(), height(0.0), Stroke::new(1.0, EDGE));
        for (value, from) in [(meter.left, 6.0), (meter.right, 15.5)] {
            let wide = inner.left() + from..=inner.left() + from + 7.5;
            let lit = Rect::from_x_y_ranges(wide, height(value)..=inner.bottom());
            if lit.height() > 0.5 {
                painter.rect_filled(lit, 1.0, METER);
            }
        }
        let loud = meter.left.max(meter.right);
        let peak = self.mixer.peaks.entry(group.id).or_insert((-90.0, 0.0));
        peak.1 += passed;
        if loud >= peak.0 {
            *peak = (loud, 0.0);
        } else if peak.1 > STAYS {
            peak.0 = loud.max(peak.0 - FALLS * passed);
        }
        if peak.0 > -55.0 {
            let wide = inner.left() + 5.0..=inner.right() - 5.0;
            painter.hline(wide, height(peak.0), Stroke::new(1.2, BRIGHT));
        }
        painter.rect_stroke(rect, 3.0, Stroke::new(1.0, edge), StrokeKind::Inside);
        for value in [0.0, -12.0, -24.0, -48.0] {
            let y = height(value).clamp(rect.top() + 5.0, rect.bottom() - 5.0);
            let place =
                Rect::from_x_y_ranges(rect.left() - 25.0..=rect.left() - 4.0, y - 6.0..=y + 6.0);
            let text = short_number(f64::from(value));
            text_in(ui, place, Align::Max, &text, font(11.0), SOFT);
        }
        let enabled = ui.is_enabled();
        let value = f64::from(group.volume);
        response.widget_info(|| egui::WidgetInfo::slider(enabled, value, &group.name));
        let hint = "Drag for the volume, Shift for small steps. Double click for 0 dB";
        let response = response.on_hover_cursor(CursorIcon::ResizeVertical);
        if !held {
            response.on_hover_text(hint);
        }
    }

    /// The sounds that play, and why some of them aren't heard.
    fn heard_lines(&self) -> Vec<Line> {
        let (mixer, document) = (&self.document.mixer, self.played());
        let group = |id: u32| mixer.group(id).map_or("", |group| &group.name).to_string();
        let lines = self.hearing.playing().iter().map(|playing| {
            let now = match playing.fate {
                Fate::Heard => "Heard".into(),
                Fate::Behind => "Heard, duller behind a wall".into(),
                Fate::TooFar => "Too far".into(),
                Fate::Muted(id) if id == playing.group => "Muted".into(),
                Fate::Muted(id) => format!("Muted by {}", group(id)),
                Fate::NotInSolo => "Not in solo".into(),
                Fate::NoRoom(id) => format!("No room in {}", group(id)),
            };
            let object = match playing.at {
                At::Object(index) => document.objects.get(index).map(|object| &object.name),
                _ => None,
            };
            let sound = document.sound(playing.sound).map(|sound| &sound.name);
            Line {
                playing: *playing,
                sound: sound.cloned().unwrap_or_default(),
                object: object.cloned().unwrap_or_default(),
                group: group(playing.group),
                loud: self.hearing.loud(playing),
                now,
            }
        });
        lines.collect()
    }

    fn heard_now(&mut self, ui: &mut Ui) {
        let width = ui.available_width() - 20.0;
        let (head, _) = ui.allocate_exact_size(vec2(width + 20.0, 20.0), Sense::hover());
        let places = || {
            let mut left = head.left() + 10.0;
            COLUMNS.map(|(_, _, part)| {
                let from = left;
                left += part * width;
                from..=left - 8.0
            })
        };
        for ((name, column, _), wide) in COLUMNS.into_iter().zip(places()) {
            let place = Rect::from_x_y_ranges(wide, head.y_range());
            let id = ui.scope_id().with(("sort", name));
            let response = ui.interact(place, id, Sense::click());
            let sorted = self.mixer.sort.filter(|(known, _)| *known == column);
            let color = if sorted.is_some() || response.hovered() {
                BRIGHT
            } else {
                SOFT
            };
            text_in(ui, place, Align::Min, name, font(SMALL), color);
            if let Some((_, back)) = sorted {
                let text = ui.painter().layout_no_wrap(name.into(), font(SMALL), color);
                let middle = place.left_center() + vec2(text.size().x + 9.0, 0.0);
                let icon = if back { icons::UP } else { icons::DOWN };
                let square = Rect::from_center_size(middle, Vec2::splat(10.0));
                icon.paint(ui.painter(), square, color);
            }
            if response.clicked() {
                self.mixer.sort = match sorted {
                    None => Some((column, false)),
                    Some((_, false)) => Some((column, true)),
                    Some(_) => None,
                };
            }
        }
        let line = Stroke::new(1.0, LINE);
        ui.painter().hline(head.x_range(), head.bottom(), line);
        let mut lines = self.heard_lines();
        if lines.is_empty() {
            let text = match self.play {
                Play::Stopped => {
                    "Press Play or preview an animation to see what is heard, and why the rest is silent."
                }
                _ => "Nothing plays now.",
            };
            return empty(ui, text);
        }
        let words = self.mixer.search.to_lowercase();
        lines.retain(|line| {
            let hides = match line.playing.fate.is_heard() {
                true => self.mixer.hides_heard,
                false => self.mixer.hides_silent,
            };
            let all = [&line.sound, &line.object, &line.group, &line.now];
            !hides && all.iter().any(|text| text.to_lowercase().contains(&words))
        });
        if lines.is_empty() {
            return empty(ui, "Nothing fits.");
        }
        sort_lines(&mut lines, self.mixer.sort);
        let chosen = self.selected.last().copied();
        let rows = lines.len();
        ScrollArea::vertical()
            .id_salt("heard now")
            .auto_shrink(false)
            .show_rows(ui, 22.0, rows, |ui, range| {
                for line in &lines[range] {
                    let object = match line.playing.at {
                        At::Object(index) => Some(index),
                        _ => None,
                    };
                    // Scripts bring in objects that the scene doesn't have afterwards.
                    let object = object.filter(|index| *index < self.document.objects.len());
                    let is_chosen = object.is_some() && object == chosen;
                    if heard_row(ui, line, is_chosen, &places()).clicked() {
                        match object {
                            Some(index) => self.commands.push(Command::Select(Some(index))),
                            None => self.choose(Asset::Sound(line.playing.sound)),
                        }
                    }
                }
            });
    }

    /// Lets a sound or an object choose its group. Returns the one that it has then.
    pub fn group_row(&mut self, ui: &mut Ui, names: f32, row: GroupRow) -> Option<u32> {
        let mixer = self.document.mixer.clone();
        let mut own = row.own;
        let other = row.other.map_or(MASTER, |(_, group)| mixer.known(group));
        let now = own.map_or(other, |id| mixer.known(Some(id)));
        let name = mixer.group(now).map_or("", |group| &group.name);
        let text = match (own, row.other) {
            (None, Some((words, _))) => format!("{words}: {name}"),
            _ => name.to_string(),
        };
        let reset = wide_property(ui, "Group", names, own.is_some(), |ui| {
            // Its name is cut off before the button beside it is.
            let room = (ui.available_width() - 31.0).max(40.0);
            let width = drop_button_width(ui, &text).min(room);
            let button = drop_button_with(ui, None, &text, width);
            let button = button.on_hover_text("The group of the Mixer that it belongs to");
            Popup::menu(&button).show(|ui| {
                tall_menu(ui, |ui| {
                    if let Some((words, _)) = row.other {
                        let text = format!(
                            "{words}: {}",
                            mixer.group(other).map_or("", |group| &group.name)
                        );
                        if menu_item(ui, &text, "", own.is_none(), true) {
                            own = None;
                        }
                        menu_line(ui);
                    }
                    let chosen = match row.other {
                        Some(_) => own,
                        None => Some(now),
                    };
                    if let Some(id) = group_items(ui, &mixer, chosen, |_| true) {
                        // Without another one, everything is in the Master anyway.
                        own = Some(id).filter(|id| row.other.is_some() || *id != MASTER);
                    }
                    menu_line(ui);
                    let new = Command::Mixer(MixerAct::New(MASTER, row.users.clone()));
                    self.item(ui, "New Group…", "", true, new);
                });
            });
            let show = icon_button(ui, icons::GROUP, "Show it in the Mixer", Look::Plain, true);
            if show.clicked() {
                self.mixer_act(MixerAct::Show(now));
            }
        });
        own.filter(|_| !reset)
    }

    /// A group that was chosen in the Mixer.
    pub fn group_inspector(&mut self, ui: &mut Ui, id: u32, rename: bool) {
        let mixer = self.document.mixer.clone();
        let Some(known) = mixer.group(id) else {
            return;
        };
        let mut new = known.clone();
        let field = Id::unique(("group name", id));
        ui.add_enabled_ui(id != MASTER, |ui| {
            if let Some(name) = asset_name(ui, icons::GROUP, &known.name, "Group", field, rename) {
                new.name = name;
            }
        });
        let usual = Group::default();
        let plays = self.play != Play::Stopped;
        let meter = self.hearing.meter(id);
        if self.hearing.is_loud() {
            ui.ctx().request_repaint();
        }
        section(ui, "Group", |ui| {
            let hint = "0 dB leaves it as it is. 6 dB less is about half as strong";
            let bar = Bar {
                name: "Volume",
                usual: Some(0.0),
                unit: " dB",
                hint,
                words: &decibels_text,
            };
            bar.show(ui, &mut new.volume, volume_scale());
            if id != MASTER {
                wide_property(ui, "Inside", NAMES, false, |ui| {
                    let name = mixer.group(known.inside).map_or("", |group| &group.name);
                    let hint = "Its volume and effects count for this group too";
                    let button = drop_button(ui, name).on_hover_text(hint);
                    Popup::menu(&button).show(|ui| {
                        let fits = |other: &Group| !mixer.is_in(other.id, id);
                        if let Some(other) = group_items(ui, &mixer, Some(known.inside), fits) {
                            new.inside = other;
                        }
                    });
                });
            }
            wide_property(ui, "Mute", NAMES, false, |ui| {
                check(ui, &mut new.muted, "");
            });
            if id != MASTER {
                wide_property(ui, "Solo", NAMES, false, |ui| {
                    let hint = "Only groups with Solo are heard";
                    check(ui, &mut new.solo, "").on_hover_text(hint);
                });
            }
        });
        let (heard, full) = self.heard_in(id);
        let summary = match (plays, full) {
            (false, _) => String::new(),
            (true, 0) => format!("{heard} of {} now", known.at_once),
            (true, full) => format!("{heard} of {} now, {full} silent", known.at_once),
        };
        live_section("Limit", &summary).show(ui, |ui| {
            let mut number = new.at_once as f32;
            let hint =
                "So many of its sounds play at the same time, with those of the groups inside";
            let most = if id == MASTER { AT_ONCE[1] } else { 64 }.max(known.at_once);
            let scale = Scale {
                limits: AT_ONCE[0] as f32..=most as f32,
                room: Room::Fine,
            };
            let bar = Bar {
                name: "At Once",
                // Older projects have another one for the Master than new ones.
                usual: (id != MASTER).then_some(usual.at_once as f32),
                unit: "",
                hint,
                words: &|value| count(value.round() as usize, "sound"),
            };
            bar.show(ui, &mut number, scale);
            new.at_once = number.round() as u32;
            let reset = wide_property(
                ui,
                "When Full",
                NAMES,
                new.when_full != usual.when_full,
                |ui| {
                    let all = WhenFull::ALL;
                    let name = all.iter().find(|(_, rule)| *rule == new.when_full);
                    let hint = "Which one gives way when there are more";
                    let button = drop_button(ui, name.map_or("", |(name, _)| name));
                    Popup::menu(&button.on_hover_text(hint)).show(|ui| {
                        for (name, rule) in all {
                            if menu_item(ui, name, "", rule == new.when_full, true) {
                                new.when_full = rule;
                            }
                        }
                    });
                },
            );
            if reset {
                new.when_full = usual.when_full;
            }
        });
        if id != MASTER {
            let summary = match meter.way > 0.5 {
                true => format!("{} dB now", short_number(f64::from(-whole(meter.way)))),
                false => String::new(),
            };
            live_section("Make Way", &summary).show(ui, |ui| make_way_rows(ui, &mixer, &mut new));
        }
        let summary = match meter.held > 0.5 {
            true => format!("Held back {} dB", whole(meter.held)),
            false => String::new(),
        };
        live_section("Effects", &summary).show(ui, |ui| effect_rows(ui, &mut new));
        if new != *known {
            self.mixer_act(MixerAct::Change(new.into()));
        }
    }
}

/// A group that is dragged into another one.
#[derive(Clone, Copy)]
struct DraggedGroup(u32);

/// A section that always says at its right what happens now.
fn live_section<'a>(name: &'a str, summary: &'a str) -> Section<'a> {
    Section {
        summary,
        always: true,
        ..Section::new(name)
    }
}

/// A row with a bar that says its value in its own words.
struct Bar<'a> {
    name: &'a str,
    usual: Option<f32>,
    unit: &'a str,
    hint: &'a str,
    words: &'a dyn Fn(f32) -> String,
}

impl Bar<'_> {
    fn show(&self, ui: &mut Ui, value: &mut f32, scale: Scale) {
        let changed = self.usual.is_some_and(|usual| *value != usual);
        let reset = wide_property(ui, self.name, NAMES, changed, |ui| {
            value_bar_as(ui, value, scale, self.unit, self.usual, self.words)
                .on_hover_text(self.hint);
        });
        if let (true, Some(usual)) = (reset, self.usual) {
            *value = usual;
        }
    }
}

fn make_way_rows(ui: &mut Ui, mixer: &Mixer, new: &mut Group) {
    if !is_searching(ui) {
        ui.label(soft("Gets quieter while another group is heard."))
            .on_hover_text("Other programs call this ducking");
    }
    let (id, way) = (new.id, &mut new.make_way);
    wide_property(ui, "For", NAMES, false, |ui| {
        let known = way.group.and_then(|id| mixer.group(id));
        let button = drop_button(ui, known.map_or("None", |group| &group.name));
        Popup::menu(&button).show(|ui| {
            if menu_item(ui, "None", "", way.group.is_none(), true) {
                way.group = None;
            }
            let fits = |other: &Group| mixer.can_make_way(id, other.id);
            if let Some(other) = group_items(ui, mixer, way.group, fits) {
                way.group = Some(other);
            }
        });
    });
    let usual = Group::default().make_way;
    let words = |value| decibels_text(value);
    let seconds = |value| format!("{} s", short_number(f64::from(value)));
    ui.add_enabled_ui(way.group.is_some(), |ui| {
        let bar = Bar {
            name: "Quieter By",
            usual: Some(usual.by),
            unit: " dB",
            hint: "9 dB less is about half as loud",
            words: &words,
        };
        let even = Scale {
            limits: limits(QUIETER),
            room: Room::Even,
        };
        bar.show(ui, &mut way.by, even);
        let times = [
            ("Goes Down", &mut way.down, usual.down, GOES_DOWN, "quiet"),
            (
                "Comes Back",
                &mut way.back,
                usual.back,
                COMES_BACK,
                "loud again",
            ),
        ];
        for (name, value, usual, range, what) in times {
            let bar = Bar {
                name,
                usual: Some(usual),
                unit: " s",
                hint: &format!("How long it takes to get {what}"),
                words: &seconds,
            };
            let fine = Scale {
                limits: limits(range),
                room: Room::Fine,
            };
            bar.show(ui, value, fine);
        }
    });
}

fn effect_rows(ui: &mut Ui, new: &mut Group) {
    let usual = Group::default().effects;
    let id = new.id;
    let effects = &mut new.effects;
    let above = |value| format!("Above {}", short_number(f64::from(value))) + " dB";
    let up_to = |value| format!("Up to {}", short_number(f64::from(value))) + " dB";
    let percent = |value: f32| format!("{} %", whole(value * 100.0));
    type Words<'a> = &'a dyn Fn(f32) -> String;
    let mut row = |name: &str,
                   effect: &mut Effect,
                   usual: Effect,
                   range: [f32; 2],
                   room: Room,
                   words: Words,
                   hint: &str| {
        let changed = effect.at != usual.at;
        let reset = wide_property(ui, name, NAMES, changed, |ui| {
            check(ui, &mut effect.on, "").on_hover_text(hint);
            ui.add_enabled_ui(effect.on, |ui| {
                let scale = Scale {
                    limits: limits(range),
                    room,
                };
                let unit = if range == TONES { " Hz" } else { " dB" };
                value_bar_as(ui, &mut effect.at, scale, unit, Some(usual.at), words)
                    .on_hover_text(hint);
            });
        });
        if reset {
            effect.at = usual.at;
        }
    };
    let (even, fine) = (Room::Even, Room::Fine);
    let hint = "Takes away deep tones below this, such as rumble";
    let tone: Words = &hertz_text;
    row(
        "Low Cut",
        &mut effects.low_cut,
        usual.low_cut,
        TONES,
        fine,
        tone,
        hint,
    );
    let hint = "Takes away high tones above this, so that it is duller";
    row(
        "High Cut",
        &mut effects.high_cut,
        usual.high_cut,
        TONES,
        fine,
        tone,
        hint,
    );
    let hint = "How much goes to the echo of the place. A Post Process Volume has that echo";
    if id != MASTER {
        row(
            "Echo",
            &mut effects.echo,
            usual.echo,
            PART,
            even,
            &percent,
            hint,
        );
    }
    let hint = "Evens it out: what is louder than this is held back";
    let held = &mut effects.compressor;
    row(
        "Compressor",
        held,
        usual.compressor,
        COMPRESSES,
        even,
        &above,
        hint,
    );
    let hint = "Nothing gets louder than this, so that it never crackles";
    let limit = Effect {
        on: id == MASTER,
        ..usual.limiter
    };
    row(
        "Limiter",
        &mut effects.limiter,
        limit,
        LIMITS,
        even,
        &up_to,
        hint,
    );
    if effects.compressor.on {
        let bar = Bar {
            name: "Strength",
            usual: Some(usual.strength),
            unit: "",
            hint: "4 to 1: of 4 dB too much, 1 is left",
            words: &|value| format!("{} to 1", short_number(f64::from(value))),
        };
        let fine = Scale {
            limits: limits(STRENGTH),
            room: Room::Fine,
        };
        bar.show(ui, &mut effects.strength, fine);
    }
}

/// A button that says how many there are, and shows or hides them.
fn filter(ui: &mut Ui, icon: icons::Icon, text: &str, on: bool) -> bool {
    let galley = ui.painter().layout_no_wrap(text.into(), font(13.0), TEXT);
    let size = vec2(galley.size().x + 36.0, 24.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = match on {
        true => BAR,
        false if response.hovered() => HOVER,
        false => Color32::TRANSPARENT,
    };
    let color = if on { TEXT } else { SOFT };
    ui.painter().rect_filled(rect, 3.0, fill);
    let middle = rect.left_center() + vec2(15.0, 0.0);
    let square = Rect::from_center_size(middle, Vec2::splat(14.0));
    icon.paint(ui.painter(), square, color);
    let place = rect.with_min_x(rect.left() + 28.0);
    text_in(ui, place, Align::Min, text, font(13.0), color);
    show_focus(ui, &response);
    response.clicked()
}

fn sort_lines(lines: &mut [Line], sort: Option<(Column, bool)>) {
    let Some((column, back)) = sort else {
        // Those that are heard first, each in the order in which they started.
        lines.sort_by_key(|line| (!line.playing.fate.is_heard(), line.playing.number));
        return;
    };
    // In steps, so that lines don't change places all the time.
    let loud = |line: &Line| -(line.loud.max(VOLUME[0]) / 4.0).round();
    let far = |line: &Line| line.playing.distance.unwrap_or(0.0);
    lines.sort_by(|a, b| {
        let order = match column {
            Column::Sound => a.sound.cmp(&b.sound),
            Column::Object => a.object.cmp(&b.object),
            Column::Group => a.group.cmp(&b.group),
            Column::Loudness => loud(a).total_cmp(&loud(b)),
            Column::Distance => far(a).total_cmp(&far(b)),
            Column::Now => a.now.cmp(&b.now),
        };
        let order = if back { order.reverse() } else { order };
        order.then(a.playing.number.cmp(&b.playing.number))
    });
}

fn heard_row(
    ui: &mut Ui,
    line: &Line,
    is_chosen: bool,
    places: &[std::ops::RangeInclusive<f32>; 6],
) -> Response {
    let size = vec2(ui.available_width(), 22.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let is_heard = line.playing.fate.is_heard();
    let (fill, color) = match (is_chosen, is_heard) {
        (true, _) => (SELECTED, Color32::WHITE),
        (_, true) => (Color32::TRANSPARENT, TEXT),
        (_, false) => (Color32::TRANSPARENT, DIM),
    };
    let fill = if response.hovered() && !is_chosen {
        HOVER
    } else {
        fill
    };
    ui.painter().rect_filled(rect, 0.0, fill);
    let place = |index: usize| Rect::from_x_y_ranges(places[index].clone(), rect.y_range());
    let first = place(0);
    let square = Rect::from_center_size(first.left_center() + vec2(7.0, 0.0), Vec2::splat(14.0));
    icons::SOUND.paint(ui.painter(), square, color);
    let first = first.with_min_x(first.left() + 20.0);
    let distance = match line.playing.distance {
        Some(meters) => format!(
            "{} m",
            short_number((f64::from(meters) * 10.0).round() / 10.0)
        ),
        None => "Everywhere".into(),
    };
    for (rect, text) in [
        (first, &line.sound),
        (place(1), &line.object),
        (place(2), &line.group),
        (place(4), &distance),
        (place(5), &line.now),
    ] {
        text_in(ui, rect, Align::Min, text, font(NORMAL), color);
    }
    let third = place(3);
    let whole_bar =
        Rect::from_center_size(pos2(third.left() + 30.0, third.center().y), vec2(60.0, 6.0));
    ui.painter().rect_filled(whole_bar, 2.0, FIELD);
    let wide = volume_scale().place(line.loud) * whole_bar.width();
    if wide > 0.5 {
        let lit = whole_bar.with_max_x(whole_bar.left() + wide);
        ui.painter().rect_filled(lit, 2.0, METER);
    }
    if line.loud > VOLUME[0] {
        let text = format!("{} dB", short_number(f64::from(whole(line.loud))));
        let rest = third.with_min_x(whole_bar.right() + 8.0);
        text_in(ui, rest, Align::Min, &text, font(SMALL), color);
    }
    show_focus(ui, &response);
    response
}

#[cfg(test)]
mod tests {
    use egui::{Event, PointerButton, Pos2};

    use super::*;
    use crate::editor_ui::tests::{Texts, click, draw};

    struct Window {
        editor: Editor,
        context: egui::Context,
    }

    impl Window {
        fn new() -> Self {
            let mut editor = Editor::new(None, None);
            editor.run_now(Command::New);
            editor.open_below(Below::Mixer);
            let context = egui::Context::default();
            apply_style(&context);
            let mut window = Self { editor, context };
            window.draw();
            window.draw();
            window
        }

        fn draw(&mut self) -> Texts {
            let texts = draw(&mut self.editor, &self.context, Vec::new());
            self.editor.run_commands();
            self.editor.finish_frame(false);
            texts
        }

        /// Where the texts are that say this.
        fn find(&mut self, text: &str) -> Vec<Pos2> {
            let texts = self.draw().into_iter();
            texts
                .filter(|(known, _)| known == text)
                .map(|(_, at)| at)
                .collect()
        }

        fn click(&mut self, at: Pos2) {
            click(&mut self.editor, &self.context, at, PointerButton::Primary);
            self.editor.run_commands();
            self.editor.finish_frame(false);
        }

        fn group(&self, name: &str) -> &Group {
            self.editor.document.mixer.called(name).unwrap()
        }
    }

    #[test]
    fn each_group_has_a_strip_and_a_line_in_the_tree() {
        let mut window = Window::new();
        for name in ["Master", "Music", "Voices", "Ambience"] {
            assert_eq!(window.find(name).len(), 2, "{name}");
        }
        // The Master can't be alone.
        let (mutes, solos) = (window.find("Mute").len(), window.find("Solo").len());
        assert_eq!(mutes, solos + 1);
    }

    #[test]
    fn mute_solo_and_volume_are_steps_to_undo() {
        let mut window = Window::new();
        let mute = window.find("Mute")[1];
        window.click(mute);
        assert!(window.group("Music").muted);
        let solo = window.find("Solo")[1];
        window.click(solo);
        assert!(window.group("Voices").solo);
        let off = window.find("Solo Off")[0];
        window.click(off);
        assert!(!window.group("Voices").solo);
        for _ in 0..3 {
            window.editor.run_now(Command::Undo);
        }
        assert!(!window.group("Music").muted);

        // Down by the bar, which is to the left of its buttons.
        let from = window.find("Mute")[1] - vec2(50.0, 0.0);
        let button = |pressed: bool, pos: Pos2| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut show = |events: Vec<Event>| {
            draw(&mut window.editor, &window.context, events);
            window.editor.run_commands();
        };
        show(vec![Event::PointerMoved(from), button(true, from)]);
        for step in 1..=5 {
            show(vec![Event::PointerMoved(
                from + vec2(0.0, 6.0 * step as f32),
            )]);
        }
        show(vec![button(false, from + vec2(0.0, 30.0))]);
        window.editor.finish_frame(false);
        let volume = window.group("Music").volume;
        assert!((-40.0..-5.0).contains(&volume), "{volume}");
        window.editor.run_now(Command::Undo);
        assert_eq!(window.group("Music").volume, 0.0);
    }

    #[test]
    fn a_new_group_is_named_at_once_and_goes_inside_the_chosen_one() {
        let mut window = Window::new();
        let voices = window.find("Voices")[0];
        window.click(voices);
        let id = window.group("Voices").id;
        assert_eq!(window.editor.chosen_group(), Some(id));
        let new = window.find("New Group")[0];
        window.click(new);
        window.draw();
        let text = vec![Event::Text("Crew".into())];
        draw(&mut window.editor, &window.context, text);
        let enter = Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        draw(&mut window.editor, &window.context, vec![enter]);
        window.draw();
        assert_eq!(window.group("Crew").inside, id);
        window.editor.run_now(Command::Delete);
        assert!(window.editor.document.mixer.called("Crew").is_none());
        assert_eq!(window.editor.chosen_group(), Some(id));
    }

    #[test]
    fn the_inspector_changes_a_group_also_while_the_scene_plays() {
        let mut window = Window::new();
        window.editor.start(false);
        let id = window.group("Music").id;
        window.editor.run_now(Command::Mixer(MixerAct::Show(id)));
        window.draw();
        assert!(window.find("Make Way").len() == 1 && window.find("Limit").len() == 1);
        let mute = window.find("Mute");
        let label = mute.iter().max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        // The box is right of its name.
        window.click(*label + vec2(NAMES - 15.0, 0.0));
        assert!(window.group("Music").muted);
        window.editor.stop();
        assert!(window.group("Music").muted, "a mix stays");
        window.editor.start(false);
        window.editor.is_below_folded = true;
        window.editor.run_now(Command::Delete);
        assert_eq!(window.group("Music").id, id, "the Mixer isn't seen");
        window.editor.is_below_folded = false;
        window.editor.run_now(Command::Delete);
        assert!(window.editor.document.mixer.called("Music").is_none());
    }

    #[test]
    fn heard_now_says_what_to_do_first() {
        let mut window = Window::new();
        let list = window.find("Heard Now")[0];
        window.click(list);
        let texts = window.draw();
        assert!(texts.iter().any(|(text, _)| text.starts_with("Press Play")));
    }

    #[test]
    fn lines_are_sorted_and_back_again() {
        let line = |number: u64, sound: &str, loud: f32, fate: Fate| Line {
            playing: Playing {
                number,
                sound: 1,
                at: At::Everywhere,
                group: MASTER,
                distance: None,
                fate,
            },
            sound: sound.into(),
            object: String::new(),
            group: String::new(),
            loud,
            now: String::new(),
        };
        let mut lines = [
            line(1, "B", -90.0, Fate::TooFar),
            line(2, "C", -30.0, Fate::Heard),
            line(3, "A", -6.0, Fate::Heard),
        ];
        let mut sorted = |sort| {
            sort_lines(&mut lines, sort);
            lines
                .iter()
                .map(|line| line.playing.number)
                .collect::<Vec<_>>()
        };
        assert_eq!(sorted(None), [2, 3, 1]);
        assert_eq!(sorted(Some((Column::Sound, false))), [3, 1, 2]);
        assert_eq!(sorted(Some((Column::Sound, true))), [2, 1, 3]);
        assert_eq!(sorted(Some((Column::Loudness, false))), [3, 2, 1]);
    }
}
