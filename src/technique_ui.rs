//! The Render tab: how the picture is made, and the techniques in groups, with what they cost.

use egui::{Align, Color32, Frame, Margin, Popup, Rect, Response, Sense, Ui, Vec2, pos2, vec2};

use crate::{
    editor::{Command, Editor, Page, Tab},
    editor_ui::{Technique, capitalized, preset_name, presets, technique, upscaler_name, why_not},
    settings::{PRESETS, Settings, TECHNIQUES},
    widgets::*,
};

/// Every technique once. A row for both kinds of lamp shadows is called `LAMPS`.
const GROUPS: [(&str, &[&str]); 6] = [
    (
        "Light",
        &[
            "sun",
            "lights",
            "sky",
            "gi",
            "demandprobes",
            "reflections",
            "subsurface",
        ],
    ),
    (
        "Shadows",
        &["shadows", "virtualshadows", LAMPS, "contactshadows", "gtao"],
    ),
    ("Air and Wind", &["volumetrics", "wind"]),
    (
        "Camera and Film",
        &["autoexposure", "depthoffield", "motionblur", "film"],
    ),
    (
        "Draw Less",
        &[
            "culling",
            "occlusion",
            "lod",
            "impostors",
            "clusters",
            "upscaling",
        ],
    ),
    (
        "Large Scenes",
        &[
            "virtualizedgeometry",
            "showclusters",
            "streaming",
            "virtualtexturing",
        ],
    ),
];
const LAMPS: &str = "lampshadows";
const EVERY_LAMP: &str = "manylights";
/// What only does something together with another one.
const NEEDS: [(&str, &str); 3] = [
    ("demandprobes", "gi"),
    ("virtualshadows", "shadows"),
    ("showclusters", "virtualizedgeometry"),
];
/// What to say about everything else while there is a path-traced picture.
pub const NOT_TRACED: &str = "Does nothing in Path Traced.";
/// What a path-traced picture has too.
const PATH_TRACED: [&str; 5] = ["sun", "lights", "sky", "autoexposure", "film"];

/// What is known about the speed of a technique, from docs/rendering-experiments.md,
/// docs/virtualized-geometry.md, docs/virtual-texturing.md and docs/research.
fn cost(name: &str) -> Option<(&'static str, Color32, &'static str)> {
    Some(match name {
        // Without them there is nothing to see, or nothing to measure.
        "sun" | "lights" | "sky" | "showclusters" => return None,
        "shadows" | "gtao" | "gi" | "wind" | LAMPS => (
            "Costs time",
            WARNING,
            "Measured on a Mac with an M1 Max: a frame takes longer with it.",
        ),
        "virtualtexturing" => (
            "Costs time",
            WARNING,
            "Measured on a Mac with an M1 Max: a frame takes longer, but it needs less graphics \
             memory.",
        ),
        "culling" | "lod" | "clusters" => (
            "Saves time",
            GO,
            "Measured on a Mac with an M1 Max: a frame is ready sooner with it.",
        ),
        "upscaling" => (
            "Saves time",
            GO,
            "Measured on a Mac with an M1 Max: a frame is ready sooner with it, as long as Drawn \
             at is below 100%.",
        ),
        "occlusion" => (
            "Saves time",
            GO,
            "Measured on a Mac with an M1 Max: in a large landscape, a frame is ready in about two \
             thirds of the time.",
        ),
        "virtualshadows" => (
            "Costs time",
            WARNING,
            "Measured on a Mac with an M1 Max: in a large landscape, a frame takes longer with it, \
             mostly while the camera moves or plants sway.",
        ),
        "impostors" => (
            "Saves time",
            GO,
            "Measured on a Mac with an M1 Max: a frame is ready sooner with it where there are \
             many plants.",
        ),
        "demandprobes" => (
            "Saves time",
            GO,
            "Measured on a Mac with an M1 Max: in a large landscape, a frame is ready sooner with \
             it. In small scenes, it hardly matters.",
        ),
        "contactshadows" | "volumetrics" | "autoexposure" | "film" => (
            "Same speed",
            DIM,
            "Measured on a Mac with an M1 Max: it takes less than one millisecond of a frame.",
        ),
        "virtualizedgeometry" => (
            "More memory",
            WARNING,
            "Measured on a Mac with an M1 Max: about as fast, but it needs clearly more graphics \
             memory.",
        ),
        _ => (
            "Not measured",
            DIM,
            "Its speed on a Mac with an M1 Max is not measured yet.",
        ),
    })
}

fn needed_by(name: &str) -> Option<&'static str> {
    let known = NEEDS.iter().find(|(child, _)| *child == name);
    known.map(|(_, needed)| *needed)
}

fn preset_named(name: &str) -> Settings {
    Settings::parse(name).expect("presets are known")
}

