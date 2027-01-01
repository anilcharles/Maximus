//! The screen for music: its sections beside each other, its layers below each other, and a loop where
//! they meet. music.rs has what they are, and music_player.rs plays them.

use egui::{
    Align, Align2, CentralPanel, Color32, Event, Frame, Id, Key, Layout, Margin, Painter, Panel,
    Popup, Pos2, Rect, Response, ScrollArea, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, vec2,
};

use crate::{
    cue_graph::LIT,
    cues::{CueKind, word},
    editor::Editor,
    icons,
    material_editor::{Asset, Note},
    material_ui::{text_field, wide_drop},
    music::{BARS, BEATS, FADE, Hit, LEVEL, Layer, Music, Section, Starts, TEMPO, Then, bars_of},
    music_player::Place,
    sound_editor::SoundAct,
    sound_ui::{bar_row, length_text},
    sounds::{SoundAsset, VOLUME},
    speakers::Facts,
    widgets::{self, *},
};

/// The room for the names of values in the details.
const NAMES: f32 = 104.0;
/// The layers at the left, and the least that a section needs.
const LAYER_WIDTH: f32 = 146.0;
const SECTION_WIDTH: f32 = 190.0;
const GAP: f32 = 6.0;
const HEAD: f32 = 50.0;
const TITLE: f32 = 30.0;
const CELL: f32 = 84.0;
const GOES_ON: f32 = 26.0;
const SHORT: f32 = 68.0;
/// A section that plays, and its loops.
const PLAYS: Color32 = Color32::from_rgb(44, 92, 117);
const PLAYS_BELOW: Color32 = Color32::from_rgb(30, 52, 64);
const WAVE: Color32 = Color32::from_rgb(82, 116, 135);

/// What is selected in music.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MusicPart {
    Section(u32),
    Layer(u32),
    /// What a section has in a layer, which can be nothing.
    Cell(u32, u32),
    Hit(u32),
}

/// Where music is, in the numbers that people count with.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Counted {
    bar: u32,
    beat: u32,
}

/// What a beat is called. Sections can start between two bars, and count from there.
fn counted(music: &Music, place: &Place, at: f32) -> Counted {
    // A little more, or the last beat would be counted again for a moment.
    let since = (at - place.start + 1e-3).max(0.0) as u32;
    Counted {
        bar: place.bars + since / music.beats + 1,
        beat: since % music.beats + 1,
    }
}

/// When something starts, such as "Starts at bar 5".
fn starts_at(music: &Music, place: &Place, at: f32) -> String {
    let Counted { bar, beat } = counted(music, place, at);
    match beat {
        1 => format!("Starts at bar {bar}"),
        _ => format!("Starts at bar {bar}, beat {beat}"),
    }
}

fn bars_text(bars: u32) -> String {
    crate::editor_ui::count(bars as usize, "bar")
}

/// A name that no other has, or what is wrong with it.
fn check_name<'a>(name: &str, mut others: impl Iterator<Item = &'a str>) -> Result<(), String> {
    match others.find(|other| word(other) == word(name)) {
        _ if name.is_empty() => Err("It needs a name.".into()),
        Some(other) => Err(format!("There already is one called {other}.")),
        None => Ok(()),
    }
}

/// Gives a part another name.
fn rename(music: &mut Music, part: MusicPart, name: &str) -> Result<(), String> {
    fn change<'a>(
        all: impl Iterator<Item = (u32, &'a mut String)>,
        id: u32,
        name: &str,
    ) -> Result<(), String> {
        let (own, others): (Vec<_>, Vec<_>) = all.partition(|(known, _)| *known == id);
        check_name(name, others.iter().map(|(_, name)| name.as_str()))?;
        for (_, known) in own {
            *known = name.into();
        }
        Ok(())
    }
    let sections = music.sections.iter_mut();
    let layers = music.layers.iter_mut();
    let hits = music.hits.iter_mut();
    match part {
        MusicPart::Section(id) => {
            change(sections.map(|known| (known.id, &mut known.name)), id, name)
        }
        MusicPart::Layer(id) => change(layers.map(|known| (known.id, &mut known.name)), id, name),
        MusicPart::Hit(id) => change(hits.map(|known| (known.id, &mut known.name)), id, name),
        MusicPart::Cell(..) => Ok(()),
    }
}

/// Moves a section or a layer by one place.
fn shift(music: &mut Music, part: MusicPart, by: isize) {
    fn swap<T>(all: &mut [T], place: Option<usize>, by: isize) {
        let other = place.and_then(|place| place.checked_add_signed(by));
        if let Some((place, other)) = place.zip(other).filter(|(_, other)| *other < all.len()) {
            all.swap(place, other);
        }
    }
    match part {
        MusicPart::Section(id) => {
            let place = music.sections.iter().position(|known| known.id == id);
            swap(&mut music.sections, place, by);
        }
        MusicPart::Layer(id) => {
            let place = music.layers.iter().position(|known| known.id == id);
            swap(&mut music.layers, place, by);
        }
        _ => {}
    }
}

/// A loop as often as its section has room for it. `bar` is how long a bar takes, and `played` how much
/// of the section is over, from 0 to 1.
fn paint_loop(
    painter: &Painter,
    rect: Rect,
    facts: &Facts,
    [bars, every]: [u32; 2],
    bar: f32,
    played: Option<f32>,
) {
    let middle = rect.center().y;
    let columns = (rect.width() / 2.0).max(1.0) as usize;
    let seconds = every.max(1) as f32 * bar;
    let time = |column: usize| column as f32 / columns as f32 * bars as f32 * bar;
    for column in 0..columns {
        let (from, to) = (time(column) % seconds, time(1));
        if from >= facts.length || facts.peaks.is_empty() {
            continue;
        }
        let place = |time: f32| {
            let place = time / facts.length.max(1e-3) * facts.peaks.len() as f32;
            (place as usize).min(facts.peaks.len() - 1)
        };
        let peaks = &facts.peaks[place(from)..=place(from + to)];
        let loud = peaks.iter().copied().fold(0.0, f32::max);
        let height = (loud * rect.height() / 2.0).max(0.5);
        let x = rect.left() + column as f32 * 2.0 + 1.0;
        let color = match played {
            Some(played) if column as f32 / columns as f32 <= played => {
                Color32::from_rgb(190, 228, 245)
            }
            Some(_) => LIT.gamma_multiply(0.75),
            None => WAVE,
        };
        painter.vline(
            x,
            middle - height..=middle + height,
            Stroke::new(1.2, color),
        );
    }
    // Where it starts again.
    for start in (every..bars).step_by(every.max(1) as usize) {
        let x = rect.left() + rect.width() * start as f32 / bars as f32;
        painter.vline(x, rect.y_range(), Stroke::new(1.0, EDGE));
    }
}

fn dashed(painter: &Painter, rect: Rect, color: Color32) {
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    painter.extend(Shape::dashed_line(
        &corners,
        Stroke::new(1.0, color),
        3.0,
        3.0,
    ));
}

