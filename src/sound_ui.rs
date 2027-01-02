//! How sounds look in the editor: their tiles with the waveform, the sections of the inspector, and
//! how far they reach in the scene.

use egui::{
    Align2, Color32, Id, Painter, Popup, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2,
};
use glam::{Mat4, Vec3, vec3};

use crate::{
    cues::DOPPLER,
    document::{LightType, Object, Shape},
    editor::{Command, Editor},
    editor_ui::{COMMAND, SOUND_FOLDER, count, label_at, tile},
    icons,
    material_editor::Asset,
    material_ui::asset_name,
    mixer::{PRIORITY, USUAL_PRIORITY},
    mixer_ui::{GroupRow, Users},
    sound_editor::SoundAct,
    sounds::{
        self, ANGLE, AROUND, Ambience, Attenuation, Curve, Echo, FALLOFF, Form, MOST_POINTS, PART,
        PITCH, REFLECTIONS, SIZE, SoundAsset, VOLUME, WAIT,
    },
    speakers::Facts,
    widgets::*,
};

/// The room for the names in the inspector.
const NAMES: f32 = 92.0;
const WAVE: Color32 = Color32::from_rgb(126, 178, 206);
/// Where a sound is as loud as it gets, and where it ends.
const INNER: Color32 = Color32::from_rgb(126, 190, 222);
const OUTER: Color32 = Color32::from_rgb(92, 128, 150);

/// The range for a bar.
pub fn limits([low, high]: [f32; 2]) -> std::ops::RangeInclusive<f32> {
    low..=high
}

#[allow(clippy::too_many_arguments)]
pub fn bar_row(
    ui: &mut Ui,
    name: &str,
    names: f32,
    value: &mut f32,
    usual: f32,
    range: [f32; 2],
    unit: &str,
    hint: &str,
) {
    let fine = range[1] > 1.0;
    let reset = wide_property(ui, name, names, *value != usual, |ui| {
        value_bar(ui, value, limits(range), fine, unit, Some(usual)).on_hover_text(hint);
    });
    if reset {
        *value = usual;
    }
}

pub fn check_row(ui: &mut Ui, name: &str, names: f32, on: &mut bool, usual: bool, hint: &str) {
    let reset = wide_property(ui, name, names, *on != usual, |ui| {
        check(ui, on, "").on_hover_text(hint);
    });
    if reset {
        *on = usual;
    }
}

/// The picture of a sound, with how far it is played.
pub fn paint_wave(painter: &Painter, rect: Rect, facts: &Facts, played: Option<f32>) {
    // A folder can have hundreds that are not in sight.
    if !painter.clip_rect().intersects(rect) {
        return;
    }
    let middle = rect.center().y;
    let columns = (rect.width() / 2.0).max(1.0) as usize;
    let part = played.map(|time| (time / facts.length.max(1e-3)).fract());
    for column in 0..columns {
        let place = |column: usize| column * facts.peaks.len() / columns;
        let peaks = &facts.peaks[place(column)..place(column + 1).max(place(column) + 1)];
        let loud = peaks.iter().copied().fold(0.0, f32::max);
        let height = (loud * rect.height() / 2.0).max(0.5);
        let x = rect.left() + column as f32 * 2.0 + 1.0;
        let is_over = part.is_some_and(|part| column as f32 / columns as f32 <= part);
        let color = if is_over { BRIGHT } else { WAVE };
        let line = Stroke::new(1.2, color);
        painter.vline(x, middle - height..=middle + height, line);
    }
}

fn play_look(plays: bool) -> (icons::Icon, &'static str) {
    match plays {
        true => (icons::STOP, "Stop"),
        false => (icons::PLAY, "Play"),
    }
}

/// The button that plays a sound, or stops it.
pub fn play_button(ui: &mut Ui, plays: bool, width: f32) -> Response {
    let (icon, text) = play_look(plays);
    wide_button(ui, icon, text, false, width)
}

/// The same in a toolbar, where it is lit while it plays. Returns true after a click.
pub fn play_tool(ui: &mut Ui, plays: bool) -> bool {
    let (icon, text) = play_look(plays);
    let button = wide_button(ui, icon, text, plays, 78.0);
    button.on_hover_text(format!("{text}  Enter")).clicked()
}

/// A line around something that is empty or waits.
pub fn dashed(painter: &Painter, rect: Rect, color: Color32) {
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    let line = Stroke::new(1.0, color);
    painter.extend(egui::Shape::dashed_line(&corners, line, 3.0, 3.0));
}