/// Which presets have a technique, in words.
fn presets_with(name: &str) -> String {
    let with: Vec<_> = PRESETS
        .iter()
        .filter(|(preset, _)| preset_named(preset).has(name))
        .map(|(preset, _)| capitalized(preset))
        .collect();
    match with.len() {
        0 => "Off in every preset.".into(),
        count if count == PRESETS.len() => "On in every preset.".into(),
        _ => format!("On in {}.", with.join(", ")),
    }
}

/// Everything there is to say about a technique, for when the mouse is over it.
fn explain(ui: &mut Ui, name: &str) {
    ui.set_max_width(300.0);
    let Technique {
        title, about, more, ..
    } = *technique(name);
    ui.label(egui::RichText::new(title).font(bold(NORMAL)).color(BRIGHT));
    ui.label(about);
    ui.label(soft(more));
    if let Some((_, _, why)) = cost(name) {
        ui.label(soft(why));
    }
    ui.label(soft(presets_with(name)));
}

/// A technique that is to be seen, and since when.
pub struct Pointed {
    name: &'static str,
    since: f32,
    /// It was brought into view.
    seen: bool,
}

impl Pointed {
    pub fn is_seen(&self) -> bool {
        self.seen
    }
}

/// How long it stays marked, in seconds.
const POINTED: f32 = 1.6;

impl Editor {
    /// Opens the Render tab at a technique, and marks it for a moment.
    pub fn show_technique(&mut self, name: &'static str) {
        self.tab = Tab::Render;
        self.pointed = Some(Pointed {
            name,
            since: self.seconds(),
            seen: false,
        });
    }

    fn set_technique(&mut self, name: &str, on: bool) {
        let place = TECHNIQUES.iter().position(|(known, _)| *known == name);
        if let Some(place) = place.filter(|_| self.settings.has(name) != on) {
            self.settings.toggle(place);
        }
    }

    pub fn render_tab(&mut self, ui: &mut Ui) {
        section(ui, "Picture", |ui| {
            property(ui, "Mode", false, |ui| self.mode_menu(ui));
            let base = capitalized(self.base_preset);
            let is_custom = self.settings.preset().is_none();
            // A path-traced picture looks the same with every preset and size.
            let used = !self.is_path_tracing();
            let reset = property_if(ui, used, "Quality", is_custom, |ui| {
                let name = preset_name(self.settings);
                Popup::menu(&drop_button(ui, &name))
                    .show(|ui| presets(ui, &mut self.settings, used));
                if is_custom {
                    let note = soft(format!("from {base}")).size(SMALL);
                    let note = ui.add(egui::Label::new(note).truncate());
                    note.on_hover_text(format!("Changed from {base}"));
                }
            });
            if reset {
                self.settings = self.base();
            }
        });
        if self.is_path_tracing() {
            self.path_sections(ui);
        }
        for (group, names) in GROUPS {
            let count = names.iter().filter(|name| self.is_working(name)).count();
            let summary = match count {
                _ if !names.iter().any(|name| self.is_used(name)) => "Not in Path Traced".into(),
                0 => "All off".into(),
                _ => format!("{count} of {} on", names.len()),
            };
            let pointed = self.pointed.as_ref().filter(|pointed| !pointed.seen);
            let section = Section {
                summary: &summary,
                always: true,
                open_now: pointed.is_some_and(|pointed| {
                    names.contains(&pointed.name)
                        || pointed.name == EVERY_LAMP && group == "Shadows"
                }),
                ..Section::new(group)
            };
            section.show(ui, |ui| {
                for name in names {
                    let mut searched = [*name].map(technique).map(words_of).concat();
                    if *name == LAMPS {
                        searched += &words_of(technique(EVERY_LAMP));
                    }
                    in_found_row(ui, name, &searched, |ui, words| {
                        ui.add_enabled_ui(self.is_used(name), |ui| match *name {
                            LAMPS => self.lamp_row(ui, words),
                            name => self.technique_row(ui, name, words),
                        });
                    });
                    if *name == "upscaling" {
                        self.scale_row(ui);
                    }
                }
            });
        }
        if is_searching(ui) {
            return;
        }
        Frame::new()
            .inner_margin(Margin::symmetric(8, 8))
            .show(ui, |ui| {
                if self.is_path_tracing() {
                    let text = "A path-traced picture only follows Sun, Lamps, Sky, \
                                Automatic exposure and Film look.";
                    ui.label(soft(text));
                    ui.add_space(6.0);
                }
                if ui.button("Render Settings…").clicked() {
                    self.commands.push(Command::ShowSettings(Page::Render));
                }
            });
    }

    /// True if a technique changes the picture in this mode.
    pub fn is_used(&self, name: &str) -> bool {
        !self.is_path_tracing() || PATH_TRACED.contains(&name)
    }