/// A section or a file above its loop: the name, and what is at the right.
fn title(
    ui: &Ui,
    rect: Rect,
    left: f32,
    [name, right]: [&str; 2],
    [color, other]: [Color32; 2],
    is_bold: bool,
) {
    let small = font(SMALL);
    let galley = ui.painter().layout_no_wrap(right.into(), small, other);
    let end = rect.right() - 8.0 - galley.size().x;
    let place = Pos2::new(end, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(place, galley, other);
    let room = Rect::from_x_y_ranges(
        rect.left() + left..=(end - 6.0).max(rect.left() + left),
        rect.y_range(),
    );
    let letters = if is_bold { bold(13.0) } else { font(12.5) };
    text_in(ui, room, Align::Min, name, letters, color);
}

/// A bar of a part in the details: its name, which can be changed, and what it is.
fn part_head(
    ui: &mut Ui,
    name: &str,
    kind: &str,
    field: Option<Id>,
    rename: bool,
) -> Option<String> {
    bar(ui, 36.0, PANEL, 10.0, |ui| {
        let (square, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
        ui.painter().rect_filled(square, 2.0, WAVE);
        ui.add_space(5.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(soft(kind).size(SMALL));
            ui.add_space(5.0);
            match field {
                Some(field) => text_field(ui, field, name, rename),
                None => {
                    let text = egui::RichText::new(name).font(bold(13.0)).color(BRIGHT);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(text).truncate());
                    });
                    None
                }
            }
        })
        .inner
    })
}

/// The section or the layer that a group of rows is about, at its right.
fn about<'a>(name: &'a str, id: &'a str, summary: &'a str) -> widgets::Section<'a> {
    widgets::Section {
        id,
        summary,
        always: true,
        ..widgets::Section::new(name)
    }
}

/// How loud a layer is for each value of its parameter, with the one of now.
fn paint_level(ui: &mut Ui, layer: &Layer, now: f32) {
    let size = vec2(ui.available_width(), 44.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, FIELD);
    let area = rect.shrink2(vec2(0.0, 4.0));
    for column in 0..area.width() as usize {
        let x = area.left() + column as f32 + 0.5;
        let high = layer.level(column as f32 / area.width()) * area.height();
        if high > 0.0 {
            let line = Stroke::new(1.0, BAR_HELD);
            painter.vline(x, area.bottom() - high..=rect.bottom(), line);
        }
    }
    let x = area.left() + area.width() * now.clamp(0.0, 1.0);
    painter.vline(x, rect.y_range(), Stroke::new(1.5, BRIGHT));
}

/// Everything that the grid needs while it is drawn.
struct Grid<'a> {
    id: u32,
    music: &'a Music,
    /// Where it is, while it plays.
    place: Option<Place>,
    plays: bool,
    editable: bool,
    left: f32,
    top: f32,
    width: f32,
}

impl Grid<'_> {
    fn column(&self, place: usize) -> std::ops::RangeInclusive<f32> {
        let left = self.left + LAYER_WIDTH + GAP + (self.width + GAP) * place as f32;
        left..=left + self.width
    }

    fn row(&self, place: usize) -> std::ops::RangeInclusive<f32> {
        let top = self.top + HEAD + GAP + (CELL + GAP) * place as f32;
        top..=top + CELL
    }

    /// How much of a section is over, if it plays.
    fn played(&self, section: &Section) -> Option<f32> {
        let place = self
            .place
            .as_ref()
            .filter(|place| place.section == section.id)?;
        let beats = (section.bars * self.music.beats) as f32;
        Some(((place.beat - place.start) / beats).clamp(0.0, 1.0))
    }

    /// The beat with which a section starts, if it is the next one.
    fn waits(&self, section: u32) -> Option<f32> {
        let (next, at) = self.place.as_ref()?.next?;
        (next == section).then_some(at)
    }
}

impl Editor {
    /// The music that is seen instead of the scene.
    pub fn shown_music(&self) -> Option<(u32, &Music)> {
        let id = self.cues.shown?;
        Some((id, self.document.sound(id)?.music.as_ref()?))
    }

    /// Changes the music that is seen, at once. Says what is wrong if that can't be.
    pub fn edit_music(&mut self, change: impl FnOnce(&mut Music) -> Result<(), String>) {
        let Some((id, music)) = self.shown_music().filter(|_| self.can_edit()) else {
            return;
        };
        let before = music.clone();
        let mut music = before.clone();
        let result = change(&mut music).and_then(|()| {
            let known = self.document.sound(id).filter(|_| music != before);
            let Some(known) = known else { return Ok(()) };
            let mut new: SoundAsset = (**known).clone();
            new.music = Some(music);
            self.sound_act_now(SoundAct::Change(new.into())).map(drop)
        });
        self.cues.note = result.err().map(|text| Note {
            text,
            is_error: true,
        });
    }

    fn music_place(&self, id: u32) -> Option<Place> {
        let live = self.hearing.seen_music();
        Some(live.filter(|_| self.hearing.previews(id))?.place())
    }

    /// Plays the music from a section on, or goes there on the beat.
    fn play_section(&mut self, id: u32, name: &str) {
        if !self.hearing.previews(id) {
            self.cues.played = None;
            self.hearing.preview(Some(id));
        }
        self.hearing.try_section(name);
    }