/// A curve from loud on the left to silent on the right. The points of a custom one can be dragged, added
/// and removed.
fn curve_view(ui: &mut Ui, attenuation: &mut Attenuation) {
    let size = vec2(ui.available_width(), 84.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter_at(rect.expand(4.0));
    painter.rect_filled(rect, 3.0, FIELD);
    let area = rect.shrink2(vec2(8.0, 8.0));
    let to = |[x, y]: [f32; 2]| {
        pos2(
            area.left() + x * area.width(),
            area.bottom() - y * area.height(),
        )
    };
    let from = |place: Pos2| {
        [
            ((place.x - area.left()) / area.width()).clamp(0.0, 1.0),
            ((area.bottom() - place.y) / area.height()).clamp(0.0, 1.0),
        ]
    };
    for part in [0.0, 0.5, 1.0] {
        painter.hline(area.x_range(), to([0.0, part]).y, Stroke::new(1.0, LINE));
    }
    let line = (0..=96).map(|step| {
        let part = step as f32 / 96.0;
        to([part, attenuation.curve.at(part, &attenuation.points)])
    });
    painter.add(egui::Shape::line(line.collect(), Stroke::new(1.8, INNER)));
    if attenuation.curve != Curve::Custom {
        return;
    }
    let points = &mut attenuation.points;
    let mut gone = None;
    for index in 0..points.len() {
        let square = Rect::from_center_size(to(points[index]), Vec2::splat(14.0));
        let id = response.id.with(("point", index));
        let handle = ui.interact(square, id, Sense::click_and_drag());
        if handle.dragged()
            && let Some(place) = handle.interact_pointer_pos()
        {
            let [x, y] = from(place);
            // It can't go past the ones beside it, and the first stays at the start.
            let low = index
                .checked_sub(1)
                .map_or(0.0, |last| points[last][0] + 0.01);
            let high = points.get(index + 1).map_or(1.0, |next| next[0] - 0.01);
            let x = if index == 0 {
                0.0
            } else {
                x.clamp(low.min(high), high)
            };
            points[index] = [x, y];
        }
        let is_end = index == 0 || index + 1 == points.len();
        if handle.secondary_clicked() && !is_end {
            gone = Some(index);
        }
        let lit = handle.hovered() || handle.dragged();
        let radius = if lit { 5.0 } else { 4.0 };
        painter.circle(to(points[index]), radius, BRIGHT, Stroke::new(1.0, GAP));
        handle.on_hover_text("Drag it. A right click removes it");
    }
    if let Some(index) = gone {
        points.remove(index);
    }
    if response.double_clicked()
        && points.len() < MOST_POINTS
        && let Some(place) = response.interact_pointer_pos()
    {
        let new = from(place);
        let index = points.partition_point(|point| point[0] < new[0]);
        let is_free =
            |other: Option<&[f32; 2]>| other.is_none_or(|other| (other[0] - new[0]).abs() > 0.01);
        if index > 0 && is_free(points.get(index)) && is_free(points.get(index - 1)) {
            points.insert(index, new);
        }
    }
    response.on_hover_text("Double click to add a point");
}

/// Everything that an attenuation has.
fn attenuation_rows(ui: &mut Ui, own: &mut Attenuation) {
    let usual = Attenuation::default();
    let reset = wide_property(ui, "Shape", NAMES, own.form != usual.form, |ui| {
        let known = Form::ALL.iter().find(|(_, form)| *form == own.form);
        let name = known.map_or("", |(name, _)| name);
        Popup::menu(&drop_button(ui, name)).show(|ui| {
            for (name, form) in Form::ALL {
                if menu_item(ui, name, "", form == own.form, true) {
                    own.form = form;
                }
            }
        });
    });
    if reset {
        own.form = usual.form;
    }
    let names: &[(&str, usize, &str)] = match own.form {
        Form::Sphere => &[("Radius", 0, "As loud as it gets up to here")],
        Form::Capsule => &[
            ("Radius", 0, "As loud as it gets up to here"),
            ("Half Height", 1, "From its middle to its upper end"),
        ],
        Form::Box => &[
            ("Half Width", 0, "From its middle to its right side"),
            ("Half Height", 1, "From its middle to its upper side"),
            ("Half Depth", 2, "From its middle to its front"),
        ],
        Form::Cone => &[("Radius", 0, "As loud as it gets up to here")],
    };
    for (name, axis, hint) in names {
        bar_row(
            ui,
            name,
            NAMES,
            &mut own.size[*axis],
            usual.size[*axis],
            SIZE,
            " m",
            hint,
        );
    }
    if own.form == Form::Cone {
        let hint =
            "How wide it is where it is loud, from its middle. It points where the object does";
        let [inner, outer] = &mut own.angles;
        bar_row(
            ui,
            "Inner Angle",
            NAMES,
            inner,
            usual.angles[0],
            ANGLE,
            "°",
            hint,
        );
        let hint = "Nothing is heard beside this";
        bar_row(
            ui,
            "Outer Angle",
            NAMES,
            outer,
            usual.angles[1],
            ANGLE,
            "°",
            hint,
        );
    }
    bar_row(
        ui,
        "Falloff",
        NAMES,
        &mut own.falloff,
        usual.falloff,
        FALLOFF,
        " m",
        "From the edge of its shape to where it can't be heard any more",
    );
    let reset = wide_property(ui, "Curve", NAMES, own.curve != usual.curve, |ui| {
        let known = Curve::ALL.iter().find(|(_, curve, _)| *curve == own.curve);
        let (name, _, about) = known.copied().unwrap_or(Curve::ALL[0]);
        let button = drop_button(ui, name).on_hover_text(about);
        Popup::menu(&button).show(|ui| {
            for (name, curve, _) in Curve::ALL {
                if menu_item(ui, name, "", curve == own.curve, true) {
                    own.curve = curve;
                }
            }
        });
    });
    if reset {
        own.curve = usual.curve;
    }
    if !is_searching(ui) {
        curve_view(ui, own);
    }
    check_row(
        ui,
        "Directional",
        NAMES,
        &mut own.directional,
        usual.directional,
        "It is heard from the side where it is",
    );
    bar_row(
        ui,
        "Air",
        NAMES,
        &mut own.air,
        usual.air,
        PART,
        "",
        "How much duller it gets with the distance",
    );
    bar_row(
        ui,
        "Walls",
        NAMES,
        &mut own.walls,
        usual.walls,
        PART,
        "",
        "How much quieter and duller it is behind something. 0 goes through everything",
    );
    bar_row(
        ui,
        "Echo",
        NAMES,
        &mut own.echo,
        usual.echo,
        PART,
        "",
        "How much of it the echo of a place gives back. A Post Process Volume has that echo",
    );
    bar_row(
        ui,
        "Doppler",
        NAMES,
        &mut own.doppler,
        usual.doppler,
        DOPPLER,
        "",
        "How much higher it gets while it comes closer, and lower while it goes away. 1 is as in the air",
    );
    check_row(
        ui,
        "Binaural",
        NAMES,
        &mut own.binaural,
        usual.binaural,
        "It comes from all around, also from above and behind. For headphones",
    );
    bar_row(
        ui,
        "Reflections",
        NAMES,
        &mut own.reflections,
        usual.reflections,
        REFLECTIONS,
        "",
        "How loud it comes back from the real walls of the scene while it plays. 1 is as in reality",
    );
}

/// The rows of a sound that plays around the camera.
fn ambience_rows(ui: &mut Ui, own: &mut Ambience) {
    let usual = Ambience::default();
    let [least, most] = &mut own.wait;
    let hint = "How long it waits at least until it plays again";
    bar_row(ui, "Wait", NAMES, least, usual.wait[0], WAIT, " s", hint);
    let hint = "How long it waits at most";
    bar_row(ui, "At Most", NAMES, most, usual.wait[1], WAIT, " s", hint);
    let [near, far] = &mut own.distance;
    let hint = "How far from the camera it is at least";
    bar_row(
        ui,
        "Nearest",
        NAMES,
        near,
        usual.distance[0],
        AROUND,
        " m",
        hint,
    );
    let hint = "How far from the camera it is at most. There it is about half as loud";
    bar_row(
        ui,
        "Farthest",
        NAMES,
        far,
        usual.distance[1],
        AROUND,
        " m",
        hint,
    );
    let hint = "How far above the camera it can be";
    bar_row(
        ui,
        "Above",
        NAMES,
        &mut own.above,
        usual.above,
        AROUND,
        " m",
        hint,
    );
}

/// How a place sounds, for the section of a volume.
pub fn echo_rows(ui: &mut Ui, echo: &mut Option<Echo>, outside: &mut Option<f32>) {
    property(ui, "Echo", false, |ui| {
        let mut on = echo.is_some();
        if check(ui, &mut on, "").changed() {
            *echo = on.then(Echo::default);
        }
        if let Some(echo) = echo {
            let known = Echo::PLACES.iter().find(|(_, place)| place == echo);
            let name = known.map_or("Your own", |(name, _)| name);
            Popup::menu(&drop_button(ui, name)).show(|ui| {
                for (name, place) in Echo::PLACES {
                    if menu_item(ui, name, "", *echo == place, true) {
                        *echo = place;
                    }
                }
            });
        }
    });
    if let Some(echo) = echo {
        let usual = Echo::default();
        number(
            ui,
            "Amount",
            &mut echo.amount,
            usual.amount,
            0.0..=1.0,
            false,
        );
        number(ui, "Size", &mut echo.size, usual.size, 0.0..=1.0, false);
        let range = 0.0..=1.0;
        number(
            ui,
            "Softness",
            &mut echo.softness,
            usual.softness,
            range,
            false,
        );
    }
    property(ui, "Muffles", false, |ui| {
        let mut on = outside.is_some();
        if check(ui, &mut on, "").changed() {
            *outside = on.then_some(0.7);
        }
        if let Some(outside) = outside {
            value_bar(ui, outside, limits(PART), false, "", None)
                .on_hover_text("How much its walls keep away of what is heard from outside");
        }
    });
}

impl Editor {
    /// A menu with all sounds. Returns what was chosen.
    pub fn choose_sound(
        &mut self,
        ui: &mut Ui,
        known: Option<u32>,
        objects: &[usize],
    ) -> Option<u32> {
        let name = known.and_then(|id| self.document.sound(id));
        let name = name.map_or("Choose…", |sound| &sound.name).to_string();
        let mut chosen = None;
        Popup::menu(&drop_button(ui, &name)).show(|ui| {
            tall_menu(ui, |ui| {
                for sound in &self.document.sounds {
                    if menu_item(ui, &sound.name, "", known == Some(sound.id), true) {
                        chosen = Some(sound.id);
                    }
                }
                if !self.document.sounds.is_empty() {
                    menu_line(ui);
                }
                let import = Command::Sound(SoundAct::Import(objects.to_vec()));
                self.item(ui, "Import Sound…", "", true, import);
            });
        });
        chosen
    }

    /// What an object plays.
    pub fn object_sound(&mut self, ui: &mut Ui, object: &mut Object) {
        let objects = self.selected.clone();
        let is_only_sound = object.shape == Shape::Sound;
        if !object.shape.can_sound() {
            return;
        }
        let Some(own) = &mut object.sound else {
            return;
        };
        let usual = sounds::ObjectSound::default();
        section(ui, "Sound", |ui| {
            wide_property(ui, "Sound", NAMES, false, |ui| {
                if let Some(id) = self.choose_sound(ui, own.sound, &objects) {
                    own.sound = Some(id);
                }
                if let Some(id) = own.sound {
                    let plays = self.hearing.previews(id);
                    let icon = if plays { icons::STOP } else { icons::PLAY };
                    if icon_button(ui, icon, "Listen to it", Look::Plain, true).clicked() {
                        self.sound_act(SoundAct::Listen(id));
                    }
                }
            });
            let of_sound = self.document.group_of(own.sound.unwrap_or(0), None);
            let groups = GroupRow {
                own: own.group,
                other: Some(("As the sound", of_sound)),
                users: Users::Objects(objects.clone()),
            };
            own.group = self.group_row(ui, NAMES, groups);
            let hint = "How much louder it is than in the assets";
            bar_row(
                ui,
                "Volume",
                NAMES,
                &mut own.volume,
                usual.volume,
                VOLUME,
                "",
                hint,
            );
            let hint = "2 is twice as fast, and an octave higher";
            bar_row(
                ui,
                "Pitch",
                NAMES,
                &mut own.pitch,
                usual.pitch,
                PITCH,
                "",
                hint,
            );
            let hint = "As soon as the scene plays. Otherwise it starts when the object breaks or explodes, \
                        or when a script says me.start_sound()";
            check_row(ui, "At Start", NAMES, &mut own.starts, usual.starts, hint);
            let hint = "Equally loud wherever the camera is, such as music";
            let everywhere = usual.everywhere;
            check_row(
                ui,
                "Everywhere",
                NAMES,
                &mut own.everywhere,
                everywhere,
                hint,
            );
            let hint = "Plays again and again in places around the camera, such as birds in a forest. \
                        Attenuation says where the camera has to be for that";
            let mut is_around = own.around.is_some();
            check_row(ui, "Around Camera", NAMES, &mut is_around, false, hint);
            if is_around != own.around.is_some() {
                own.around = is_around.then(Ambience::default);
            }
            if let Some(ambience) = &mut own.around {
                ambience_rows(ui, ambience);
            }
            if !is_only_sound && !is_searching(ui) && ui.button("Remove").clicked() {
                self.sound_act(SoundAct::Remove(objects.clone()));
            }
        });
        if own.everywhere {
            return;
        }
        section(ui, "Attenuation", |ui| {
            let shared = own.shared.and_then(|id| self.document.attenuation(id));
            let shared = shared.cloned();
            wide_property(ui, "Settings", NAMES, false, |ui| {
                let name = shared.as_ref().map_or("Its own", |shared| &shared.name);
                let button = drop_button(ui, name);
                let button = button.on_hover_text("Several sounds can share an Attenuation");
                Popup::menu(&button).show(|ui| {
                    if menu_item(ui, "Its own", "", own.shared.is_none(), true) {
                        own.shared = None;
                    }
                    for known in &self.document.attenuations {
                        let chosen = own.shared == Some(known.id);
                        if menu_item(ui, &known.name, "", chosen, true) {
                            own.shared = Some(known.id);
                        }
                    }
                    menu_line(ui);
                    let new = Command::Sound(SoundAct::NewAttenuation(objects.clone()));
                    self.item(ui, "New Attenuation from This", "", true, new);
                });
            });
            match shared {
                Some(shared) => {
                    ui.label(soft(format!(
                        "Up to {} m. It is changed in the assets, for all that use it.",
                        short_number(shared.settings.reach().into())
                    )));
                    if ui.button("Show in Assets").clicked() {
                        self.choose(Asset::Attenuation(shared.id));
                    }
                }
                None => attenuation_rows(ui, &mut own.attenuation),
            }
        });
    }

    /// The button that gives an object a sound.
    pub fn add_sound_button(&mut self, ui: &mut Ui, object: &Object) {
        if object.sound.is_some() || !object.shape.can_sound() || is_searching(ui) {
            return;
        }
        let objects = self.selected.clone();
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 12,
                right: 12,
                top: 0,
                bottom: 8,
            })
            .show(ui, |ui| {
                let width = ui.available_width();
                let button = wide_button(ui, icons::SOUND, "Add Sound", false, width);
                let button = button.on_hover_text("A sound that comes from this object");
                Popup::menu(&button).show(|ui| {
                    ui.set_width(width.max(180.0));
                    tall_menu(ui, |ui| {
                        for sound in self.document.sounds.clone() {
                            if menu_item(ui, &sound.name, "", false, true) {
                                let id = Some(sound.id);
                                self.sound_act(SoundAct::Give(objects.clone(), id));
                            }
                        }
                        if !self.document.sounds.is_empty() {
                            menu_line(ui);
                        }
                        let import = Command::Sound(SoundAct::Import(objects.clone()));
                        self.item(ui, "Import Sound…", "", true, import);
                    });
                });
            });
    }

    /// A sound that was chosen in the assets.
    pub fn sound_inspector(&mut self, ui: &mut Ui, id: u32, rename: bool) {
        let Some(known) = self.document.sound(id).cloned() else {
            return;
        };
        if !known.has_file() {
            return self.cue_inspector(ui, id, rename);
        }
        let mut sound = (*known).clone();
        let field = Id::unique(("sound name", id));
        let name = asset_name(ui, icons::SOUND, &sound.name, "Sound", field, rename);
        if let Some(name) = name {
            sound.name = name;
        }
        let facts = self.sound_facts.get(&sound.file).cloned();
        let plays = self.hearing.previews(id);
        let size = vec2(ui.available_width(), 96.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let rect = rect.shrink2(vec2(12.0, 6.0));
        ui.painter().rect_filled(rect, 3.0, FIELD);
        if let Some(Ok(facts)) = &facts {
            let played = self.hearing.preview_time().filter(|_| plays);
            paint_wave(ui.painter(), rect.shrink(6.0), facts, played);
        }
        let hint = if plays { "Stop" } else { "Listen to it" };
        if response.on_hover_text(hint).clicked() {
            self.sound_act(SoundAct::Listen(id));
        }
        section(ui, "Sound", |ui| {
            let width = ui.available_width();
            if play_button(ui, plays, width).clicked() {
                self.sound_act(SoundAct::Listen(id));
            }
            ui.add_space(4.0);
            wide_property(ui, "File", NAMES, false, |ui| {
                let name = sound.file.file_name().unwrap_or_default();
                let label = egui::Label::new(soft(name.to_string_lossy())).truncate();
                ui.add(label)
                    .on_hover_text(sound.file.display().to_string());
            });
            match &facts {
                Some(Ok(facts)) => {
                    wide_property(ui, "Length", NAMES, false, |ui| {
                        ui.label(soft(length_text(facts.length)));
                    });
                }
                Some(Err(_)) => {
                    ui.label(soft("The file could not be read."));
                }
                None => {}
            }
            let groups = GroupRow {
                own: sound.group,
                other: None,
                users: Users::Sound(id),
            };
            sound.group = self.group_row(ui, NAMES, groups);
            let hint = "1 is as loud as the file";
            bar_row(
                ui,
                "Volume",
                NAMES,
                &mut sound.volume,
                1.0,
                VOLUME,
                "",
                hint,
            );
            let hint = "2 is twice as fast, and an octave higher";
            bar_row(ui, "Pitch", NAMES, &mut sound.pitch, 1.0, PITCH, "", hint);
            let hint = "Which sounds are left out when a group of the Mixer is full. Those with 10 stay \
                        the longest";
            let usual = USUAL_PRIORITY;
            bar_row(
                ui,
                "Priority",
                NAMES,
                &mut sound.priority,
                usual,
                PRIORITY,
                "",
                hint,
            );
            let hint = "It starts again when it is over, without a gap";
            check_row(ui, "Loop", NAMES, &mut sound.repeats, false, hint);
            let hint = "It is read from the disk while it plays. Good for music and other long \
                        sounds, which would take much memory";
            let usual = sound.streams;
            check_row(ui, "Streams", NAMES, &mut sound.streams, usual, hint);
            let hint = "It goes on while the game is paused, such as music";
            check_row(
                ui,
                "In Pause",
                NAMES,
                &mut sound.plays_in_pause,
                false,
                hint,
            );
            self.attenuation_row(ui, NAMES, &mut sound);
        });
        self.sound_users(ui, id);
        if sound != *known {
            self.sound_act(SoundAct::Change(sound.into()));
        }
    }

    /// Chooses how a sound gets quieter when a script plays it in a place.
    pub fn attenuation_row(&self, ui: &mut Ui, names: f32, sound: &mut SoundAsset) {
        wide_property(ui, "Attenuation", names, false, |ui| {
            let shared = sound
                .attenuation
                .and_then(|id| self.document.attenuation(id));
            let name = shared.map_or("Usual", |shared| &shared.name);
            let button = drop_button(ui, name);
            let hint = "How it gets quieter when a script plays it in a place, and what objects \
                        start with";
            Popup::menu(&button.on_hover_text(hint)).show(|ui| {
                if menu_item(ui, "Usual", "", sound.attenuation.is_none(), true) {
                    sound.attenuation = None;
                }
                for known in &self.document.attenuations {
                    let chosen = sound.attenuation == Some(known.id);
                    if menu_item(ui, &known.name, "", chosen, true) {
                        sound.attenuation = Some(known.id);
                    }
                }
            });
        });
    }

    pub fn sound_users(&self, ui: &mut Ui, id: u32) {
        section(ui, "Used By", |ui| {
            let users = self.document.players(id).count();
            let cues: Vec<_> = self.document.cues_with(id).collect();
            ui.label(soft(count(users, "object")));
            if !cues.is_empty() {
                ui.label(soft(format!("In {}", cues.join(", "))));
            }
            if users == 0 && cues.is_empty() {
                ui.label(soft(
                    "Drag it from the assets into the scene or onto an object. Scripts play it with \
                     its name.",
                ));
            }
        });
    }

    /// An attenuation that was chosen in the assets.
    pub fn attenuation_inspector(&mut self, ui: &mut Ui, id: u32, rename: bool) {
        let Some(known) = self.document.attenuation(id).cloned() else {
            return;
        };
        let mut new = (*known).clone();
        let field = Id::unique(("attenuation name", id));
        let name = asset_name(ui, icons::REACH, &new.name, "Attenuation", field, rename);
        if let Some(name) = name {
            new.name = name;
        }
        section(ui, "Attenuation", |ui| {
            attenuation_rows(ui, &mut new.settings);
        });
        section(ui, "Used By", |ui| {
            let users: Vec<_> = self.document.attenuated(id).collect();
            let text = match users.is_empty() {
                true => "Nothing. Drag it from the assets onto an object with a sound.".into(),
                false => users.join(", "),
            };
            ui.label(soft(text));
        });
        if new != *known {
            self.sound_act(SoundAct::ChangeAttenuation(new.into()));
        }
    }

    /// The sounds and attenuations in the assets.
    pub fn sound_tiles(&mut self, ui: &mut Ui, found: &dyn Fn(&str) -> bool) {
        if self.example.is_some() {
            return;
        }
        let own = self.seen_asset_folder();
        if !matches!(self.folder, 0 | SOUND_FOLDER) && own.is_none() {
            return;
        }
        let editable = self.can_edit();
        let mut sounds = self.document.sounds.clone();
        sounds.retain(|known| (own.is_none() || known.folder == own) && found(&known.name));
        sounds.sort_by_key(|known| known.name.to_lowercase());
        for sound in &sounds {
            let (id, asset) = (sound.id, Asset::Sound(sound.id));
            let is_cue = !sound.has_file();
            let facts = match is_cue {
                true => None,
                false => self.sound_facts.get(&sound.file).cloned(),
            };
            let icon = match &facts {
                _ if is_cue => Some(sound.icon()),
                Some(Ok(_)) => None,
                Some(Err(_)) => Some(icons::WARN),
                None => Some(icons::SOUND),
            };
            let response = tile(ui, &sound.name, icon, true);
            let picture = response.rect.with_max_y(response.rect.bottom() - 22.0);
            let plays = self.hearing.previews(id);
            if let Some(Ok(facts)) = &facts {
                let played = self.hearing.preview_time().filter(|_| plays);
                paint_wave(ui.painter(), picture.shrink(6.0), facts, played);
            }
            let round = Rect::from_center_size(picture.center(), Vec2::splat(26.0));
            let button = ui.interact(round, response.id.with("listen"), Sense::click());
            if plays || response.hovered() || button.hovered() {
                let fill = if button.hovered() { ACCENT } else { BAR };
                ui.painter().circle_filled(round.center(), 13.0, fill);
                let icon = if plays { icons::STOP } else { icons::PLAY };
                icon.paint(ui.painter(), round.shrink(7.0), BRIGHT);
            }
            if is_cue && response.double_clicked() && !button.hovered() {
                self.sound_act(SoundAct::OpenCue(id));
            } else if button.clicked() || response.double_clicked() {
                self.sound_act(SoundAct::Listen(id));
            }
            self.tile_of(ui, &response, asset);
            let icon = sound.icon();
            self.show_dragged(ui, &response, icon);
            response.context_menu(|ui| {
                if is_cue {
                    let open = Command::Sound(SoundAct::OpenCue(id));
                    self.item(ui, "Open", "", true, open);
                }
                let text = if plays { "Stop" } else { "Play" };
                let listen = Command::Sound(SoundAct::Listen(id));
                self.item(ui, text, "", true, listen);
                let place = Command::Sound(SoundAct::Place(id, None));
                self.item(ui, "Add to the Scene", "", editable, place);
                let cue = Command::Sound(SoundAct::NewCue(vec![id]));
                self.item(ui, "New Sound Cue with It", "", editable, cue);
                menu_line(ui);
                let copy = Command::Sound(SoundAct::Duplicate(id));
                self.item(ui, "Duplicate", &format!("{COMMAND}D"), editable, copy);
                self.item(ui, "Rename", "F2", editable, Command::Rename);
                self.asset_folder_menu(ui, asset, editable);
                let delete = Command::Sound(SoundAct::Delete(id));
                self.item(ui, "Delete", "Delete", editable, delete);
            });
            let length = match &facts {
                _ if is_cue => match sound.kind() {
                    "Music" => ", music. Double click to open it".into(),
                    "Synth" => ", a synth. Double click to open it".into(),
                    _ => ", a Sound Cue. Double click to open it".into(),
                },
                Some(Ok(facts)) => format!(", {}", length_text(facts.length)),
                Some(Err(_)) => ", which could not be read".into(),
                None => String::new(),
            };
            response.on_hover_text(format!(
                "{}{length}\nDrag it into the scene or onto an object",
                sound.name
            ));
        }
        let mut others = self.document.attenuations.clone();
        others.retain(|known| (own.is_none() || known.folder == own) && found(&known.name));
        others.sort_by_key(|known| known.name.to_lowercase());
        for known in &others {
            let (id, asset) = (known.id, Asset::Attenuation(known.id));
            let response = tile(ui, &known.name, Some(icons::REACH), true);
            self.tile_of(ui, &response, asset);
            self.show_dragged(ui, &response, icons::REACH);
            response.context_menu(|ui| {
                let copy = Command::Sound(SoundAct::DuplicateAttenuation(id));
                self.item(ui, "Duplicate", &format!("{COMMAND}D"), editable, copy);
                self.item(ui, "Rename", "F2", editable, Command::Rename);
                self.asset_folder_menu(ui, asset, editable);
                let delete = Command::Sound(SoundAct::DeleteAttenuation(id));
                self.item(ui, "Delete", "Delete", editable, delete);
            });
            response.on_hover_text(format!(
                "{}\nHow sounds get quieter with the distance. Drag it onto an object with a sound",
                known.name
            ));
        }
    }

    fn show_dragged(&self, ui: &Ui, response: &Response, icon: icons::Icon) {
        if response.dragged()
            && let Some(point) = ui.ctx().pointer_latest_pos()
        {
            let layer = egui::LayerId::new(egui::Order::Tooltip, response.id);
            let square = Rect::from_center_size(point, Vec2::splat(28.0));
            icon.paint(&ui.ctx().layer_painter(layer), square, Color32::WHITE);
        }
    }

    /// Lets go of a sound or an attenuation over the scene. Returns true if it was one.
    pub fn drop_sound(&mut self, ui: &Ui, response: &Response, point: Pos2) -> bool {
        let fits = |asset: &Asset| matches!(asset, Asset::Sound(_) | Asset::Attenuation(_));
        let hovered = response.dnd_hover_payload::<Asset>();
        let Some(asset) = hovered.filter(|asset| fits(asset)) else {
            return false;
        };
        let target = self.pick(point).filter(|&index| {
            let object = &self.document.objects[index];
            // A sound that falls on the floor lies there, instead of becoming a part of it.
            let is_ground =
                matches!(object.shape, Shape::Plane | Shape::Terrain) || !object.shape.can_sound();
            match *asset {
                Asset::Sound(_) => !is_ground,
                _ => object.sound.is_some(),
            }
        });
        let text = match (target, *asset) {
            (Some(index), Asset::Sound(_)) => {
                format!("{} plays it", self.document.objects[index].name)
            }
            (Some(index), _) => format!("Use it for {}", self.document.objects[index].name),
            (None, Asset::Sound(_)) => "Add it here".into(),
            (None, _) => "Drop it on an object with a sound".into(),
        };
        if let Some(line) = target.and_then(|index| self.outline(&self.document.objects[index])) {
            let painter = ui.painter_at(response.rect);
            painter.add(egui::Shape::closed_line(line, Stroke::new(2.0, FOCUS)));
        }
        label_at(ui, point + vec2(28.0, 14.0), Align2::LEFT_TOP, &text);
        if response.dnd_release_payload::<Asset>().is_some() {
            match (*asset, target) {
                (Asset::Sound(id), Some(index)) => {
                    self.sound_act(SoundAct::Give(vec![index], Some(id)));
                    self.commands.push(Command::Select(Some(index)));
                }
                (Asset::Sound(id), None) => {
                    self.sound_act(SoundAct::Place(id, Some(point)));
                }
                (Asset::Attenuation(id), Some(index)) => {
                    self.sound_act(SoundAct::Share(vec![index], Some(id)));
                    self.commands.push(Command::Select(Some(index)));
                }
                _ => {}
            }
        }
        true
    }

    /// The icons of sounds over the scene, and how far the selected ones reach.
    pub fn paint_sounds(&self, painter: &Painter) {
        for &index in self.selected.iter().take(50) {
            let Some(object) = self.document.objects.get(index) else {
                continue;
            };
            let own = object.sound.as_ref();
            let attenuation = own.and_then(|own| self.document.attenuation_of(own));
            if let Some(attenuation) = attenuation.filter(|_| self.is_shown(index)) {
                let (_, turn, place) = self.shown_transform(object).to_scale_rotation_translation();
                let place = Mat4::from_rotation_translation(turn, place);
                self.paint_reach(painter, attenuation, place);
            }
        }
        for (index, center) in self.sound_icons() {
            let color = match self.selected.contains(&index) {
                true => OUTLINE,
                false => Color32::from_rgb(228, 230, 232),
            };
            painter.circle_filled(center, 12.0, Color32::from_black_alpha(110));
            let square = Rect::from_center_size(center, Vec2::splat(17.0));
            let icon = match self.document.objects[index].shape {
                Shape::Lamp => icons::LAMP,
                _ => icons::SOUND,
            };
            icon.paint(painter, square, color);
        }
    }

    /// Which way the selected lamps shine, and how far.
    pub fn paint_lamps(&self, painter: &Painter) {
        for &index in self.selected.iter().take(50) {
            let object = self.document.objects.get(index);
            let object = object.filter(|object| {
                object.shape == Shape::Lamp
                    && object.light_type != LightType::Point
                    && self.is_shown(index)
            });
            let Some(object) = object else { continue };
            let (scale, turn, place) = self.shown_transform(object).to_scale_rotation_translation();
            let place = Mat4::from_rotation_translation(turn, place);
            let line = |points: &[Vec3], color| self.paint_line(painter, place, points, color);
            if object.light_type == LightType::Rectangle {
                let (x, y) = (Vec3::X * scale.x * 0.5, Vec3::Y * scale.y * 0.5);
                line(&[-x - y, x - y, x + y, y - x, -x - y], OUTER);
                line(&[Vec3::ZERO, Vec3::NEG_Z * scale.x.max(scale.y)], OUTER);
                continue;
            }
            let full = object.cone_angle * (1.0 - object.cone_softness);
            for (angle, color) in [(object.cone_angle, OUTER), (full, INNER)] {
                let (sin, cos) = (angle * 0.5).to_radians().sin_cos();
                let (middle, wide) = (Vec3::NEG_Z * cos * object.reach, sin * object.reach);
                line(&arc(middle, Vec3::X * wide, Vec3::Y * wide, 1.0), color);
                for side in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y] {
                    line(&[Vec3::ZERO, middle + side * wide], color);
                }
            }
        }
    }

    fn paint_line(&self, painter: &Painter, place: Mat4, points: &[Vec3], color: Color32) {
        for ends in points.windows(2) {
            let [a, b] = [ends[0], ends[1]].map(|point| place.transform_point3(point));
            if let Some(line) = self.viewport.line(a, b) {
                painter.line_segment(line, Stroke::new(1.3, color));
            }
        }
    }

    fn paint_reach(&self, painter: &Painter, attenuation: &Attenuation, place: Mat4) {
        let line = |points: &[Vec3], color| self.paint_line(painter, place, points, color);
        let [x, y, z] = attenuation.size;
        for (more, color) in [(attenuation.falloff, OUTER), (0.0, INNER)] {
            match attenuation.form {
                Form::Sphere => {
                    for [a, b] in [[Vec3::X, Vec3::Y], [Vec3::X, Vec3::Z], [Vec3::Y, Vec3::Z]] {
                        line(&arc(Vec3::ZERO, a * (x + more), b * (x + more), 1.0), color);
                    }
                }
                Form::Capsule => {
                    let (radius, end) = (x + more, Vec3::Y * (y - x).max(0.0));
                    for side in [Vec3::X, Vec3::Z] {
                        let (out, up) = (side * radius, Vec3::Y * radius);
                        line(&arc(end, out, up, 0.5), color);
                        line(&arc(-end, out, -up, 0.5), color);
                        line(&[end + out, out - end], color);
                        line(&[end - out, -out - end], color);
                    }
                    for middle in [end, -end] {
                        let (a, b) = (Vec3::X * radius, Vec3::Z * radius);
                        line(&arc(middle, a, b, 1.0), color);
                    }
                }
                Form::Box => {
                    let half = vec3(x, y, z) + more;
                    let corner = |index: usize| {
                        let side = |axis: usize| if index >> axis & 1 == 0 { -1.0 } else { 1.0 };
                        half * vec3(side(0), side(1), side(2))
                    };
                    for from in 0..8 {
                        for to in [1, 2, 4].map(|side| from | side) {
                            if to != from {
                                line(&[corner(from), corner(to)], color);
                            }
                        }
                    }
                }
                Form::Cone => {
                    // Both angles reach all the way. The first is loud, and the other silent.
                    let angle = attenuation.angles[usize::from(more > 0.0)].to_radians();
                    let (sin, cos) = angle.sin_cos();
                    let long = x + attenuation.falloff;
                    let (middle, wide) = (Vec3::NEG_Z * cos * long, sin * long);
                    line(&arc(middle, Vec3::X * wide, Vec3::Y * wide, 1.0), color);
                    for side in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y] {
                        line(&[Vec3::ZERO, middle + side * wide], color);
                    }
                }
            }
        }
    }
}

