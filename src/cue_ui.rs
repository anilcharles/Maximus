//! What is around the nodes of a Sound Cue or a synth: the preview with its parameters, the details, the
//! palette, and how cues look in the assets.

use egui::{
    Align, CentralPanel, Frame, Id, Layout, Margin, Panel, Popup, Rect, ScrollArea, Sense, Ui,
    Vec2, vec2,
};

use crate::{
    cue_graph::{Field, add_input, facts_of, group_color, is_found, kind_row, set_field},
    cue_player,
    cues::{Cue, CueKind, CueNode, MOST_INPUTS, OUTPUT, Takes, VALUE, Value, word},
    editor::Editor,
    editor_ui::{count, empty},
    icons,
    material_ui::{asset_name, document_tab, flat_button, text_field, wide_drop},
    mixer::{PRIORITY, USUAL_PRIORITY},
    mixer_ui::{GroupRow, Users},
    sound_editor::SoundAct,
    sound_ui::{bar_row, check_row, length_text, paint_wave},
    sounds::SoundAsset,
    synth::SynthKind,
    widgets::*,
};

/// The room for the names of values in the details.
const NAMES: f32 = 104.0;
/// How far the preview can be, in meters.
const FAR: f32 = 200.0;

impl Editor {
    /// The tabs of the cues that are open.
    pub fn cue_tabs(&mut self, ui: &mut Ui) {
        for id in self.cues.open.clone() {
            let Some(sound) = self.document.sound(id).cloned() else {
                continue;
            };
            let mut close = false;
            let is_shown = self.cues.shown == Some(id);
            let tab = document_tab(ui, &sound.name, is_shown, Some((sound.icon(), &mut close)));
            if close || tab.middle_clicked() {
                self.sound_act(SoundAct::CloseCue(id));
            } else if tab.clicked() {
                self.sound_act(SoundAct::OpenCue(id));
            }
        }
    }