    /// True if a row of the Render tab is on and does something.
    fn is_working(&self, name: &str) -> bool {
        let is_on = self.has(name) || name == LAMPS && self.has(EVERY_LAMP);
        is_on && self.is_used(name) && needed_by(name).is_none_or(|needed| self.has(needed))
    }

    /// Marks a row for a moment if it is the one to be seen.
    fn point_at(&mut self, ui: &Ui, rect: Rect, names: &[&str]) {
        let now = self.seconds();
        let Some(pointed) = &mut self.pointed else {
            return;
        };
        if !names.contains(&pointed.name) {
            return;
        }
        let left = 1.0 - (now - pointed.since) / POINTED;
        // While its section is still opening, its place changes.
        if now - pointed.since < 0.4 {
            ui.scroll_to_rect(rect.expand(30.0), None);
        }
        pointed.seen = true;
        if left <= 0.0 {
            self.pointed = None;
            return;
        }
        let mark = rect.expand2(vec2(6.0, 0.0));
        let color = SELECTED.gamma_multiply(left.min(0.5) * 2.0);
        ui.painter().rect_filled(mark, 3.0, color);
        ui.ctx().request_repaint();
    }

    fn technique_row(&mut self, ui: &mut Ui, name: &'static str, words: &str) {
        let needed = needed_by(name);
        let is_missing = needed.is_some_and(|needed| !self.has(needed));
        let can = self.can(name);
        let row = ui.available_rect_before_wrap();
        let row = Rect::from_min_size(row.min, vec2(row.width(), 22.0));
        self.point_at(ui, row, &[name]);
        let size = vec2(ui.available_width(), 22.0);
        let (rect, about) = ui.allocate_exact_size(size, Sense::hover());
        let inner = rect.with_min_x(rect.left() + if needed.is_some() { 20.0 } else { 0.0 });
        let click = inner.with_max_x(rect.right() - 20.0);
        let id = ui.scope_id().with(("technique", name));
        let enabled = can && !is_missing;
        let sense = if enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.interact(click, id, sense);
        if response.clicked() {
            self.set_technique(name, !self.settings.has(name));
        }
        let on = self.has(name);
        let is_used = self.is_used(name);
        let color = if enabled && is_used { TEXT } else { DIM };
        let square =
            Rect::from_center_size(inner.left_center() + vec2(7.5, 0.0), Vec2::splat(15.0));
        let is_lit = enabled && is_used;
        paint_check(ui, id, square, on && enabled, is_lit, response.hovered());
        let title = technique(name).title;
        let title_width = {
            let painter = ui.painter();
            painter
                .layout_no_wrap(title.into(), font(NORMAL), color)
                .size()
                .x
        };
        let place = click.with_min_x(square.right() + 8.0);
        marked_text(ui, place, title, words, font(NORMAL), color);
        show_focus(ui, &response);
        let tag = match needed.filter(|_| is_missing) {
            _ if !is_used => None,
            Some(needed) => Some((format!("Needs {}", technique(needed).title), DIM)),
            // It can be switched off there, to draw at another size without it.
            None if name == "upscaling" && !self.has_metal_fx => Some(("Built-in".into(), GO)),
            None if !can => Some(("Not on this computer".into(), DIM)),
            None if name == "virtualizedgeometry" && !self.clusters_fit => {
                Some(("Scene too large".into(), WARNING))
            }
            None => cost(name).map(|(tag, color, _)| (tag.into(), color)),
        };
        if let Some((tag, color)) = tag {
            let place = place.with_min_x(place.left() + title_width + 8.0);
            if place.width() > 20.0 {
                text_in(ui, place, Align::Max, &tag, font(SMALL), color);
            }
        }
        let usual = self.base().has(name);
        if enabled && self.settings.has(name) != usual {
            let hint = format!("Back to {}", capitalized(self.base_preset));
            if back_arrow(ui, rect, name, &hint) {
                self.set_technique(name, usual);
            }
        }
        explain_row(&about.union(response), |ui| {
            explain(ui, name);
            if !is_used {
                ui.label(NOT_TRACED);
            }
            if name == "upscaling" {
                ui.label(upscaler_name(self.has_metal_fx));
            }
            if !can {
                ui.label(why_not(name));
            }
            if name == "virtualizedgeometry" && !self.clusters_fit {
                ui.label(
                    "This scene is too large for it, so whole meshes are drawn, as without it.",
                );
            }
        });
    }

    /// The size that upscaling starts from.
    fn scale_row(&mut self, ui: &mut Ui) {
        let used = self.is_used("upscaling") && self.settings.has("upscaling");
        let usual = self.base().scale;
        let is_changed = self.settings.scale != usual;
        if property_if(ui, used, "Drawn at", is_changed, |ui| self.scale(ui)) {
            self.settings.scale = usual;
        }
    }