/// A part of an ellipse around a middle, from `a` past `b`.
fn arc(middle: Vec3, a: Vec3, b: Vec3, part: f32) -> Vec<Vec3> {
    let steps = (48.0 * part) as usize;
    let points = (0..=steps).map(|step| {
        let angle = step as f32 / 48.0 * std::f32::consts::TAU;
        middle + a * angle.cos() + b * angle.sin()
    });
    points.collect()
}

pub fn length_text(seconds: f32) -> String {
    match seconds {
        ..60.0 => format!("{} s", short_number(seconds.into())),
        _ => format!("{}:{:02} min", seconds as u32 / 60, seconds as u32 % 60),
    }
}

#[cfg(test)]
mod tests {
    use egui::{Event, PointerButton};

    use super::*;

    struct Window {
        context: egui::Context,
        attenuation: Attenuation,
        time: f64,
    }

    impl Window {
        /// Draws a curve that is 216 points wide and 84 high, and where its points can be.
        fn draw(&mut self, events: Vec<Event>) {
            self.time += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(216.0, 300.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut output = self.context.run_ui(input, |ui| {
                curve_view(ui, &mut self.attenuation);
            });
            output.textures_delta.clear();
        }

        fn at([x, y]: [f32; 2]) -> Pos2 {
            pos2(8.0 + x * 200.0, 76.0 - y * 68.0)
        }

        fn press(&mut self, at: Pos2, button: PointerButton, pressed: bool) {
            let press = Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: Default::default(),
            };
            self.draw(vec![Event::PointerMoved(at), press]);
        }
    }