    /// Everything between the toolbar and the status bar while a cue is open.
    pub fn cue_workspace(&mut self, ui: &mut Ui) {
        self.follow_cue_preview();
        if self.shown_music().is_some() {
            return self.music_workspace(ui);
        }
        let panel = |margin: Margin| Frame::new().fill(PANEL).outer_margin(margin);
        let none = Margin::ZERO;
        let editable = self.can_edit();
        Panel::left("cue")
            .default_size(292.0)
            .size_range(250.0..=460.0)
            .show_separator_line(false)
            .frame(panel(Margin { right: 2, ..none }))
            .show(ui, |ui| {
                self.cue_preview(ui);
                ui.add_enabled_ui(editable, |ui| self.cue_details(ui));
            });
        Panel::right("cue palette")
            .default_size(208.0)
            .size_range(150.0..=400.0)
            .show_separator_line(false)
            .frame(panel(Margin { left: 2, ..none }))
            .show(ui, |ui| self.cue_palette_panel(ui));
        CentralPanel::no_frame().frame(panel(none)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.document_tabs(ui);
            self.cue_toolbar(ui);
            let problems = self.cue_problems();
            let open = match self.cues.show_problems {
                true => problems.len().min(5),
                false => 0,
            };
            let room = ui.available_height() - 26.0 - 22.0 * open as f32;
            let size = vec2(ui.available_width(), room.max(40.0));
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            inside(ui, rect, |ui| self.cue_area(ui));
            self.cue_messages(ui, &problems, open);
        });
    }

    /// How long a sound is as far as that is known, or nothing if it has no end.
    pub fn sound_length(&mut self, id: u32) -> Option<f32> {
        let (document, facts) = (&self.document, &mut self.sound_facts);
        cue_player::length(document, id, &mut |id| {
            let file = document.sound(id).map(|sound| &sound.file);
            let facts = file.and_then(|file| facts.get(file)?.as_ref().ok());
            facts.map_or(0.0, |facts| facts.length)
        })
    }

    /// The waves of what is heard, or of what was heard last.
    fn cue_wave(&mut self, ui: &Ui, rect: Rect, id: u32) {
        let plays = self.hearing.previews(id);
        let mut sounds = self.cues.heard.clone();
        if sounds.is_empty() {
            let within = self.document.sounds_within(id).into_iter();
            let is_file = |id: &u32| {
                let sound = self.document.sound(*id);
                sound.is_some_and(|sound| sound.has_file())
            };
            sounds = within.filter(is_file).take(1).collect();
        }
        let time = self.hearing.preview_time().filter(|_| plays);
        for id in sounds {
            let file = self.document.sound(id).map(|sound| sound.file.clone());
            let facts = file.and_then(|file| self.sound_facts.get(&file)?.clone().ok());
            if let Some(facts) = facts {
                paint_wave(ui.painter(), rect, &facts, time);
            }
        }
    }

    /// Returns true after a click.
    fn cue_picture(&mut self, ui: &mut Ui, id: u32) -> bool {
        let size = vec2(ui.available_width(), 84.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let line = egui::Stroke::new(1.0, LINE);
        let kind = egui::StrokeKind::Inside;
        ui.painter().rect(rect, 3.0, FIELD, line, kind);
        self.cue_wave(ui, rect.shrink2(vec2(2.0, 8.0)), id);
        let hint = match self.hearing.previews(id) {
            true => "Stop  Enter",
            false => "Listen to it  Enter",
        };
        response.on_hover_text(hint).clicked()
    }

    fn cue_preview(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        tabs(ui, &["Preview"], 0);
        let Some((id, cue)) = self.shown_cue() else {
            return;
        };
        let cue = cue.clone();
        let is_synth = cue.is_synth();
        let by_distance =
            (cue.nodes.iter()).any(|node| node.kind == CueKind::Blend && node.by.is_none());
        let parameters = self.document.cue_parameters(id);
        let plays = self.hearing.previews(id);
        Frame::new()
            .inner_margin(Margin::symmetric(10, 10))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                let is_clicked = match is_synth {
                    true => self.synth_pictures(ui, id, &cue),
                    false => self.cue_picture(ui, id),
                };
                if is_clicked {
                    self.listen_to_cue();
                }
                let length = self.sound_length(id);
                ui.horizontal(|ui| {
                    let (icon, text) = match plays {
                        true => (icons::STOP, "Stop"),
                        false => (icons::PLAY, "Play"),
                    };
                    if wide_button(ui, icon, text, false, 78.0).clicked() {
                        self.listen_to_cue();
                    }
                    let on = self.cues.again;
                    let button = egui::Button::new("Again and Again").selected(on);
                    let hint = "Starts it again each time it is over";
                    // Many synths never are.
                    if (!is_synth || length.is_some())
                        && ui.add(button).on_hover_text(hint).clicked()
                    {
                        self.cues.again = !on;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let time = self.hearing.preview_time().filter(|_| plays);
                        let text = match (time, length) {
                            (Some(time), _) => format!("{time:.2} s"),
                            (None, Some(length)) => length_text(length),
                            (None, None) => "Endless".into(),
                        };
                        ui.label(soft(text));
                    });
                });
                for parameter in &parameters {
                    self.cue_try(ui, parameter);
                }
                self.hit_rows(ui, id, NAMES);
                if by_distance {
                    let mut far = self.hearing.try_distance;
                    wide_property(ui, "Distance", NAMES, false, |ui| {
                        value_bar(ui, &mut far, 0.0..=FAR, true, " m", None)
                            .on_hover_text("How far away the preview is");
                    });
                    self.hearing.try_distance = far;
                }
            });
    }

    /// A parameter that the preview plays with. It changes nothing in the cue.
    pub fn cue_try(&mut self, ui: &mut Ui, parameter: &CueKind) {
        let CueKind::Parameter {
            name,
            choices,
            limits,
            ..
        } = parameter
        else {
            return;
        };
        let mut value = parameter.value(&self.hearing.try_values);
        let before = value;
        wide_property(ui, name, NAMES, false, |ui| {
            if let Some([low, high]) = limits.filter(|_| choices.is_empty()) {
                value_bar(ui, &mut value, low..=high, false, "", None);
                return;
            }
            if choices.is_empty() {
                let field = egui::DragValue::new(&mut value).speed(0.1);
                number_field(ui, None, 90.0, field);
                return;
            }
            let names: Vec<_> = choices.iter().map(String::as_str).collect();
            let chosen = value as usize;
            // Too many would be wider than the panel.
            let letters: usize = names.iter().map(|name| name.chars().count() + 3).sum();
            if letters as f32 * 7.0 < ui.available_width() {
                if let Some(new) = self::choices_of(ui, &names, chosen) {
                    value = new as f32;
                }
                return;
            }
            let text = names.get(chosen).copied().unwrap_or_default();
            Popup::menu(&drop_button(ui, text)).show(|ui| {
                for (place, name) in names.iter().enumerate() {
                    if menu_item(ui, name, "", place == chosen, true) {
                        value = place as f32;
                    }
                }
            });
        });
        if value != before {
            self.hearing
                .try_values
                .insert(word(name), Value::Number(value));
        }
    }

    fn cue_details(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        tabs(ui, &["Details"], 0);
        let rename = std::mem::take(&mut self.cues.rename);
        let Some((id, cue)) = self.shown_cue() else {
            return;
        };
        let cue = cue.clone();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            match self.cues.nodes[..] {
                [] => self.sound_name_row(ui, id, rename),
                [node] => {
                    if let Some(node) = cue.node(node) {
                        self.cue_node_details(ui, &cue, node, rename);
                    }
                }
                _ => empty(
                    ui,
                    &format!("{} selected.", count(self.cues.nodes.len(), "node")),
                ),
            }
            let kind = self.document.sound(id).map_or("", |sound| sound.kind());
            self.cue_settings(ui, id, kind);
        });
    }

    /// The name of a cue, a synth or music.
    pub fn sound_name_row(&mut self, ui: &mut Ui, id: u32, rename: bool) {
        let Some(known) = self.document.sound(id).cloned() else {
            return;
        };
        let field = Id::unique(("cue name", id));
        let name = asset_name(ui, known.icon(), &known.name, known.kind(), field, rename);
        if let Some(name) = name {
            let mut new = (*known).clone();
            new.name = name;
            self.sound_act(SoundAct::Change(new.into()));
        }
    }

    /// What a cue has like any other sound.
    pub fn cue_settings(&mut self, ui: &mut Ui, id: u32, title: &str) {
        let Some(known) = self.document.sound(id).cloned() else {
            return;
        };
        let mut new = (*known).clone();
        section(ui, title, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            self.cue_rows(ui, &mut new, NAMES);
        });
        if new != *known {
            self.sound_act(SoundAct::Change(new.into()));
        }
    }

    pub fn cue_rows(&mut self, ui: &mut Ui, cue: &mut SoundAsset, names: f32) {
        let groups = GroupRow {
            own: cue.group,
            other: None,
            users: Users::Sound(cue.id),
        };
        cue.group = self.group_row(ui, names, groups);
        self.attenuation_row(ui, names, cue);
        let hint = "Which sounds are left out when a group of the Mixer is full. Those with 10 stay the \
                    longest";
        let (priority, usual) = (&mut cue.priority, USUAL_PRIORITY);
        bar_row(ui, "Priority", names, priority, usual, PRIORITY, "", hint);
        let hint = "It goes on while the game is paused, such as music";
        check_row(ui, "In Pause", names, &mut cue.plays_in_pause, false, hint);
    }

    fn cue_node_details(&mut self, ui: &mut Ui, cue: &Cue, node: &CueNode, rename: bool) {
        let (id, facts) = (node.id, node.kind.facts());
        let is_comment = matches!(node.kind, CueKind::Comment { .. });
        bar(ui, 36.0, PANEL, 10.0, |ui| {
            let (square, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
            ui.painter()
                .rect_filled(square, 2.0, group_color(facts.group));
            ui.add_space(5.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(soft(if is_comment { "Comment" } else { "Node" }).size(SMALL));
                ui.add_space(5.0);
                let title = self.document.cue_title(node);
                let field = Id::unique(("cue node name", id));
                ui.add_enabled_ui(id != OUTPUT, |ui| {
                    if let Some(name) = text_field(ui, field, &title, rename) {
                        self.edit_cue(|cue| rename_node(cue, id, name.trim()));
                    }
                });
            });
        });
        if is_comment {
            return;
        }
        section_named(ui, "cue node", facts.name, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let sources = self.synth_sources(cue, node);
            ui.label(soft(format!("{}.{sources}", facts.about)));
            if let Some(sound) = node.kind.sound() {
                self.cue_sound_row(ui, id, sound);
            }
            match &node.kind {
                CueKind::Synth(kind) => self.synth_rows(ui, node, kind, NAMES),
                CueKind::Attenuation { attenuation } => {
                    self.cue_attenuation_row(ui, id, *attenuation);
                }
                CueKind::Parameter { .. } => self.parameter_rows(ui, node),
                _ => {}
            }
            if node.kind.has_by() {
                self.by_row(ui, cue, node);
            }
            if node.kind.takes() == Takes::Many {
                self.input_rows(ui, cue, node);
            }
            for (place, number) in node.kind.numbers().iter().enumerate() {
                self.field_row(ui, node, Field::Number(place), number.name, number.hint);
            }
            if let CueKind::Random { no_repeat } = node.kind {
                let mut on = no_repeat;
                let hint = "Never the same sound twice in a row";
                check_row(ui, "No repeat", NAMES, &mut on, true, hint);
                if on != no_repeat {
                    self.edit_cue(|cue| {
                        set_field(cue, id, Field::NoRepeat, f32::from(u8::from(on)));
                        Ok(())
                    });
                }
            }
        });
    }

    /// A number of a node, as a bar if it has limits that a bar can show.
    pub fn field_row(&mut self, ui: &mut Ui, node: &CueNode, field: Field, name: &str, hint: &str) {
        let Some(facts) = facts_of(node, field) else {
            return;
        };
        let line = match field {
            Field::Input(place) => node.kind.line(place).map(|line| line.usual),
            _ => None,
        };
        let fresh = CueKind::all().into_iter();
        let mut fresh = fresh.chain([Cue::default().nodes.swap_remove(0).kind]);
        let is_same = |kind: &CueKind| kind.facts().name == node.kind.facts().name;
        let usual = fresh.find(is_same).and_then(|kind| match field {
            Field::Number(place) => Some(kind.number(place)),
            _ => None,
        });
        // What a parameter is at first is up to its maker.
        let is_parameter = matches!(node.kind, CueKind::Parameter { .. });
        let usual = line.or(usual.filter(|_| !is_parameter));
        let mut value = facts.value;
        let id = node.id;
        let reset = wide_property(
            ui,
            name,
            NAMES,
            usual.is_some_and(|usual| usual != value),
            |ui| {
                self.number_bar(ui, node, field, &mut value, hint);
            },
        );
        if let Some(usual) = usual.filter(|_| reset) {
            value = usual;
        }
        if value != facts.value {
            self.edit_cue(|cue| {
                set_field(cue, id, field, value);
                Ok(())
            });
        }
    }

    fn number_bar(&self, ui: &mut Ui, node: &CueNode, field: Field, value: &mut f32, hint: &str) {
        let Some(facts) = facts_of(node, field) else {
            return;
        };
        if facts.has_bar {
            let words = |value| facts.words(value);
            let scale = Scale {
                limits: facts.scale.limits.clone(),
                room: facts.scale.room,
            };
            value_bar_as(ui, value, scale, facts.around[1], None, &words).on_hover_text(hint);
        } else {
            let width = ui.available_width().min(110.0);
            let drag = egui::DragValue::new(value)
                .speed(0.1)
                .range(VALUE[0]..=VALUE[1])
                .suffix(facts.around[1]);
            number_field(ui, None, width, drag).on_hover_text(hint);
        }
    }

    /// Chooses what a Sound node plays.
    fn cue_sound_row(&mut self, ui: &mut Ui, node: u32, chosen: Option<u32>) {
        /// The groups of the menu.
        const KINDS: [(&str, &str); 4] = [
            ("Sound Cue", "Sound Cues"),
            ("Synth", "Synths"),
            ("Music", "Music"),
            ("Sound", "Sounds"),
        ];
        let shown = self.cues.shown.unwrap_or(0);
        let is_synth = self.shown_cue().is_some_and(|(_, cue)| cue.is_synth());
        let known = chosen.and_then(|id| self.document.sound(id)).cloned();
        let mut new = None;
        wide_property(ui, "Sound", NAMES, false, |ui| {
            let text = known.as_ref().map_or("Choose…", |known| &known.name);
            Popup::menu(&wide_drop(ui, text)).show(|ui| {
                tall_menu(ui, |ui| {
                    for (kind, title) in KINDS {
                        let sounds = self.document.sounds.iter();
                        let sounds = sounds.filter(|sound| sound.kind() == kind);
                        let sounds = sounds.filter(|sound| {
                            // A synth computes its sound itself, and only takes files.
                            self.can_be_in(sound.id, shown) && (sound.has_file() || !is_synth)
                        });
                        let sounds: Vec<_> = sounds.collect();
                        if sounds.is_empty() {
                            continue;
                        }
                        menu_title(ui, title);
                        for sound in sounds {
                            if menu_item(ui, &sound.name, "", chosen == Some(sound.id), true) {
                                new = Some(sound.id);
                            }
                        }
                    }
                });
            });
        });
        if let Some(new) = new {
            self.edit_cue(|cue| {
                let node = cue.node_mut(node);
                if let Some(sound) = node.and_then(|node| node.kind.sound_mut()) {
                    *sound = Some(new);
                }
                Ok(())
            });
        }
        let Some(known) = known else {
            ui.label(soft(
                "You can also drag a sound from the assets into the graph.",
            ));
            return;
        };
        if !known.has_file() {
            if ui.button(format!("Open {}", known.kind())).clicked() {
                self.sound_act(SoundAct::OpenCue(known.id));
            }
            return;
        }
        let length = self
            .sound_length(known.id)
            .map_or("Repeats".into(), length_text);
        wide_property(ui, "Length", NAMES, false, |ui| {
            ui.label(soft(length));
        });
        if known.repeats && !is_synth {
            ui.label(soft(
                "It repeats, so it only ends when the cue is stopped or a Fade ends it.",
            ));
        }
    }

    fn cue_attenuation_row(&mut self, ui: &mut Ui, node: u32, chosen: Option<u32>) {
        let known = chosen.and_then(|id| self.document.attenuation(id));
        let text = known.map_or("Choose…", |known| &known.name).to_string();
        let mut new = None;
        wide_property(ui, "Attenuation", NAMES, false, |ui| {
            Popup::menu(&wide_drop(ui, &text)).show(|ui| {
                tall_menu(ui, |ui| {
                    for known in &self.document.attenuations {
                        if menu_item(ui, &known.name, "", chosen == Some(known.id), true) {
                            new = Some(known.id);
                        }
                    }
                    if self.document.attenuations.is_empty() {
                        ui.label(soft("There is none in the assets yet."));
                    }
                });
            });
        });
        if new.is_some() {
            self.edit_cue(|cue| {
                if let Some(node) = cue.node_mut(node) {
                    node.kind = CueKind::Attenuation { attenuation: new };
                }
                Ok(())
            });
        }
    }

    /// Chooses the parameter that a Switch or a Blend looks at.
    fn by_row(&mut self, ui: &mut Ui, cue: &Cue, node: &CueNode) {
        let (id, by) = (node.id, node.by);
        let name = |id: u32| cue.node(id).map(|node| self.document.cue_title(node));
        let none = match node.kind {
            CueKind::Blend => "Distance",
            _ => "Nothing",
        };
        let text = by.and_then(name).unwrap_or(none.into());
        let mut new = by;
        wide_property(ui, "On", NAMES, false, |ui| {
            Popup::menu(&drop_button(ui, &text)).show(|ui| {
                if menu_item(ui, none, "", by.is_none(), true) {
                    new = None;
                }
                for known in &cue.nodes {
                    if let CueKind::Parameter { name, .. } = &known.kind
                        && menu_item(ui, name, "", by == Some(known.id), true)
                    {
                        new = Some(known.id);
                    }
                }
            });
        });
        if new != by {
            self.edit_cue(|cue| cue.connect_by(id, new));
        }
    }

    /// The sounds that a node takes, each with its number.
    fn input_rows(&mut self, ui: &mut Ui, cue: &Cue, node: &CueNode) {
        let id = node.id;
        let about = node.kind.input_value();
        for (place, input) in node.inputs.iter().enumerate() {
            let from = input.from.and_then(|id| cue.node(id));
            let from = from.map(|node| self.document.cue_title(node));
            let name = cue.input_name(node, place);
            let text = match &from {
                Some(from) => format!("{name}, {from}"),
                None => name,
            };
            let mut value = input.value;
            let mut gone = false;
            wide_property(ui, &text, NAMES, false, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can = node.inputs.len() > 1;
                    let hint = "Remove this input";
                    gone = icon_button(ui, icons::CLOSE, hint, Look::Plain, can).clicked();
                    match about {
                        Some((hint, _)) => {
                            self.number_bar(ui, node, Field::Input(place), &mut value, hint);
                        }
                        None if from.is_none() => {
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.label(soft("Nothing"));
                            });
                        }
                        None => {}
                    }
                });
            });
            if gone {
                self.edit_cue(|cue| {
                    cue.remove_input(id, place);
                    Ok(())
                });
            } else if value != input.value {
                self.edit_cue(|cue| {
                    set_field(cue, id, Field::Input(place), value);
                    Ok(())
                });
            }
        }
        let can = node.inputs.len() < MOST_INPUTS;
        ui.add_enabled_ui(can, |ui| {
            if ui.button("Add Input").clicked() {
                self.edit_cue(|cue| add_input(cue, id));
            }
        });
    }

    /// The words that a parameter can be, and what it is at first.
    fn parameter_rows(&mut self, ui: &mut Ui, node: &CueNode) {
        let CueKind::Parameter {
            name,
            choices,
            value,
            limits,
        } = &node.kind
        else {
            return;
        };
        let (id, chosen) = (node.id, *value as usize);
        let is_synth = self.shown_cue().is_some_and(|(_, cue)| cue.is_synth());
        if !choices.is_empty() {
            let text = choices.get(chosen).map_or("", String::as_str);
            let mut new = chosen;
            wide_property(ui, "Value", NAMES, false, |ui| {
                let button = drop_button(ui, text);
                let hint = "What it is until a script says something else";
                Popup::menu(&button.on_hover_text(hint)).show(|ui| {
                    for (place, name) in choices.iter().enumerate() {
                        if menu_item(ui, name, "", place == chosen, true) {
                            new = place;
                        }
                    }
                });
            });
            if new != chosen {
                self.edit_cue(|cue| {
                    set_field(cue, id, Field::Choice, new as f32);
                    Ok(())
                });
            }
        }
        for (place, choice) in choices.iter().enumerate() {
            let mut gone = false;
            let mut new = None;
            wide_property(ui, &format!("Choice {}", place + 1), NAMES, false, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let hint = "Remove it, and the input that is for it";
                    gone = icon_button(ui, icons::CLOSE, hint, Look::Plain, true).clicked();
                    let field = Id::unique(("cue choice", id, place));
                    new = text_field(ui, field, choice, false);
                });
            });
            if gone {
                self.edit_cue(|cue| {
                    cue.remove_choice(id, place);
                    Ok(())
                });
            } else if let Some(new) = new {
                self.edit_cue(|cue| rename_choice(cue, id, place, new.trim()));
            }
        }
        if choices.is_empty() {
            self.limit_rows(ui, id, *limits);
        }
        let can = choices.len() < MOST_INPUTS;
        // A synth only knows numbers.
        if !is_synth {
            ui.add_enabled_ui(can, |ui| {
            let hint = "With choices, it is one of some words, such as Stone or Grass. Without any, it \
                        is a number";
            if ui.button("Add Choice").on_hover_text(hint).clicked() {
                self.edit_cue(|cue| {
                    cue.add_choice(id, "Choice");
                    Ok(())
                });
            }
        });
        }
        let example = match choices.get(1).or(choices.first()) {
            Some(choice) => format!("sound.set({name:?}, {choice:?})"),
            None => format!("sound.set({name:?}, 1.0)"),
        };
        ui.label(soft(format!("A script changes it with {example}.")));
    }

    /// The lowest and the highest number that a parameter can be.
    fn limit_rows(&mut self, ui: &mut Ui, id: u32, limits: Option<[f32; 2]>) {
        let was_on = limits.is_some();
        let mut on = was_on;
        let hint = "It stays between two numbers, and has a bar";
        check_row(ui, "Limits", NAMES, &mut on, was_on, hint);
        let mut new = on.then(|| limits.unwrap_or([0.0, 1.0]));
        if let Some(sides) = &mut new {
            for (name, side) in ["Lowest", "Highest"].into_iter().zip(0..) {
                wide_property(ui, name, NAMES, false, |ui| {
                    let other = sides[1 - side];
                    let range = match side {
                        0 => VALUE[0]..=other,
                        _ => other..=VALUE[1],
                    };
                    let drag = egui::DragValue::new(&mut sides[side]);
                    number_field(ui, None, 90.0, drag.speed(0.1).range(range));
                });
            }
        }
        if new != limits && new.is_none_or(|[low, high]| low < high) {
            self.edit_cue(|cue| {
                let kind = cue.node_mut(id).map(|node| &mut node.kind);
                if let Some(CueKind::Parameter { limits, value, .. }) = kind {
                    *limits = new;
                    if let Some([low, high]) = new {
                        *value = value.clamp(low, high);
                    }
                }
                Ok(())
            });
        }
    }

    fn cue_toolbar(&mut self, ui: &mut Ui) {
        let Some(id) = self.cues.shown else { return };
        let plays = self.hearing.previews(id);
        let editable = self.can_edit();
        bar(ui, 32.0, PANEL, 6.0, |ui| {
            let (icon, text) = match plays {
                true => (icons::STOP, "Stop"),
                false => (icons::PLAY, "Play"),
            };
            let play = wide_button(ui, icon, text, plays, 78.0);
            if play.on_hover_text(format!("{text}  Enter")).clicked() {
                self.listen_to_cue();
            }
            ui.add_enabled_ui(editable, |ui| {
                Popup::menu(&drop_button(ui, "Add Node")).show(|ui| {
                    tall_menu(ui, |ui| {
                        let mut group = "";
                        for (name, kind) in self.cue_palette() {
                            let facts = kind.facts();
                            if group != facts.group {
                                group = facts.group;
                                menu_title(ui, group);
                            }
                            if menu_item(ui, name, "", false, true) {
                                self.add_cue_node_somewhere(kind);
                            }
                        }
                        menu_line(ui);
                        if menu_item(ui, "Comment", "C", false, true) {
                            self.comment_cue_nodes();
                        }
                    });
                });
            });
            Popup::menu(&drop_button(ui, "View")).show(|ui| {
                if menu_item(ui, "Show Everything or What Is Selected", "F", false, true) {
                    self.fit_cue();
                }
                let on = self.cues.only_related;
                if menu_item(ui, "Hide Unrelated Nodes", "", on, true) {
                    self.cues.only_related = !on;
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let zoom = format!("{}%", (self.cue_zoom() * 100.0).round());
                let button = flat_button(ui, &zoom).on_hover_text("Back to 100%");
                if button.clicked() {
                    self.zoom_cue(1.0, None);
                }
                let width = ui.available_width().clamp(60.0, 150.0);
                search_for(ui, &mut self.cues.searches[0], width, "Find in graph");
            });
        });
    }

    /// Below the nodes: what is wrong with them, and what is heard.
    fn cue_messages(&mut self, ui: &mut Ui, problems: &[(u32, String)], open: usize) {
        for (node, text) in problems.iter().take(open) {
            let row = Row {
                icon: Some(icons::WARN),
                text,
                right: "Show",
                selected: false,
                dim: false,
                indent: 0.0,
            };
            if row.show(ui, 22.0, 10.0).clicked() {
                self.go_to_cue_node(*node);
            }
        }
        bar(ui, 26.0, PANEL, 10.0, |ui| {
            if problems.is_empty() {
                ui.label(soft("No problems"));
            } else {
                let (square, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                icons::WARN.paint(ui.painter(), square, WARNING);
                ui.add_space(4.0);
                let button = flat_button(ui, &count(problems.len(), "note"));
                if button.on_hover_text("Show or hide what is wrong").clicked() {
                    self.cues.show_problems = !self.cues.show_problems;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let heard = self.cues.shown.map(|id| self.heard_sounds(id));
                let names = heard.into_iter().flatten().filter_map(|id| {
                    let sound = self.document.sound(id)?;
                    Some(sound.name.clone())
                });
                let names: Vec<_> = names.collect();
                let (text, color) = match (&self.cues.note, names.as_slice()) {
                    (Some(note), _) if note.is_error => (note.text.clone(), HALT),
                    (_, [one]) => (format!("Playing {one}"), SOFT),
                    (_, [all @ .., last]) => {
                        (format!("Playing {} and {last}", all.join(", ")), SOFT)
                    }
                    (Some(note), []) => (note.text.clone(), BRIGHT),
                    (None, []) => {
                        let nodes = self.shown_cue().map_or(0, |(_, cue)| cue.nodes.len());
                        let id = self.cues.shown.unwrap_or(0);
                        let own = self.document.cue_parameters(id).len();
                        let text = match own {
                            0 => count(nodes, "node"),
                            _ => format!("{}, {}", count(nodes, "node"), count(own, "parameter")),
                        };
                        (text, SOFT)
                    }
                };
                let label = egui::Label::new(egui::RichText::new(&text).color(color)).truncate();
                ui.add(label).on_hover_text(text);
            });
        });
    }

    /// What can be added, with its names. A cue in a cue is a Sound too.
    pub fn cue_palette(&self) -> Vec<(&'static str, CueKind)> {
        if self.shown_cue().is_some_and(|(_, cue)| cue.is_synth()) {
            let own = SynthKind::all().into_iter().map(CueKind::Synth);
            let parameter = CueKind::Parameter {
                name: "Value".into(),
                choices: Vec::new(),
                value: 0.0,
                limits: Some([0.0, 1.0]),
            };
            let all = own.chain([parameter]);
            return all.map(|kind| (kind.facts().name, kind)).collect();
        }
        let mut all: Vec<_> = (CueKind::all().into_iter())
            .map(|kind| (kind.facts().name, kind))
            .collect();
        all.insert(1, ("Sound Cue", self.cue_in_cue()));
        all
    }

    fn cue_palette_panel(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        tabs(ui, &["Palette"], 0);
        bar(ui, 32.0, PANEL, 6.0, |ui| {
            let width = ui.available_width();
            search(ui, &mut self.cues.searches[1], width);
        });
        let editable = self.can_edit();
        let wanted = self.cues.searches[1].trim().to_lowercase();
        let mut kinds = self.cue_palette();
        kinds.retain(|(name, kind)| {
            is_found(kind, &wanted) || name.to_lowercase().contains(&wanted)
        });
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut group = "";
            for (name, kind) in &kinds {
                let facts = kind.facts();
                if group != facts.group {
                    group = facts.group;
                    let size = vec2(ui.available_width(), 22.0);
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    let place = rect.with_min_x(rect.left() + 10.0);
                    text_in(ui, place, Align::Min, group, font(12.5), SOFT);
                }
                let row = kind_row(ui, kind, name, false).interact(match editable {
                    true => Sense::click_and_drag(),
                    false => Sense::hover(),
                });
                if row.clicked() {
                    self.add_cue_node_somewhere(kind.clone());
                }
                row.dnd_set_drag_payload(kind.clone());
                if row.dragged()
                    && let Some(point) = ui.ctx().pointer_latest_pos()
                {
                    let layer = egui::LayerId::new(egui::Order::Tooltip, row.id);
                    let painter = ui.ctx().layer_painter(layer);
                    let place = point + vec2(14.0, 6.0);
                    let text = painter.layout_no_wrap(name.to_string(), bold(13.0), BRIGHT);
                    let area = Rect::from_min_size(place, text.size() + vec2(16.0, 6.0));
                    painter.rect_filled(area, 3.0, group_color(facts.group));
                    painter.galley(place + vec2(8.0, 3.0), text, BRIGHT);
                }
                let about = match *name {
                    "Sound Cue" => "Another Sound Cue, a synth or music of the assets",
                    _ => facts.about,
                };
                row.on_hover_text(format!(
                    "{about}. Click to add it, or drag it into the graph."
                ));
            }
            if kinds.is_empty() {
                empty(ui, "No node has that name.");
            }
        });
    }

    /// A cue that was chosen in the assets.
    pub fn cue_inspector(&mut self, ui: &mut Ui, id: u32, rename: bool) {
        let Some(known) = self.document.sound(id).cloned() else {
            return;
        };
        let mut new = (*known).clone();
        let field = Id::unique(("sound name", id));
        let name = asset_name(ui, known.icon(), &new.name, known.kind(), field, rename);
        if let Some(name) = name {
            new.name = name;
        }
        let plays = self.hearing.previews(id);
        section(ui, known.kind(), |ui| {
            let width = ui.available_width();
            if wide_button(ui, known.icon(), "Open", false, width).clicked() {
                self.sound_act(SoundAct::OpenCue(id));
            }
            ui.add_space(4.0);
            let (icon, text) = match plays {
                true => (icons::STOP, "Stop"),
                false => (icons::PLAY, "Play"),
            };
            if wide_button(ui, icon, text, false, width).clicked() {
                self.sound_act(SoundAct::Listen(id));
            }
            ui.add_space(4.0);
            let length = self.sound_length(id);
            wide_property(ui, "Length", 92.0, false, |ui| {
                let text = length.map_or("Endless".into(), |length| match length > 0.0 {
                    true => format!("At most {}", length_text(length)),
                    false => "Nothing is heard yet".into(),
                });
                ui.label(soft(text));
            });
            self.cue_rows(ui, &mut new, 92.0);
        });
        let parameters = self.document.cue_parameters(id).into_iter();
        let parameters: Vec<_> = parameters
            .filter_map(|parameter| match parameter {
                CueKind::Parameter {
                    name,
                    choices,
                    limits,
                    ..
                } => Some(match choices.is_empty() {
                    true => match limits {
                        Some([low, high]) => format!(
                            "{name}, a number from {} to {}",
                            short_number(low.into()),
                            short_number(high.into())
                        ),
                        None => format!("{name}, a number"),
                    },
                    false => format!("{name}: {}", choices.join(", ")),
                }),
                _ => None,
            })
            .collect();
        if !parameters.is_empty() {
            section(ui, "Parameters", |ui| {
                for text in parameters {
                    ui.label(soft(text));
                }
            });
        }
        self.sound_users(ui, id);
        if new != *known {
            self.sound_act(SoundAct::Change(new.into()));
        }
    }
}

