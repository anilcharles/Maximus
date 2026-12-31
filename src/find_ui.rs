//! The window that finds objects, the commands of all menus, and render techniques by their name.

use egui::{
    Align, Align2, Color32, EventFilter, Id, Key, Margin, Modal, Rect, ScrollArea, Sense, Stroke,
    TextEdit, Ui, Vec2, vec2,
};

use crate::{
    editor::{Command, Editor, Tab},
    editor_ui::{COMMAND, EXPLAINED, shape_icon},
    icons::{self, Icon},
    material_editor::Act,
    widgets::*,
};

/// What is typed, and which of the results is chosen.
#[derive(Default)]
pub struct Finder {
    text: String,
    at: usize,
}

/// How many of each kind are listed at most.
const MOST: usize = 8;
/// Listed before anything is typed.
const USUAL: [&str; 5] = [
    "Play",
    "Render Queue…",
    "Import 3D Model…",
    "Show or Hide the Bottom Panel",
    "Start Screen",
];

#[derive(Clone, PartialEq, Debug)]
enum Goal {
    Object(usize),
    /// Where it is in the list of all menus.
    Entry(usize),
    Technique(&'static str),
}

struct Hit {
    goal: Goal,
    icon: Option<Icon>,
    name: String,
    /// What it is or where it is.
    about: String,
    keys: String,
}

struct Group {
    name: &'static str,
    best: u32,
    hits: Vec<Hit>,
}

/// How well a name fits what is typed, from 0 for not at all. Both are in lower case.
fn fit(name: &str, about: &str, words: &str) -> u32 {
    let (name, about) = (name.to_lowercase(), about.to_lowercase());
    if name.starts_with(words) {
        4
    } else if name.split_whitespace().any(|word| word.starts_with(words)) {
        3
    } else if name.contains(words) {
        2
    } else {
        let has = |word: &str| name.contains(word) || about.contains(word);
        u32::from(words.split_whitespace().all(has))
    }
}

impl Editor {
    /// The field in the toolbar that opens the window. Returns true if it was clicked.
    pub fn find_button(&self, ui: &mut Ui, width: f32) -> bool {
        let (rect, response) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click());
        let lit = response.hovered();
        let edge = if lit { EDGE } else { LINE };
        let line = Stroke::new(1.0, edge);
        let inside = egui::StrokeKind::Inside;
        ui.painter().rect(rect, 3.0, FIELD, line, inside);
        let middle = rect.left_center() + vec2(14.0, 0.0);
        let color = if lit { TEXT } else { SOFT };
        let square = Rect::from_center_size(middle, Vec2::splat(14.0));
        icons::FIND.paint(ui.painter(), square, color);
        let place = rect.with_min_x(rect.left() + 27.0);
        let place = place.with_max_x(rect.right() - 8.0);
        let keys = format!("{COMMAND}K");
        if width > 90.0 {
            let text = if width > 160.0 {
                "Find anything"
            } else {
                "Find"
            };
            text_in(ui, place, Align::Min, text, font(NORMAL), color);
            text_in(ui, place, Align::Max, &keys, font(SMALL), DIM);
        }
        show_focus(ui, &response);
        let hint = format!("Find an object, a command or a technique  {keys}");
        response.on_hover_text(hint).clicked()
    }