    /// The keys that work while music is seen. Returns false for those that do what they always do.
    pub fn music_shortcut(&mut self, event: &Event) -> bool {
        match event {
            Event::Copy | Event::Cut | Event::Paste(_) => {}
            Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } => match key {
                Key::Escape => self.cues.part = None,
                Key::Enter if modifiers.is_none() => self.listen_to_cue(),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    /// Takes away what is selected.
    pub fn remove_music_part(&mut self) {
        let Some(part) = self.cues.part else { return };
        self.edit_music(|music| {
            match part {
                MusicPart::Cell(section, layer) => music.put(section, layer, None),
                MusicPart::Section(_) if music.sections.len() < 2 => {
                    return Err("Music needs at least one section.".into());
                }
                MusicPart::Layer(_) if music.layers.len() < 2 => {
                    return Err("Music needs at least one layer.".into());
                }
                MusicPart::Section(id) | MusicPart::Layer(id) | MusicPart::Hit(id) => {
                    music.remove(id)
                }
            }
            Ok(())
        });
        if !matches!(part, MusicPart::Cell(..)) && self.cues.note.is_none() {
            self.cues.part = None;
        }
    }

    /// What the status bar says while music is open.
    pub fn music_status(&self) -> String {
        let name = self.cues.part.and_then(|part| self.music_part_name(part));
        name.map_or("Nothing selected".into(), |name| format!("{name} selected"))
    }

    fn music_part_name(&self, part: MusicPart) -> Option<String> {
        let (_, music) = self.shown_music()?;
        let layer = |id: u32| music.layers.iter().find(|known| known.id == id);
        let hit = |id: u32| music.hits.iter().find(|known| known.id == id);
        Some(match part {
            MusicPart::Section(id) => music.section(id)?.name.clone(),
            MusicPart::Layer(id) => layer(id)?.name.clone(),
            MusicPart::Hit(id) => hit(id)?.name.clone(),
            MusicPart::Cell(section, row) => {
                format!("{} in {}", layer(row)?.name, music.section(section)?.name)
            }
        })
    }

    /// Everything between the toolbar and the status bar while music is open.
    pub fn music_workspace(&mut self, ui: &mut Ui) {
        // Undo can take away what is selected.
        let is_there = |part: &MusicPart| self.music_part_name(*part).is_some();
        self.cues.part = self.cues.part.filter(is_there);
        let panel = |margin: Margin| Frame::new().fill(PANEL).outer_margin(margin);
        let none = Margin::ZERO;
        let editable = self.can_edit();
        Panel::left("cue")
            .default_size(292.0)
            .size_range(250.0..=460.0)
            .show_separator_line(false)
            .frame(panel(Margin { right: 2, ..none }))
            .show(ui, |ui| {
                self.music_preview(ui);
                ui.add_enabled_ui(editable, |ui| self.music_details(ui));
            });
        CentralPanel::no_frame().frame(panel(none)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.document_tabs(ui);
            self.music_toolbar(ui);
            let size = vec2(
                ui.available_width(),
                (ui.available_height() - 26.0).max(40.0),
            );
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            inside(ui, rect, |ui| self.music_grid(ui));
            self.music_messages(ui);
        });
    }

    /// What plays, and what comes next.
    fn music_news(&self, id: u32) -> String {
        let Some((_, music)) = self.shown_music() else {
            return String::new();
        };
        let Some(place) = self.music_place(id) else {
            return if self.hearing.previews(id) {
                "Gets ready"
            } else {
                "Stopped"
            }
            .into();
        };
        let name = |id: u32| music.section(id).map_or("", |known| known.name.as_str());
        match place.next {
            Some((next, at)) => {
                let when = starts_at(music, &place, at);
                format!("{} s{}", name(next), &when[1..])
            }
            None => format!("{} plays", name(place.section)),
        }
    }

    fn music_preview(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        tabs(ui, &["Preview"], 0);
        let Some((id, music)) = self.shown_music() else {
            return;
        };
        let names = music
            .sections
            .iter()
            .map(|known| (known.id, known.name.clone()));
        let names: Vec<_> = names.collect();
        let plays = self.hearing.previews(id);
        let place = self.music_place(id);
        let margin = Margin::symmetric(10, 10);
        Frame::new().inner_margin(margin).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                let (icon, text) = match plays {
                    true => (icons::STOP, "Stop"),
                    false => (icons::PLAY, "Play"),
                };
                if wide_button(ui, icon, text, false, 78.0).clicked() {
                    self.listen_to_cue();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let news = self.music_news(id);
                    ui.add(egui::Label::new(soft(news)).truncate());
                });
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                for (section, name) in &names {
                    let is_now = place
                        .as_ref()
                        .is_some_and(|place| place.section == *section);
                    let next = place.as_ref().and_then(|place| place.next);
                    let waits = next.is_some_and(|(next, _)| next == *section);
                    let mut button = egui::Button::new(name).selected(is_now);
                    if waits {
                        button = button.stroke(Stroke::new(1.0, WARNING));
                    }
                    let hint = format!("The same as sound.section({name:?}) in a script");
                    if ui.add(button).on_hover_text(hint).clicked() {
                        self.play_section(id, name);
                    }
                }
            });
            for parameter in self.document.cue_parameters(id) {
                self.cue_try(ui, &parameter);
            }
            self.hit_rows(ui, id, NAMES);
        });
    }

    fn music_toolbar(&mut self, ui: &mut Ui) {
        let Some((id, music)) = self.shown_music() else {
            return;
        };
        let (mut tempo, mut beats) = (music.tempo, music.beats as f32);
        let before = (tempo, beats);
        let plays = self.hearing.previews(id);
        let editable = self.can_edit();
        let place = self.music_place(id);
        let now = place
            .as_ref()
            .map(|place| counted(music, place, place.beat));
        let count = music.beats;
        bar(ui, 32.0, PANEL, 6.0, |ui| {
            let (icon, text) = match plays {
                true => (icons::STOP, "Stop"),
                false => (icons::PLAY, "Play"),
            };
            let play = wide_button(ui, icon, text, plays, 78.0);
            if play.on_hover_text(format!("{text}  Enter")).clicked() {
                self.listen_to_cue();
            }
            ui.add_space(4.0);
            paint_count(ui, now, count);
            ui.add_space(8.0);
            ui.add_enabled_ui(editable, |ui| {
                let sized = |ui: &mut Ui, width: f32, content: &mut dyn FnMut(&mut Ui)| {
                    let (rect, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
                    inside(ui, rect, |ui| content(ui));
                };
                ui.label(soft("Tempo"));
                ui.add_space(4.0);
                sized(ui, 110.0, &mut |ui| {
                    let scale = Scale {
                        limits: TEMPO[0]..=TEMPO[1],
                        room: Room::Even,
                    };
                    let words = |tempo: f32| format!("{} per min", short_number(tempo.into()));
                    value_bar_as(ui, &mut tempo, scale, " per min", Some(120.0), &words)
                        .on_hover_text("How many beats there are in a minute");
                });
                ui.add_space(8.0);
                ui.label(soft("Beats per Bar"));
                ui.add_space(4.0);
                sized(ui, 64.0, &mut |ui| {
                    let limits = BEATS[0] as f32..=BEATS[1] as f32;
                    value_bar(ui, &mut beats, limits, false, "", Some(4.0))
                        .on_hover_text("Most music has 4, and a waltz 3");
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if ui.button("Add Layer").clicked() {
                        self.add_music_part(Music::add_layer, MusicPart::Layer, "layers");
                    }
                    if ui.button("Add Section").clicked() {
                        self.add_music_part(Music::add_section, MusicPart::Section, "sections");
                    }
                });
            });
        });
        if (tempo, beats) != before {
            self.edit_music(|music| {
                music.tempo = (tempo * 10.0).round() / 10.0;
                music.beats = beats.round() as u32;
                Ok(())
            });
        }
    }

    fn add_music_part(
        &mut self,
        add: impl FnOnce(&mut Music) -> Option<u32>,
        part: impl FnOnce(u32) -> MusicPart,
        what: &str,
    ) {
        let mut new = None;
        self.edit_music(|music| {
            new = add(music);
            new.map(drop)
                .ok_or(format!("Music has no room for more {what}."))
        });
        if let Some(id) = new {
            self.cues.part = Some(part(id));
        }
    }

    fn music_grid(&mut self, ui: &mut Ui) {
        let Some((id, music)) = self.shown_music() else {
            return;
        };
        let music = music.clone();
        let count = music.sections.len() as f32;
        let room = ui.available_width() - 20.0;
        let width = (room - LAYER_WIDTH) / count - GAP;
        let width = width.clamp(SECTION_WIDTH, 420.0);
        let height = HEAD + (CELL + GAP) * music.layers.len() as f32 + GAP * 3.0 + GOES_ON + SHORT;
        let hits = (music.hits.len() + 1) as f32;
        let columns = count.max(hits);
        let size = vec2(LAYER_WIDTH + (width + GAP) * columns, height);
        ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            let (all, back) = ui.allocate_exact_size(size + vec2(20.0, 20.0), Sense::click());
            if back.clicked() {
                self.cues.part = None;
            }
            let grid = Grid {
                id,
                music: &music,
                place: self.music_place(id),
                plays: self.hearing.previews(id),
                editable: self.can_edit(),
                left: all.left() + 10.0,
                top: all.top() + 10.0,
                width,
            };
            for (column, section) in music.sections.iter().enumerate() {
                self.section_head(ui, &grid, column, section);
                self.goes_on(ui, &grid, column, section);
            }
            for (row, layer) in music.layers.iter().enumerate() {
                self.layer_head(ui, &grid, row, layer);
                for (column, section) in music.sections.iter().enumerate() {
                    self.music_cell(ui, &grid, [column, row], section, layer);
                }
            }
            // Above all of the loops that play.
            for (column, section) in music.sections.iter().enumerate() {
                if let Some(played) = grid.played(section) {
                    let x = egui::lerp(grid.column(column), played);
                    let bottom = *grid.row(music.layers.len() - 1).end();
                    let line = Stroke::new(2.0, BRIGHT);
                    ui.painter().vline(x, grid.top + TITLE..=bottom, line);
                }
            }
            self.short_hits(ui, &grid);
        });
    }

    fn section_head(&mut self, ui: &mut Ui, grid: &Grid, column: usize, section: &Section) {
        let rect = Rect::from_x_y_ranges(grid.column(column), grid.top..=grid.top + HEAD);
        let part = MusicPart::Section(section.id);
        let response = ui.interact(
            rect,
            Id::unique(("music section", section.id)),
            Sense::click(),
        );
        let played = grid.played(section);
        let waits = grid.waits(section.id);
        let painter = ui.painter_at(rect.expand(2.0));
        let head = rect.with_max_y(rect.top() + TITLE);
        painter.rect_filled(rect, 3.0, FIELD);
        painter.rect_filled(head, 3.0, if played.is_some() { PLAYS } else { BAR });
        self.part_edge(&painter, rect, part, &response, played.is_some());
        if waits.is_some() {
            dashed(&painter, rect, WARNING);
        }
        let (right, color) = match (waits, &grid.place) {
            (Some(at), Some(place)) => (starts_at(grid.music, place, at), WARNING),
            _ if played.is_some() => ("Plays".into(), BRIGHT),
            _ => (bars_text(section.bars), SOFT),
        };
        title(
            ui,
            head,
            30.0,
            [&section.name, &right],
            [BRIGHT, color],
            true,
        );
        let square =
            Rect::from_center_size(head.left_center() + vec2(16.0, 0.0), Vec2::splat(20.0));
        let play = ui.interact(square, response.id.with("play"), Sense::click());
        let color = if play.hovered() { LIT } else { TEXT };
        icons::PLAY.paint(&painter, square.shrink(4.0), color);
        if play
            .on_hover_text("Play it, or go here on the beat")
            .clicked()
        {
            self.play_section(grid.id, &section.name);
        }
        self.section_ruler(&painter, rect.with_min_y(head.bottom()), grid, section);
        if response.double_clicked() {
            self.cues.rename = true;
        }
        if response.clicked() || response.secondary_clicked() {
            self.cues.part = Some(part);
        }
        response.context_menu(|ui| {
            if menu_item(ui, "Play", "", false, true) {
                self.play_section(grid.id, &section.name);
            }
            self.part_menu(
                ui,
                grid,
                part,
                ["Move Left", "Move Right"],
                grid.music.sections.len(),
            );
        });
    }

    /// The bars of a section, and the beats in them.
    fn section_ruler(&self, painter: &Painter, rect: Rect, grid: &Grid, section: &Section) {
        let beats = grid.music.beats;
        let all = section.bars * beats;
        let place = grid
            .place
            .as_ref()
            .filter(|place| place.section == section.id);
        let first = place.map_or(1, |place| place.bars + 1);
        let wide = rect.width() / all as f32;
        // Numbers only as close as they can be read.
        let every = (20.0 / (wide * beats as f32)).ceil().max(1.0) as u32;
        for beat in 0..all {
            let x = rect.left() + wide * beat as f32;
            if beat % beats > 0 {
                if wide > 4.0 {
                    let top = rect.bottom() - 5.0;
                    painter.vline(x, top..=rect.bottom(), Stroke::new(1.0, EDGE));
                }
                continue;
            }
            let bar = beat / beats;
            painter.vline(x, rect.y_range(), Stroke::new(1.0, EDGE));
            if bar.is_multiple_of(every) {
                let text = (first + bar).to_string();
                let corner = Pos2::new(x + 4.0, rect.top() + 2.0);
                painter.text(corner, Align2::LEFT_TOP, text, font(11.0), SOFT);
            }
        }
        // Where the next one starts.
        if let Some((_, at)) =
            place.and_then(|place| Some((place.next?.0, place.next?.1 - place.start)))
        {
            let x = rect.left() + (wide * at).clamp(0.0, rect.width() - 2.0);
            painter.vline(x, rect.y_range(), Stroke::new(3.0, WARNING));
        }
    }

    /// The line around a part that can be selected.
    fn part_edge(
        &self,
        painter: &Painter,
        rect: Rect,
        part: MusicPart,
        response: &Response,
        plays: bool,
    ) {
        let line = match () {
            () if self.cues.part == Some(part) => Stroke::new(2.0, FOCUS),
            () if plays => Stroke::new(1.0, LIT.gamma_multiply(0.6)),
            () if response.hovered() => Stroke::new(1.0, EDGE),
            () => Stroke::new(1.0, LINE),
        };
        painter.rect_stroke(rect, 3.0, line, StrokeKind::Inside);
    }

    fn part_menu(
        &mut self,
        ui: &mut Ui,
        grid: &Grid,
        part: MusicPart,
        moves: [&str; 2],
        count: usize,
    ) {
        for (name, by) in moves.into_iter().zip([-1, 1]) {
            if menu_item(ui, name, "", false, grid.editable && count > 1) {
                self.edit_music(|music| {
                    shift(music, part, by);
                    Ok(())
                });
            }
        }
        if menu_item(ui, "Rename", "F2", false, grid.editable) {
            (self.cues.part, self.cues.rename) = (Some(part), true);
        }
        menu_line(ui);
        if menu_item(ui, "Delete", "Delete", false, grid.editable && count > 1) {
            self.cues.part = Some(part);
            self.remove_music_part();
        }
    }

    /// What comes after a section.
    fn goes_on(&mut self, ui: &mut Ui, grid: &Grid, column: usize, section: &Section) {
        let top = grid.row(grid.music.layers.len()).start() + GAP;
        let rect = Rect::from_x_y_ranges(grid.column(column), top..=top + GOES_ON);
        if column == 0 {
            let place =
                Rect::from_min_size(Pos2::new(grid.left + 9.0, top), vec2(LAYER_WIDTH, GOES_ON));
            text_in(ui, place, Align::Min, "Goes on", font(SMALL), SOFT);
        }
        let name = |id: u32| {
            grid.music
                .section(id)
                .map_or("", |known| known.name.as_str())
        };
        let text = match section.then {
            Then::Repeats => "Repeats".to_string(),
            Then::Goes(id) => format!("Then {}", name(id)),
            Then::Ends => "Then it ends".into(),
        };
        let mut new = section.then;
        inside(ui, rect, |ui| {
            ui.push_id(section.id, |ui| {
                ui.add_enabled_ui(grid.editable, |ui| {
                    let button = wide_drop(ui, &text);
                    let hint = "What comes after it, as long as no script asks for another";
                    Popup::menu(&button.on_hover_text(hint)).show(|ui| {
                        let others = grid
                            .music
                            .sections
                            .iter()
                            .filter(|known| known.id != section.id);
                        let all = [Then::Repeats].into_iter();
                        let all = all.chain(others.map(|known| Then::Goes(known.id)));
                        for then in all.chain([Then::Ends]) {
                            let text = match then {
                                Then::Repeats => "Repeats".to_string(),
                                Then::Goes(id) => format!("Then {}", name(id)),
                                Then::Ends => "Then it ends".into(),
                            };
                            if menu_item(ui, &text, "", then == section.then, true) {
                                new = then;
                            }
                        }
                    });
                });
            });
        });
        if new != section.then {
            self.edit_section(section.id, |known| known.then = new);
        }
    }

    fn edit_section(&mut self, id: u32, change: impl FnOnce(&mut Section)) {
        self.edit_music(|music| {
            let mut sections = music.sections.iter_mut();
            if let Some(known) = sections.find(|known| known.id == id) {
                change(known);
            }
            Ok(())
        });
    }

    fn layer_head(&mut self, ui: &mut Ui, grid: &Grid, row: usize, layer: &Layer) {
        let rect = Rect::from_x_y_ranges(grid.left..=grid.left + LAYER_WIDTH, grid.row(row));
        let part = MusicPart::Layer(layer.id);
        let response = ui.interact(rect, Id::unique(("music layer", layer.id)), Sense::click());
        let painter = ui.painter_at(rect.expand(2.0));
        painter.rect_filled(rect, 3.0, BAR);
        self.part_edge(&painter, rect, part, &response, false);
        let text = rect.shrink2(vec2(9.0, 0.0));
        let line = |from: f32, to: f32| {
            text.with_min_y(rect.top() + from)
                .with_max_y(rect.top() + to)
        };
        text_in(
            ui,
            line(17.0, 37.0),
            Align::Min,
            &layer.name,
            bold(13.0),
            BRIGHT,
        );
        let level = grid.music.level(layer, &self.hearing.try_values);
        let meter = line(41.0, 45.0);
        painter.rect_filled(meter, 1.0, FIELD);
        let filled = meter.with_max_x(meter.left() + meter.width() * level);
        painter.rect_filled(filled, 1.0, LIT.gamma_multiply(0.85));
        let words = match &layer.by {
            Some(by) => {
                let [low, high] =
                    [layer.silent_at, layer.full_at].map(|at| short_number(at.into()));
                format!("{by} {low} to {high}")
            }
            None => "Always heard".into(),
        };
        text_in(ui, line(50.0, 68.0), Align::Min, &words, font(SMALL), SOFT);
        if response.double_clicked() {
            self.cues.rename = true;
        }
        if response.clicked() || response.secondary_clicked() {
            self.cues.part = Some(part);
        }
        response.context_menu(|ui| {
            self.part_menu(
                ui,
                grid,
                part,
                ["Move Up", "Move Down"],
                grid.music.layers.len(),
            );
        });
    }

    /// The facts of a file, and its name. Without facts, it could not be read or is not read yet.
    fn loop_facts(
        &mut self,
        sound: u32,
    ) -> (String, Option<Result<std::sync::Arc<Facts>, String>>) {
        let Some(known) = self.document.sound(sound).cloned() else {
            return (String::new(), None);
        };
        (
            known.name.clone(),
            self.sound_facts.get(&known.file).cloned(),
        )
    }

    fn music_cell(
        &mut self,
        ui: &mut Ui,
        grid: &Grid,
        [column, row]: [usize; 2],
        section: &Section,
        layer: &Layer,
    ) {
        let rect = Rect::from_x_y_ranges(grid.column(column), grid.row(row));
        let part = MusicPart::Cell(section.id, layer.id);
        let response = ui.interact(
            rect,
            Id::unique(("music cell", section.id, layer.id)),
            Sense::click(),
        );
        let painter = ui.painter_at(rect.expand(2.0));
        let played = grid.played(section);
        let cell = grid.music.cell(section.id, layer.id);
        if let Some(cell) = cell {
            painter.rect_filled(rect, 3.0, if played.is_some() { PLAYS_BELOW } else { BAR });
            let (name, facts) = self.loop_facts(cell.sound);
            let (tempo, beats) = (grid.music.tempo, grid.music.beats);
            let (right, color) = match &facts {
                Some(Ok(facts)) => (bars_text(bars_of(facts.length, tempo, beats)), SOFT),
                Some(Err(_)) => ("Can't be read".into(), HALT),
                None => (String::new(), SOFT),
            };
            title(
                ui,
                rect.with_max_y(rect.top() + 24.0),
                9.0,
                [&name, &right],
                [BRIGHT, color],
                false,
            );
            if let Some(Ok(facts)) = &facts {
                let mut painter = painter.clone();
                let level = grid.music.level(layer, &self.hearing.try_values);
                painter.multiply_opacity(0.35 + 0.65 * level.max(f32::from(u8::from(!grid.plays))));
                let area = rect.with_min_y(rect.top() + 25.0).shrink2(vec2(1.0, 4.0));
                let bar = beats as f32 * 60.0 / tempo;
                let every = bars_of(facts.length, tempo, beats);
                paint_loop(&painter, area, facts, [section.bars, every], bar, played);
            }
            self.part_edge(&painter, rect, part, &response, played.is_some());
        } else {
            let is_selected = self.cues.part == Some(part);
            match is_selected {
                true => self.part_edge(&painter, rect, part, &response, false),
                false => dashed(
                    &painter,
                    rect.shrink(0.5),
                    if response.hovered() { EDGE } else { LINE },
                ),
            }
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Empty",
                font(SMALL),
                DIM,
            );
        }
        if let Some(sound) = self.dropped_file(ui, grid, rect, &response) {
            self.cues.part = Some(part);
            self.put_loop(section.id, layer.id, Some(sound));
        }
        if response.clicked() || response.secondary_clicked() {
            self.cues.part = Some(part);
        }
        let response = response.on_hover_text(match cell {
            Some(_) => "Its file is in the Details",
            None => "Choose a file in the Details, or drag a sound here from the assets",
        });
        response.context_menu(|ui| {
            if let Some(cell) = cell
                && menu_item(ui, "Play the File", "", false, true)
            {
                self.sound_act(SoundAct::Listen(cell.sound));
            }
            if menu_item(
                ui,
                "Remove",
                "Delete",
                false,
                grid.editable && cell.is_some(),
            ) {
                self.put_loop(section.id, layer.id, None);
            }
        });
    }

    /// A file of the assets that is let go over something.
    fn dropped_file(
        &mut self,
        ui: &Ui,
        grid: &Grid,
        rect: Rect,
        response: &Response,
    ) -> Option<u32> {
        let asset = response.dnd_hover_payload::<Asset>()?;
        let Asset::Sound(id) = *asset else {
            return None;
        };
        if !grid.editable {
            return None;
        }
        let stroke = Stroke::new(2.0, FOCUS);
        ui.painter()
            .rect_stroke(rect, 3.0, stroke, StrokeKind::Inside);
        response.dnd_release_payload::<Asset>()?;
        Some(id)
    }

    fn put_loop(&mut self, section: u32, layer: u32, sound: Option<u32>) {
        self.edit_music(|music| {
            music.put(section, layer, sound);
            Ok(())
        });
    }

    fn add_hit(&mut self, sound: u32) {
        let name = self.document.sound(sound).map(|known| known.name.clone());
        let add = |music: &mut Music| music.add_hit(&name.unwrap_or_default(), sound);
        self.add_music_part(add, MusicPart::Hit, "short hits");
    }

    /// The sounds that play once on the beat.
    fn short_hits(&mut self, ui: &mut Ui, grid: &Grid) {
        let top = grid.row(grid.music.layers.len()).start() + GAP * 2.0 + GOES_ON;
        let y = top..=top + SHORT;
        let left = Rect::from_x_y_ranges(grid.left + 9.0..=grid.left + LAYER_WIDTH, y.clone());
        let line = |from: f32, to: f32| left.with_min_y(top + from).with_max_y(top + to);
        text_in(
            ui,
            line(14.0, 34.0),
            Align::Min,
            "Short Hits",
            bold(13.0),
            BRIGHT,
        );
        text_in(
            ui,
            line(34.0, 50.0),
            Align::Min,
            "Play once, on the beat",
            font(SMALL),
            SOFT,
        );
        for (place, hit) in grid.music.hits.iter().enumerate() {
            let rect = Rect::from_x_y_ranges(grid.column(place), y.clone());
            self.short_hit(ui, grid, rect, place, hit);
        }
        let x = grid.column(grid.music.hits.len());
        let rect = Rect::from_x_y_ranges(*x.start()..=x.start() + 84.0, y);
        let response = ui.interact(rect, Id::unique("new short hit"), Sense::click());
        let painter = ui.painter_at(rect.expand(2.0));
        dashed(
            &painter,
            rect.shrink(0.5),
            if response.hovered() { EDGE } else { LINE },
        );
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "+ Add",
            font(NORMAL),
            SOFT,
        );
        if let Some(sound) = self.dropped_file(ui, grid, rect, &response) {
            self.add_hit(sound);
        }
        if grid.editable {
            let mut new = None;
            let response = response
                .on_hover_text("A sound that scripts play on the beat, such as a drum roll");
            Popup::menu(&response).show(|ui| new = self.file_menu(ui, None, false).flatten());
            if let Some(sound) = new {
                self.add_hit(sound);
            }
        }
    }

    fn short_hit(&mut self, ui: &mut Ui, grid: &Grid, rect: Rect, place: usize, hit: &Hit) {
        let part = MusicPart::Hit(hit.id);
        let response = ui.interact(rect, Id::unique(("short hit", hit.id)), Sense::click());
        let painter = ui.painter_at(rect.expand(2.0));
        painter.rect_filled(rect, 3.0, BAR);
        self.part_edge(&painter, rect, part, &response, false);
        let (_, facts) = self.loop_facts(hit.sound);
        let live = self.hearing.seen_music().filter(|_| grid.plays);
        let waits = live.is_some_and(|live| live.waits(place).is_some());
        if waits {
            dashed(&painter, rect, WARNING);
        }
        let (right, color) = match &facts {
            _ if waits => (
                hit.starts.name().trim_start_matches("At ").to_string(),
                WARNING,
            ),
            Some(Ok(facts)) => (length_text(facts.length), SOFT),
            Some(Err(_)) => ("Can't be read".into(), HALT),
            None => (String::new(), SOFT),
        };
        let head = rect.with_max_y(rect.top() + 26.0);
        title(ui, head, 28.0, [&hit.name, &right], [BRIGHT, color], false);
        let square =
            Rect::from_center_size(head.left_center() + vec2(15.0, 0.0), Vec2::splat(20.0));
        let play = ui.interact(square, response.id.with("play"), Sense::click());
        icons::PLAY.paint(
            &painter,
            square.shrink(4.5),
            if play.hovered() { LIT } else { TEXT },
        );
        let hint = match grid.plays {
            true => "Play it on the beat",
            false => "Play its file. While the music plays, it comes on the beat",
        };
        if play.on_hover_text(hint).clicked() {
            match grid.plays {
                true => self.hearing.try_hit(&hit.name),
                false => self.sound_act(SoundAct::Listen(hit.sound)),
            }
        }
        if let Some(Ok(facts)) = &facts {
            let area = rect.with_min_y(head.bottom()).shrink2(vec2(6.0, 5.0));
            paint_loop(&painter, area, facts, [1, 1], facts.length, None);
        }
        if response.double_clicked() {
            self.cues.rename = true;
        }
        if response.clicked() || response.secondary_clicked() {
            self.cues.part = Some(part);
        }
        response.context_menu(|ui| {
            if menu_item(ui, "Rename", "F2", false, grid.editable) {
                (self.cues.part, self.cues.rename) = (Some(part), true);
            }
            if menu_item(ui, "Delete", "Delete", false, grid.editable) {
                self.cues.part = Some(part);
                self.remove_music_part();
            }
        });
    }

    /// The files of the assets in a menu. The inner nothing is for none of them.
    fn file_menu(
        &self,
        ui: &mut Ui,
        chosen: Option<u32>,
        can_be_none: bool,
    ) -> Option<Option<u32>> {
        let mut new = None;
        tall_menu(ui, |ui| {
            if can_be_none && menu_item(ui, "None", "", chosen.is_none(), true) {
                new = Some(None);
            }
            let files = self.document.sounds.iter().filter(|sound| sound.has_file());
            let mut files: Vec<_> = files.collect();
            files.sort_by_key(|sound| sound.name.to_lowercase());
            for sound in &files {
                if menu_item(ui, &sound.name, "", chosen == Some(sound.id), true) {
                    new = Some(Some(sound.id));
                }
            }
            if files.is_empty() {
                ui.label(soft("There are no sound files in the assets yet."));
            }
        });
        new
    }

    /// Chooses a file. The inner nothing is for none.
    fn file_row(&self, ui: &mut Ui, chosen: Option<u32>, can_be_none: bool) -> Option<Option<u32>> {
        let name = chosen.and_then(|id| self.document.sound(id));
        let name = name.map_or("Choose…", |sound| &sound.name);
        let mut new = None;
        wide_property(ui, "File", NAMES, false, |ui| {
            let button = wide_drop(ui, name);
            Popup::menu(&button).show(|ui| new = self.file_menu(ui, chosen, can_be_none));
        });
        new
    }

    fn music_details(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        tabs(ui, &["Details"], 0);
        let focus = std::mem::take(&mut self.cues.rename);
        let Some((id, music)) = self.shown_music() else {
            return;
        };
        let music = music.clone();
        let part = self.cues.part;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let layer = |id: u32| music.layers.iter().find(|known| known.id == id);
            match part {
                None => self.sound_name_row(ui, id, focus),
                Some(MusicPart::Cell(section, row)) => {
                    self.cell_details(ui, &music, section, row);
                    if let Some(layer) = layer(row) {
                        about("Layer", "music layer", &layer.name)
                            .show(ui, |ui| self.layer_rows(ui, &music, layer));
                    }
                    if let Some(section) = music.section(section) {
                        about("Section", "music section", &section.name)
                            .show(ui, |ui| self.section_rows(ui, section));
                    }
                }
                Some(own @ MusicPart::Section(section)) => {
                    let Some(section) = music.section(section) else {
                        return;
                    };
                    self.part_name(ui, own, &section.name, "Section", focus);
                    section_named(ui, "music section", "Section", |ui| {
                        self.section_rows(ui, section)
                    });
                }
                Some(own @ MusicPart::Layer(row)) => {
                    let Some(layer) = layer(row) else { return };
                    self.part_name(ui, own, &layer.name, "Layer", focus);
                    section_named(ui, "music layer", "Layer", |ui| {
                        self.layer_rows(ui, &music, layer)
                    });
                }
                Some(own @ MusicPart::Hit(hit)) => {
                    let hit = music.hits.iter().find(|known| known.id == hit);
                    let Some(hit) = hit else { return };
                    self.part_name(ui, own, &hit.name, "Short Hit", focus);
                    section_named(ui, "short hit", "Short Hit", |ui| self.hit_details(ui, hit));
                }
            }
            self.cue_settings(ui, id, "Music");
        });
    }

    fn part_name(&mut self, ui: &mut Ui, part: MusicPart, name: &str, kind: &str, focus: bool) {
        let field = Id::unique(("music part", self.cues.shown, format!("{part:?}")));
        if let Some(name) = part_head(ui, name, kind, Some(field), focus) {
            self.edit_music(|music| rename(music, part, name.trim()));
        }
    }

    fn cell_details(&mut self, ui: &mut Ui, music: &Music, section: u32, layer: u32) {
        let cell = music.cell(section, layer);
        let sound = cell.map(|cell| cell.sound);
        let facts = sound.map(|sound| self.loop_facts(sound));
        let name = facts.as_ref().map_or("Empty", |(name, _)| name.as_str());
        part_head(ui, name, "Loop", None, false);
        section_named(ui, "music sound", "Sound", |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            if let Some(new) = self.file_row(ui, sound, true) {
                self.put_loop(section, layer, new);
            }
            let Some(cell) = cell else {
                ui.label(soft(
                    "It is played again and again on the beat, as long as the section plays.",
                ));
                return;
            };
            let mut volume = cell.volume;
            bar_row(
                ui,
                "Volume",
                NAMES,
                &mut volume,
                1.0,
                VOLUME,
                "",
                "How loud this loop is",
            );
            if volume != cell.volume {
                self.edit_music(|music| {
                    let cells = music.cells.iter_mut();
                    let own = |cell: &&mut crate::music::Cell| {
                        (cell.section, cell.layer) == (section, layer)
                    };
                    cells.filter(own).for_each(|cell| cell.volume = volume);
                    Ok(())
                });
            }
            if let Some((_, Some(Ok(facts)))) = &facts {
                let bars = bars_of(facts.length, music.tempo, music.beats);
                let whole = music.section(section).map_or(bars, |section| section.bars);
                wide_property(ui, "Length", NAMES, false, |ui| {
                    ui.label(soft(format!(
                        "{}, {}",
                        bars_text(bars),
                        length_text(facts.length)
                    )));
                });
                let wanted = (bars * music.beats) as f32 * 60.0 / music.tempo;
                if bars > whole {
                    let text = format!(
                        "It is longer than its section, so only {} of it are heard.",
                        bars_text(whole)
                    );
                    ui.label(egui::RichText::new(text).color(WARNING));
                }
                // A loop that is a little too short has a hole, and a longer one rings on.
                if facts.length < wanted - 0.05 {
                    let text = format!(
                        "It is {} shorter than {} at this tempo, so there is silence before it starts again.",
                        length_text(wanted - facts.length),
                        bars_text(bars)
                    );
                    ui.label(egui::RichText::new(text).color(WARNING));
                }
            }
        });
    }

    fn section_rows(&mut self, ui: &mut Ui, section: &Section) {
        ui.spacing_mut().item_spacing.y = 8.0;
        let mut new = section.clone();
        let mut bars = new.bars as f32;
        wide_property(ui, "Length", NAMES, false, |ui| {
            let scale = Scale {
                limits: BARS[0] as f32..=BARS[1] as f32,
                room: Room::Even,
            };
            let words = |bars: f32| bars_text(bars.round() as u32);
            value_bar_as(ui, &mut bars, scale, " bars", Some(8.0), &words)
                .on_hover_text("Loops that are shorter repeat until it is over");
        });
        new.bars = bars.round() as u32;
        starts_row(
            ui,
            "Starts",
            &mut new.starts,
            "When the music goes here after a script asked for it",
        );
        let hint = "How long the one before takes to get silent, while this one gets loud. After the end of a section, this one is loud at once";
        bar_row(ui, "Fade", NAMES, &mut new.fade, 1.0, FADE, " beats", hint);
        bar_row(
            ui,
            "Volume",
            NAMES,
            &mut new.volume,
            1.0,
            VOLUME,
            "",
            "How loud the section is",
        );
        ui.label(soft(format!(
            "A script goes here with sound.section({:?}).",
            section.name
        )));
        if new != *section {
            self.edit_section(section.id, |known| *known = new);
        }
    }

    fn layer_rows(&mut self, ui: &mut Ui, music: &Music, layer: &Layer) {
        ui.spacing_mut().item_spacing.y = 8.0;
        let mut by = None;
        let text = layer.by.as_deref().unwrap_or("Always heard");
        wide_property(ui, "Loudness by", NAMES, false, |ui| {
            let button = drop_button(ui, text);
            let hint = "A parameter that scripts change, such as how dangerous it is";
            Popup::menu(&button.on_hover_text(hint)).show(|ui| {
                if menu_item(ui, "Always heard", "", layer.by.is_none(), true) {
                    by = Some(None);
                }
                for known in &music.parameters {
                    let is_chosen = layer.by.as_ref() == Some(&known.name);
                    if menu_item(ui, &known.name, "", is_chosen, true) {
                        by = Some(Some(known.name.clone()));
                    }
                }
                menu_line(ui);
                if menu_item(ui, "New Parameter", "", false, true) {
                    let taken: Vec<_> = music
                        .parameters
                        .iter()
                        .map(|known| known.name.as_str())
                        .collect();
                    by = Some(Some(crate::material_editor::free_name("Intensity", &taken)));
                }
            });
        });
        if let Some(by) = by {
            self.edit_music(|music| {
                music.louden(layer.id, by.as_deref());
                Ok(())
            });
            return;
        }
        let parameter = music
            .parameters
            .iter()
            .find(|known| layer.by.as_ref() == Some(&known.name));
        let Some(parameter) = parameter else { return };
        let mut name = None;
        wide_property(ui, "Parameter", NAMES, false, |ui| {
            let field = Id::unique(("music parameter", layer.id, &parameter.name));
            name = text_field(ui, field, &parameter.name, false);
        });
        let kind = CueKind::Parameter {
            name: parameter.name.clone(),
            choices: Vec::new(),
            value: parameter.value,
            limits: Some(LEVEL),
        };
        paint_level(ui, layer, kind.value(&self.hearing.try_values));
        let mut new = layer.clone();
        let mut first = parameter.value;
        let hint = "Up to this, nothing of the layer is heard";
        bar_row(
            ui,
            "Silent at",
            NAMES,
            &mut new.silent_at,
            0.3,
            LEVEL,
            "",
            hint,
        );
        let hint = "From this on, it is as loud as it gets";
        bar_row(ui, "Full at", NAMES, &mut new.full_at, 0.7, LEVEL, "", hint);
        let hint = "What the parameter is until a script says something else";
        bar_row(ui, "At first", NAMES, &mut first, 0.0, LEVEL, "", hint);
        ui.label(soft(format!(
            "A script changes it with sound.set({:?}, 0.5).",
            parameter.name
        )));
        let has_changed = new != *layer || first != parameter.value;
        if name.is_none() && !has_changed {
            return;
        }
        self.edit_music(|music| {
            for known in &mut music.layers {
                if known.id == new.id {
                    *known = new.clone();
                }
            }
            for known in &mut music.parameters {
                if known.name == parameter.name {
                    known.value = first;
                }
            }
            if let Some(name) = &name {
                let others = music.parameters.iter().map(|known| known.name.as_str());
                check_name(name.trim(), others.filter(|known| *known != parameter.name))?;
                music.rename_parameter(&parameter.name, name.trim());
            }
            Ok(())
        });
    }

    fn hit_details(&mut self, ui: &mut Ui, hit: &Hit) {
        ui.spacing_mut().item_spacing.y = 8.0;
        let mut new = hit.clone();
        if let Some(Some(sound)) = self.file_row(ui, Some(hit.sound), false) {
            new.sound = sound;
        }
        starts_row(
            ui,
            "Starts",
            &mut new.starts,
            "When it is heard after a script asked for it",
        );
        bar_row(
            ui,
            "Volume",
            NAMES,
            &mut new.volume,
            1.0,
            VOLUME,
            "",
            "How loud it is",
        );
        ui.label(soft(format!(
            "A script plays it with sound.hit({:?}).",
            hit.name
        )));
        if new != *hit {
            self.edit_music(|music| {
                for known in &mut music.hits {
                    if known.id == new.id {
                        *known = new.clone();
                    }
                }
                Ok(())
            });
        }
    }

    /// What is wrong with the music that is seen, if anything is.
    fn music_problem(&mut self) -> Option<String> {
        let (_, music) = self.shown_music()?;
        if music.cells.is_empty() {
            return Some(
                "Nothing is heard yet. Drag a sound from the assets into a section.".into(),
            );
        }
        let sounds: Vec<_> = music.sounds().collect();
        sounds
            .into_iter()
            .find_map(|sound| match self.loop_facts(sound) {
                (name, Some(Err(_))) => Some(format!("The file of {name} could not be read.")),
                _ => None,
            })
    }

    fn music_messages(&mut self, ui: &mut Ui) {
        let Some((id, music)) = self.shown_music() else {
            return;
        };
        let counted = format!(
            "{}, {}",
            crate::editor_ui::count(music.sections.len(), "section"),
            crate::editor_ui::count(music.layers.len(), "layer")
        );
        let note = self.cues.note.as_ref().map(|note| note.text.clone());
        let problem = self.music_problem();
        let (text, color) = match (note, problem) {
            (Some(note), _) => (note, HALT),
            (None, Some(problem)) => (problem, WARNING),
            _ => ("No problems".into(), SOFT),
        };
        let plays = self.hearing.previews(id);
        let news = if plays { self.music_news(id) } else { counted };
        bar(ui, 26.0, PANEL, 10.0, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(soft(news));
                ui.add_space(10.0);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let text = egui::RichText::new(text).color(color);
                    ui.add(egui::Label::new(text).truncate());
                });
            });
        });
    }
}