fn choices_of(ui: &mut Ui, names: &[&str], chosen: usize) -> Option<usize> {
    choices(ui, names, Some(chosen))
}

fn rename_node(cue: &mut Cue, id: u32, name: &str) -> Result<(), String> {
    let other = cue.nodes.iter().find(|node| {
        let CueKind::Parameter { name: known, .. } = &node.kind else {
            return false;
        };
        node.id != id && word(known) == word(name)
    });
    let taken = other.is_some();
    let node = cue.node_mut(id).ok_or("There is no such node.")?;
    match &mut node.kind {
        CueKind::Parameter { .. } if taken => {
            return Err(format!("There already is a parameter called {name}."));
        }
        CueKind::Parameter { .. } if name.is_empty() => {
            return Err("A parameter needs a name.".into());
        }
        CueKind::Parameter { name: known, .. } => *known = name.into(),
        CueKind::Synth(SynthKind::Trigger { name: known }) => {
            if name.is_empty() {
                return Err("A trigger needs a name.".into());
            }
            *known = name.into();
        }
        _ => node.label = name.into(),
    }
    Ok(())
}

fn rename_choice(cue: &mut Cue, id: u32, place: usize, name: &str) -> Result<(), String> {
    let node = cue.node_mut(id).ok_or("There is no such node.")?;
    let CueKind::Parameter { choices, .. } = &mut node.kind else {
        return Ok(());
    };
    if name.is_empty() {
        return Err("A choice needs a name.".into());
    }
    if choices
        .iter()
        .enumerate()
        .any(|(other, known)| other != place && word(known) == word(name))
    {
        return Err(format!("There already is a choice called {name}."));
    }
    if let Some(known) = choices.get_mut(place) {
        *known = name.into();
    }
    Ok(())
}