    fn found(&self, entries: &[MenuEntry], words: &str) -> Vec<Group> {
        // With how well each fits. The best come first, and of those the shortest.
        let best = |name, mut hits: Vec<(u32, Hit)>| {
            if !words.is_empty() {
                hits.sort_by_key(|(fit, hit)| (std::cmp::Reverse(*fit), hit.name.len()));
            }
            hits.truncate(MOST);
            Group {
                name,
                best: hits.first().map_or(0, |(fit, _)| *fit),
                hits: hits.into_iter().map(|(_, hit)| hit).collect(),
            }
        };
        let objects = self.document.objects.iter().enumerate();
        let objects = objects.filter(|_| self.can_edit() && self.example.is_none());
        let objects = objects.filter_map(|(index, object)| {
            let fit = fit(&object.name, object.kind(), words);
            (fit > 0).then(|| {
                let hit = Hit {
                    goal: Goal::Object(index),
                    icon: Some(shape_icon(object.shape)),
                    name: object.name.clone(),
                    about: object.kind().into(),
                    keys: String::new(),
                };
                (fit, hit)
            })
        });
        // Without words, only the first ones are needed.
        let objects = objects.take(if words.is_empty() { MOST } else { usize::MAX });
        let objects = best("Objects", objects.collect());
        let commands = entries.iter().enumerate();
        let commands = commands.filter(|(_, entry)| entry.enabled);
        let commands = commands.filter(|(_, entry)| match words.is_empty() {
            true => USUAL.contains(&entry.name.as_str()),
            false => entry.name != "Find…",
        });
        let commands = commands.filter_map(|(place, entry)| {
            let fit = fit(&entry.name, &entry.menu, words);
            (fit > 0).then(|| {
                let hit = Hit {
                    goal: Goal::Entry(place),
                    icon: entry.chosen.then_some(icons::TICK),
                    name: entry.name.clone(),
                    about: entry.menu.clone(),
                    keys: entry.keys.clone(),
                };
                (fit, hit)
            })
        });
        let commands = best("Commands", commands.collect());
        let techniques = EXPLAINED.iter().filter(|_| !words.is_empty());
        let techniques = techniques.filter_map(|technique| {
            let fit = fit(technique.title, "", words);
            (fit > 0).then(|| {
                let on = self.has(technique.name);
                let hit = Hit {
                    goal: Goal::Technique(technique.name),
                    icon: on.then_some(icons::TICK),
                    name: technique.title.into(),
                    about: if on { "On" } else { "Off" }.into(),
                    keys: String::new(),
                };
                (fit, hit)
            })
        });
        let techniques = best("Render Techniques", techniques.collect());
        let mut groups = vec![objects, commands, techniques];
        if !words.is_empty() {
            groups.sort_by_key(|group| std::cmp::Reverse(group.best));
        }
        groups.retain(|group| !group.hits.is_empty());
        groups
    }

    fn use_hit(&mut self, ui: &mut Ui, goal: Goal) {
        // Neither is seen while the nodes of a material are in the way.
        if !matches!(goal, Goal::Entry(_)) && self.is_material_open() {
            self.run_now(Command::Material(Act::ShowScene));
        }
        match goal {
            Goal::Object(index) => {
                self.tab = Tab::Inspector;
                self.commands.push(Command::Select(Some(index)));
            }
            Goal::Technique(name) => self.show_technique(name),
            Goal::Entry(place) => {
                list_menus(ui, Some(place), |ui| self.all_menus(ui));
            }
        }
    }