/// Chooses when something starts.
fn starts_row(ui: &mut Ui, name: &str, starts: &mut Starts, hint: &str) {
    wide_property(ui, name, NAMES, false, |ui| {
        let button = drop_button(ui, starts.name());
        Popup::menu(&button.on_hover_text(hint)).show(|ui| {
            for (known, name) in Starts::ALL {
                if menu_item(ui, name, "", known == *starts, true) {
                    *starts = known;
                }
            }
        });
    });
}

/// The bar and the beat, with a light for each beat of a bar.
fn paint_count(ui: &mut Ui, now: Option<Counted>, beats: u32) {
    let small = 11.0;
    // More would not fit, and nobody could count them.
    let lights = if beats > 8 { 0 } else { beats };
    let size = vec2(112.0 + small * lights as f32 + 6.0, 24.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect(rect, 3.0, FIELD, Stroke::new(1.0, LINE), StrokeKind::Inside);
    let y = rect.center().y;
    let at = |x: f32| Pos2::new(rect.left() + x, y);
    let [bar, beat] = match now {
        Some(now) => [now.bar.to_string(), now.beat.to_string()],
        None => ["–", "–"].map(String::from),
    };
    for (x, text, is_name) in [
        (9.0, "Bar", true),
        (33.0, &bar, false),
        (62.0, "Beat", true),
        (92.0, &beat, false),
    ] {
        let (letters, color) = match is_name {
            true => (font(NORMAL), SOFT),
            false => (bold(13.0), BRIGHT),
        };
        painter.text(at(x), Align2::LEFT_CENTER, text, letters, color);
    }
    for light in 0..lights {
        let square = Rect::from_center_size(at(116.0 + small * light as f32), Vec2::splat(8.0));
        let is_lit = now.is_some_and(|now| now.beat == light + 1);
        painter.rect_filled(square, 1.5, if is_lit { LIT } else { EDGE });
    }
    response.on_hover_text("Where the music is");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cue_graph::tests::Test, editor::Command, music::Then};

    fn music(test: &Test) -> &Music {
        test.editor.shown_music().expect("it is open").1
    }

    /// New music, open in its tab. The sounds 1 and 2 are files.
    fn opened() -> Test {
        let mut test = Test::new();
        let made = test.editor.sound_act_now(SoundAct::NewMusic);
        test.open(made.unwrap().unwrap());
        test
    }

    #[test]
    fn music_is_built_from_sections_layers_and_loops() {
        let mut test = opened();
        assert!(test.editor.music_problem().is_some());
        for (button, sections, layers) in [("Add Section", 2, 1), ("Add Layer", 2, 2)] {
            let at = test.place_of_text(button);
            test.click(at);
            assert_eq!(music(&test).sections.len(), sections);
            assert_eq!(music(&test).layers.len(), layers);
        }
        let [calm, fight] = [0, 1].map(|place| music(&test).sections[place].id);
        let drums = music(&test).layers[0].id;
        test.editor.put_loop(fight, drums, Some(1));
        test.editor.keep_step();
        test.draw(Vec::new());
        // A click selects it, and Delete takes only the loop away.
        let at = test.place_of_text("One");
        test.click(at);
        assert_eq!(test.editor.cues.part, Some(MusicPart::Cell(fight, drums)));
        test.editor.run_now(Command::Delete);
        assert!(music(&test).cells.is_empty() && music(&test).sections.len() == 2);
        test.editor.keep_step();
        test.editor.run_now(Command::Undo);
        assert_eq!(music(&test).cell(fight, drums).unwrap().sound, 1);

        let at = test.place_of_text("Section 2");
        test.click(at);
        assert_eq!(test.editor.cues.part, Some(MusicPart::Section(fight)));
        test.editor
            .edit_section(calm, |section| section.then = Then::Goes(fight));
        test.editor.cues.part = Some(MusicPart::Section(fight));
        test.editor.run_now(Command::Delete);
        // The loop is gone with it, and what came before doesn't go there any more.
        assert!(music(&test).cells.is_empty());
        assert_eq!(music(&test).sections[0].then, Then::Repeats);
        // The last one stays.
        test.editor.cues.part = Some(MusicPart::Section(calm));
        test.editor.run_now(Command::Delete);
        assert_eq!(music(&test).sections.len(), 1);
        assert!(test.editor.cues.note.as_ref().unwrap().is_error);
        test.editor.document.check_sounds().unwrap();
    }

    #[test]
    fn short_hits_and_names() {
        let mut test = opened();
        for _ in 0..2 {
            test.editor.keep_step();
            test.editor.add_hit(1);
        }
        test.editor.keep_step();
        test.draw(Vec::new());
        let hits = music(&test).hits.clone();
        assert_eq!([hits[0].name.as_str(), &hits[1].name], ["One", "One 1"]);
        let wrong = |music: &mut Music| rename(music, MusicPart::Hit(hits[1].id), "one");
        test.editor.edit_music(wrong);
        assert!(test.editor.cues.note.take().unwrap().is_error);
        test.editor
            .edit_music(|music| rename(music, MusicPart::Hit(hits[1].id), "Boom"));
        test.editor.keep_step();
        assert_eq!(music(&test).hits[1].name, "Boom");
        // What it plays is not deleted.
        test.editor.run_now(Command::Sound(SoundAct::Delete(1)));
        assert!(test.editor.alert.take().is_some());
        // Undo can take away what is selected.
        test.editor.cues.part = Some(MusicPart::Hit(hits[1].id));
        for _ in 0..2 {
            test.editor.run_now(Command::Undo);
        }
        test.draw(Vec::new());
        assert_eq!(music(&test).hits.len(), 1);
        assert_eq!(test.editor.cues.part, None);
    }

    #[test]
    fn sections_move_and_beats_are_counted() {
        let mut music = Music::default();
        let first = music.sections[0].id;
        let second = music.add_section().unwrap();
        shift(&mut music, MusicPart::Section(second), -1);
        assert_eq!(music.sections[0].id, second);
        // There is nothing further left.
        shift(&mut music, MusicPart::Section(second), -1);
        assert_eq!(music.sections[1].id, first);
        let place = Place {
            section: first,
            start: 32.0,
            bars: 8,
            beat: 32.0,
            next: None,
        };
        let at = |at| counted(&music, &place, at);
        assert_eq!(at(32.0), Counted { bar: 9, beat: 1 });
        assert_eq!(at(37.5), Counted { bar: 10, beat: 2 });
        assert_eq!(starts_at(&music, &place, 40.0), "Starts at bar 11");
        assert_eq!(starts_at(&music, &place, 41.0), "Starts at bar 11, beat 2");
    }
}