    #[test]
    fn the_points_of_a_curve_are_dragged_added_and_removed() {
        let mut window = Window {
            context: egui::Context::default(),
            attenuation: Attenuation {
                curve: Curve::Custom,
                ..Attenuation::default()
            },
            time: 0.0,
        };
        window.draw(Vec::new());
        // Long enough for the hints to show up, on the curve and on a point.
        for place in [[0.2, 0.3], [0.5, 0.5], [0.0, 1.0]] {
            window.draw(vec![Event::PointerMoved(Window::at(place))]);
            for _ in 0..20 {
                window.draw(Vec::new());
            }
        }
        let (from, to) = (Window::at([0.5, 0.5]), Window::at([0.3, 0.1]));
        window.press(from, PointerButton::Primary, true);
        for step in 1..=4 {
            let at = from + (to - from) * (step as f32 / 4.0);
            window.draw(vec![Event::PointerMoved(at)]);
        }
        window.press(to, PointerButton::Primary, false);
        let [x, y] = window.attenuation.points[1];
        assert!((x - 0.3).abs() < 0.02 && (y - 0.1).abs() < 0.02, "{x} {y}");
        // It stays between the others.
        window.press(to, PointerButton::Primary, true);
        for x in [0.6, 2.0] {
            window.draw(vec![Event::PointerMoved(Window::at([x, 0.5]))]);
        }
        window.press(Window::at([2.0, 0.5]), PointerButton::Primary, false);
        assert!(window.attenuation.points[1][0] < 1.0);
        assert!(window.attenuation.check().is_ok());
        for pressed in [true, false, true, false] {
            window.press(Window::at([0.4, 0.2]), PointerButton::Primary, pressed);
        }
        assert_eq!(window.attenuation.points.len(), 4);
        let [x, _] = window.attenuation.points[1];
        assert!((x - 0.4).abs() < 0.02, "{x}");
        window.draw(Vec::new());
        for pressed in [true, false] {
            window.press(Window::at([0.4, 0.2]), PointerButton::Secondary, pressed);
        }
        assert_eq!(window.attenuation.points.len(), 3);
    }
}