    pub fn find_window(&mut self, ui: &mut Ui) {
        let Some(mut finder) = self.finder.take() else {
            return;
        };
        let words = finder.text.trim().to_lowercase();
        let entries = list_menus(ui, None, |ui| self.all_menus(ui));
        let groups = self.found(&entries, &words);
        let count = groups.iter().map(|group| group.hits.len()).sum::<usize>();
        let window = ui.ctx().content_rect().size();
        let width = 560f32.min(window.x - 40.0);
        let id = Id::unique("find anything");
        let top = (window.y * 0.12).min(90.0);
        let area = Modal::default_area(id).anchor(Align2::CENTER_TOP, vec2(0.0, top));
        let command = egui::Modifiers::COMMAND;
        let again = ui.input_mut(|input| input.consume_key(command, Key::K));
        let presses = |key| ui.input(|input| input.num_presses(key));
        let (up, down) = (presses(Key::ArrowUp), presses(Key::ArrowDown));
        let moved = up + down > 0;
        if count > 0 {
            finder.at = (finder.at.min(count - 1) + down + up * (count - 1)) % count;
        }
        let mut goal = None;
        let modal = Modal::new(id)
            .area(area)
            .backdrop_color(Color32::from_black_alpha(110))
            .frame(dialog(PANEL))
            .show(ui.ctx(), |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.0;
                let (rect, _) = ui.allocate_exact_size(vec2(width, 42.0), Sense::hover());
                let middle = rect.left_center() + vec2(20.0, 0.0);
                let square = Rect::from_center_size(middle, Vec2::splat(16.0));
                icons::FIND.paint(ui.painter(), square, SOFT);
                let field_id = id.with("field");
                let field = TextEdit::singleline(&mut finder.text)
                    .id(field_id)
                    .hint_text("Find an object, a command or a technique")
                    .frame(egui::Frame::NONE)
                    .margin(Margin::symmetric(4, 0))
                    .font(font(15.0))
                    .align(Align2::LEFT_CENTER);
                let place = rect.with_min_x(rect.left() + 34.0);
                let field = inside(ui, place, |ui| ui.add_sized(place.size(), field));
                let enter = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                field.request_focus();
                // The arrows choose, and Tab stays here.
                let filter = EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: false,
                };
                ui.memory_mut(|memory| memory.set_focus_lock_filter(field_id, filter));
                if field.changed() {
                    finder.at = 0;
                }
                let line = Stroke::new(1.0, LINE);
                ui.painter().hline(rect.x_range(), rect.bottom(), line);
                let most = (window.y - top - 130.0).clamp(80.0, 480.0);
                ScrollArea::vertical()
                    .max_height(most)
                    .min_scrolled_height(most)
                    .show(ui, |ui| {
                        ui.set_width(width);
                        if groups.is_empty() {
                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                ui.add_space(16.0);
                                ui.label(soft("Nothing is called that."));
                            });
                            ui.add_space(12.0);
                        }
                        let mut number = 0;
                        for group in &groups {
                            let size = vec2(width, 26.0);
                            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                            let place = rect.with_min_x(rect.left() + 14.0);
                            text_in(ui, place, Align::Min, group.name, font(SMALL), DIM);
                            for hit in &group.hits {
                                let response = hit_row(ui, hit, &words, number == finder.at);
                                let mouse = ui.input(|input| input.pointer.delta() != Vec2::ZERO);
                                if response.hovered() && mouse {
                                    finder.at = number;
                                }
                                if number == finder.at && moved {
                                    response.scroll_to_me(None);
                                }
                                if response.clicked() || enter && number == finder.at {
                                    goal = Some(hit.goal.clone());
                                }
                                number += 1;
                            }
                        }
                        ui.add_space(6.0);
                    });
                let (rect, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
                ui.painter().hline(rect.x_range(), rect.top(), line);
                let place = rect.with_min_x(rect.left() + 14.0);
                let text = "↑ ↓  Choose      Enter  Go      Esc  Close";
                text_in(ui, place, Align::Min, text, font(SMALL), DIM);
            });
        let closes = again || modal.should_close();
        if let Some(goal) = goal {
            self.use_hit(ui, goal);
        } else if !closes {
            self.finder = Some(finder);
        }
    }
}

fn dialog(fill: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, EDGE))
        .corner_radius(5)
}

fn hit_row(ui: &mut Ui, hit: &Hit, words: &str, chosen: bool) -> egui::Response {
    let size = vec2(ui.available_width(), 26.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let (color, small) = match chosen {
        true => (Color32::WHITE, ON_SELECTED),
        false => (TEXT, SOFT),
    };
    if chosen {
        let mark = rect.shrink2(vec2(6.0, 0.0));
        ui.painter().rect_filled(mark, 3.0, ACCENT);
    }
    if let Some(icon) = hit.icon {
        let middle = rect.left_center() + vec2(22.0, 0.0);
        let square = Rect::from_center_size(middle, Vec2::splat(15.0));
        icon.paint(ui.painter(), square, color);
    }
    let place = rect.with_min_x(rect.left() + 38.0);
    let place = place.with_max_x(rect.right() - 16.0);
    let width = |ui: &Ui, text: &str, size| {
        let painter = ui.painter();
        let galley = painter.layout_no_wrap(text.into(), font(size), color);
        galley.size().x
    };
    let keys = width(ui, &hit.keys, SMALL);
    text_in(ui, place, Align::Max, &hit.keys, font(SMALL), small);
    let about = width(ui, &hit.about, SMALL);
    let place = place.with_max_x(place.right() - keys - 12.0);
    let name = place.with_max_x(place.right() - about - 10.0);
    marked_text(ui, name, &hit.name, words, font(NORMAL), color);
    let left = name.left() + width(ui, &hit.name, NORMAL).min(name.width()) + 10.0;
    let place = place.with_min_x(left);
    text_in(ui, place, Align::Min, &hit.about, font(SMALL), small);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_name_comes_first() {
        assert_eq!(fit("Lamp shadows", "", "lamp"), 4);
        assert_eq!(fit("Add Lamp", "Object", "lamp"), 3);
        assert_eq!(fit("Clamp", "", "lamp"), 2);
        assert_eq!(fit("Add Lamp", "Object", "object add"), 1);
        assert_eq!(fit("Add Lamp", "Object", "sky"), 0);
    }
}