    /// Both kinds of lamp shadows, of which only one is used.
    fn lamp_row(&mut self, ui: &mut Ui, words: &str) {
        let size = vec2(ui.available_width(), 26.0);
        let (rect, about) = ui.allocate_exact_size(size, Sense::hover());
        self.point_at(ui, rect, &[LAMPS, EVERY_LAMP]);
        let is_used = self.is_used(LAMPS);
        let shown = if self.has(EVERY_LAMP) {
            2
        } else {
            usize::from(self.has(LAMPS))
        };
        let label = rect.with_max_x(rect.left() + 94.0);
        let color = if is_used { TEXT } else { DIM };
        marked_text(ui, label, "Lamp shadows", words, font(NORMAL), color);
        let place = rect
            .with_min_x(label.right())
            .with_max_x(rect.right() - 20.0);
        let mut end = place.left();
        let clicked = inside(ui, place, |ui| {
            ui.horizontal_centered(|ui| {
                let clicked = tight_choices(ui, &["Off", "Two", "All"], Some(shown));
                end = ui.min_rect().right();
                clicked
            })
            .inner
        });
        match clicked {
            Some(2) if !self.can(EVERY_LAMP) => self.alert = Some(why_not(EVERY_LAMP).into()),
            Some(clicked) => {
                self.set_technique(LAMPS, clicked > 0);
                self.set_technique(EVERY_LAMP, clicked == 2);
            }
            None => {}
        }
        let name = if shown == 2 { EVERY_LAMP } else { LAMPS };
        if let Some((tag, color, _)) = cost(name).filter(|_| is_used) {
            let place = Rect::from_min_max(pos2(end + 6.0, rect.top()), place.max);
            if place.width() > 20.0 {
                text_in(ui, place, Align::Max, tag, font(SMALL), color);
            }
        }
        let base = self.base();
        let is_changed = [LAMPS, EVERY_LAMP]
            .iter()
            .any(|name| base.has(name) != self.settings.has(name));
        let hint = format!("Back to {}", capitalized(self.base_preset));
        if is_changed && back_arrow(ui, rect, LAMPS, &hint) {
            for name in [LAMPS, EVERY_LAMP] {
                self.set_technique(name, base.has(name));
            }
        }
        explain_row(&about, |ui| {
            explain(ui, LAMPS);
            ui.add_space(6.0);
            explain(ui, EVERY_LAMP);
            if !is_used {
                ui.label(NOT_TRACED);
            }
        });
    }
}

/// Shows more about a row while the mouse is over it, also if it is grayed out.
fn explain_row(row: &Response, content: impl FnOnce(&mut Ui)) {
    match row.enabled() {
        true => row.clone().on_hover_ui(content),
        false => row.clone().on_disabled_hover_ui(content),
    };
}

/// What a search finds a technique by.
fn words_of(technique: &Technique) -> String {
    format!("{} {} ", technique.title, technique.about)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Mode;

    #[test]
    fn every_technique_is_in_one_group() {
        let mut grouped: Vec<_> = GROUPS.iter().flat_map(|(_, names)| *names).collect();
        grouped.push(&EVERY_LAMP);
        for (name, _) in TECHNIQUES {
            let count = grouped.iter().filter(|known| **known == name).count();
            assert_eq!(count, 1, "{name}");
        }
        assert_eq!(grouped.len(), TECHNIQUES.len());
    }

    #[test]
    fn what_path_tracing_does_not_use_is_grayed_out() {
        let mut editor = Editor::new(None, None);
        assert!(editor.is_working("gtao") && editor.is_used("gtao"));
        editor.can_path_trace = true;
        editor.set_mode(Mode::PathTraced);
        for (name, _) in TECHNIQUES {
            assert_eq!(editor.is_used(name), PATH_TRACED.contains(name), "{name}");
        }
        assert!(editor.is_working("sun") && !editor.is_working("gtao"));
        // It is only gray, and still on in Realtime and Static.
        assert!(editor.settings.has("gtao"));
        editor.set_mode(Mode::Static);
        assert!(editor.is_working("gtao"));
    }

    #[test]
    fn one_change_does_not_lose_the_preset() {
        let mut editor = Editor::new(None, None);
        assert_eq!(editor.base_preset, "high");
        editor.set_technique("gi", false);
        editor.notice_preset();
        assert_eq!(
            (editor.settings.preset(), editor.base_preset),
            (None, "high")
        );
        editor.settings = editor.base();
        assert!(editor.settings.has("gi"));
        editor.settings = preset_named("low");
        editor.notice_preset();
        assert_eq!(editor.base_preset, "low");
        // Without knowing what it was, the one with the fewest differences.
        editor.set_technique("lod", false);
        assert_eq!(editor.settings.nearest_preset(), "low");
    }
}
