//! The panel at the far right where AI agents run, and the button that opens it.

use egui::{
    Align, Context, Frame, Id, Key, Layout, Margin, Modal, Modifiers, Panel, Popup, Rect, Response,
    ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, scroll_area::ScrollBarVisibility, vec2,
};

use crate::{
    agents::{Kind, Stage, can_connect_in_terminal},
    editor::{Command, Editor},
    editor_ui::shape_icon,
    editor_windows::{dialog_frame, heading},
    icons,
    material_ui::document_tab,
    terminal::Activity,
    terminal_ui,
    widgets::*,
};

/// What is left of the window for everything else, if it can be.
const REST: f32 = 720.0;
const NARROWEST: f32 = 320.0;

fn terminal_id(agent: u32) -> Id {
    Id::unique("agent terminal").with(agent)
}

/// What a program does, as a mark in the 14 x 14 points around `center`.
fn paint_mark(ui: &Ui, center: egui::Pos2, activity: Activity) {
    let painter = ui.painter();
    match activity {
        Activity::Working => {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(50));
            let turned = ui.input(|input| input.time) as f32 * 5.0;
            let points = (0..=20).map(|step| {
                let angle = turned + step as f32 / 20.0 * 4.6;
                center + 4.5 * Vec2::angled(angle)
            });
            painter.add(egui::Shape::line(points.collect(), Stroke::new(1.6, FOCUS)));
        }
        Activity::Waiting => {
            painter.circle_filled(center, 4.5, FOCUS);
        }
        Activity::Done => {
            let square = Rect::from_center_size(center, Vec2::splat(13.0));
            icons::TICK.paint(painter, square, GO);
        }
        Activity::Ready => {
            painter.circle_stroke(center, 3.5, Stroke::new(1.3, DIM));
        }
        Activity::Ended => {
            let y = center.y;
            painter.hline(center.x - 4.0..=center.x + 4.0, y, Stroke::new(1.5, DIM));
        }
    }
}

fn about(activity: Activity) -> &'static str {
    match activity {
        Activity::Ready => "Ready",
        Activity::Working => "Working",
        Activity::Waiting => "Waiting for you",
        Activity::Done => "Done",
        Activity::Ended => "Ended",
    }
}

/// A button with an icon that is as wide as its text. `right` is at its other end, in small letters.
fn row_button(ui: &mut Ui, icon: icons::Icon, text: &str, right: &str) -> Response {
    let response = wide_button(ui, icon, text, false, ui.available_width());
    let place = response.rect.shrink2(vec2(12.0, 0.0));
    text_in(ui, place, Align::Max, right, font(SMALL), DIM);
    response
}

impl Editor {
    /// Whether the keyboard is for a text field or for the program in a terminal.
    pub fn is_typing(&self, context: &Context) -> bool {
        context.text_edit_focused() || self.is_in_terminal(context)
    }

    pub fn is_in_terminal(&self, context: &Context) -> bool {
        let focused = context.memory(|memory| memory.focused());
        let shown = self.agents.shown.map(terminal_id);
        self.agents.open && focused.is_some() && focused == shown
    }

    /// The button at the right end of the toolbar.
    pub fn agents_button(&mut self, ui: &mut Ui) {
        let (rect, response) = ui.allocate_exact_size(vec2(88.0, 28.0), Sense::click());
        let is_open = self.agents.open;
        let (fill, edge, color) = match (is_open, response.hovered()) {
            (true, _) => (SELECTED, FOCUS.gamma_multiply(0.6), egui::Color32::WHITE),
            (false, false) => (BAR, EDGE, TEXT),
            (false, true) => (HOVER, EDGE, BRIGHT),
        };
        ui.painter()
            .rect(rect, 3.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
        // While the panel is closed, the button shows what needs the person most.
        let activities = self.agents.list.iter().map(|agent| agent.activity());
        let activities: Vec<_> = activities.collect();
        let important = [Activity::Waiting, Activity::Working, Activity::Done];
        let important = important.into_iter().find(|a| activities.contains(a));
        let center = rect.left_center() + vec2(20.0, 0.0);
        match important.filter(|_| !is_open) {
            Some(activity) => paint_mark(ui, center, activity),
            None => {
                let square = Rect::from_center_size(center, Vec2::splat(16.0));
                icons::AGENT.paint(ui.painter(), square, color);
            }
        }
        let place = rect.with_min_x(rect.left() + 36.0);
        text_in(ui, place, Align::Min, "Agents", font(NORMAL), color);
        show_focus(ui, &response);
        let hint = "Run AI agents such as Claude Code, which can see and change the scene";
        if response.on_hover_text(hint).clicked() {
            self.commands.push(Command::ShowAgents);
        }
    }

    /// The panel, over the full height beside everything else.
    pub fn agents_panel(&mut self, ui: &mut Ui) {
        let room = ui.available_width();
        let usual = if room < 1600.0 { 384.0 } else { 420.0 };
        let widest = (room - REST).clamp(NARROWEST, 900.0);
        let mut open = self.agents.open;
        let before = open;
        let margin = Margin {
            left: 2,
            ..Margin::ZERO
        };
        Panel::right("agents")
            .default_size(f32::min(usual, widest))
            .size_range(NARROWEST..=widest)
            .drag_to_open(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(PANEL).outer_margin(margin))
            .show_collapsible(ui, &mut open, |ui| self.agents_in(ui));
        // Dragged shut.
        if open != before {
            self.agents.open = open;
        }
    }

    fn agents_in(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        self.agent_tabs(ui);
        let Some(agent) = self.agents.shown_agent() else {
            self.agents.shown = None;
            return self.agents_start(ui);
        };
        let (id, kind, name) = (agent.id, agent.kind, agent.name.clone());
        let place = agent.place.clone();
        let activity = agent.activity();
        bar(ui, 24.0, PANEL, 10.0, |ui| {
            if kind != Kind::Shell && activity != Activity::Ended {
                let is_connected = self.agents.is_connected(id);
                let (text, color) = match is_connected {
                    true => ("Connected to Maximus", GO),
                    false => ("Not connected to Maximus yet", DIM),
                };
                let (dot, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                let center = dot.left_center() + vec2(4.0, 0.0);
                ui.painter().circle_filled(center, 3.5, color);
                let hint = "Once it is connected, it can look at the scene and change it. Some \
                            agents only connect after you have signed in to them.";
                ui.label(soft(text).size(SMALL)).on_hover_text(hint);
            } else if kind == Kind::Shell && can_connect_in_terminal() {
                ui.label(soft("Agents here are connected too").size(SMALL))
                    .on_hover_text(
                        "Type claude, codex or opencode to run one that can change the scene.",
                    );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(soft(place).size(SMALL));
                let (icon, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                icons::FOLDER.paint(ui.painter(), icon, SOFT);
            })
            .response
            .on_hover_text("The folder where it works");
        });
        let whole = ui.available_rect_before_wrap();
        let (middle, bottom) = whole.split_top_bottom_at_y(whole.bottom() - 32.0);
        inside(ui, bottom, |ui| self.agent_bar(ui, id));
        // Keys for a question in front of the editor aren't for the terminal.
        let is_asking = self.is_asking();
        let wants_focus = std::mem::take(&mut self.agents.wants_focus);
        let terminal = terminal_id(id);
        if is_asking {
            ui.memory_mut(|memory| memory.surrender_focus(terminal));
        }
        // The only keys that stay with the editor: they bring the person back to it.
        let close = Modifiers::COMMAND | Modifiers::SHIFT;
        if self.is_in_terminal(ui.ctx()) && ui.input_mut(|input| input.consume_key(close, Key::B)) {
            self.commands.push(Command::ShowAgents);
        }
        let mut again = false;
        if let Some(agent) = self.agents.shown_agent() {
            let middle = match activity {
                Activity::Ended => middle.with_min_y(middle.top() + 40.0),
                _ => middle,
            };
            match &mut agent.stage {
                Stage::Connecting => {
                    ui.painter()
                        .rect_filled(middle, 0.0, crate::terminal::PAPER);
                }
                Stage::Runs(terminal) => {
                    inside(ui, middle, |ui| {
                        ui.set_clip_rect(middle.intersect(ui.clip_rect()));
                        terminal_ui::show(ui, terminal_id(id), terminal);
                    });
                }
                Stage::Failed(error) => {
                    inside(ui, middle.shrink2(vec2(12.0, 4.0)), |ui| {
                        ui.label(egui::RichText::new(error.as_str()).color(HALT));
                    });
                }
            }
        }
        // After it was shown, because it gives the keyboard up when something else is clicked.
        if wants_focus && !is_asking {
            ui.memory_mut(|memory| memory.request_focus(terminal));
        }
        if activity == Activity::Ended {
            let top = Rect::from_min_size(whole.min, vec2(whole.width(), 40.0));
            inside(ui, top.shrink2(vec2(12.0, 6.0)), |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(format!("{name} has ended."));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        again = ui.button("Start Again").clicked();
                    });
                });
            });
        }
        if again {
            self.agents.start_again(id);
        }
    }

    fn agent_tabs(&mut self, ui: &mut Ui) {
        bar(ui, 26.0, STRIP, 0.0, |ui| {
            ui.style_mut().always_scroll_the_only_direction = true;
            ScrollArea::horizontal()
                .id_salt("agent tabs")
                .auto_shrink([true, false])
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                // The button for another one stays in view.
                .max_width(ui.available_width() - 32.0)
                .show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        self.agent_tab_row(ui);
                    });
                });
            self.more_agents(ui);
        });
    }

    fn agent_tab_row(&mut self, ui: &mut Ui) {
        let mut clicked = None;
        let mut closed = None;
        for agent in &self.agents.list {
            let is_shown = self.agents.shown == Some(agent.id);
            let mut close = false;
            let activity = agent.activity();
            let tab = document_tab(ui, &agent.name, is_shown, Some((icons::NONE, &mut close)));
            paint_mark(ui, tab.rect.left_center() + vec2(19.0, 1.0), activity);
            if is_shown && self.agents.wants_focus {
                tab.scroll_to_me(None);
            }
            if close || tab.middle_clicked() {
                closed = Some(agent.id);
            } else if tab.clicked() {
                clicked = Some(agent.id);
            }
            tab.on_hover_text(about(activity));
        }
        if let Some(id) = clicked {
            (self.agents.shown, self.agents.wants_focus) = (Some(id), true);
        }
        if let Some(id) = closed {
            self.agents.close(id);
        }
        if self.agents.shown.is_none() {
            document_tab(ui, "Agents", true, None);
        }
    }

    fn more_agents(&mut self, ui: &mut Ui) {
        let plus = icon_button(ui, icons::PLUS, "Run another agent", Look::Plain, true);
        if plus.clicked() {
            self.agents.look();
        }
        Popup::menu(&plus).show(|ui| {
            for kind in Kind::ALL {
                let is_missing = self.agents.is_installed(kind) == Some(false);
                let note = if is_missing { "Not installed" } else { "" };
                if menu_item(ui, kind.name(), note, false, true) {
                    match is_missing {
                        // This page says how to get it.
                        true => self.agents.shown = None,
                        false => self.start_agent(kind, None),
                    }
                }
            }
        });
    }

    pub fn start_agent(&mut self, kind: Kind, then: Option<String>) {
        let folder = self.path().and_then(|path| path.parent());
        // The path of a project can be relative, and then its folder can be empty.
        let folder = folder.and_then(|folder| std::path::absolute(folder.join(".")).ok());
        self.agents.start(kind, folder, then);
    }

    /// The page that starts agents.
    fn agents_start(&mut self, ui: &mut Ui) {
        // Once each time it is opened: something may have been installed since then.
        let id = Id::unique("agents start");
        let frame = ui.ctx().cumulative_frame_nr();
        let last = ui.data_mut(|data| data.get_temp_mut_or(id, 0u64).to_owned());
        ui.data_mut(|data| data.insert_temp(id, frame));
        if last == 0 || last + 1 < frame {
            self.agents.look();
        }
        let rect = ui.available_rect_before_wrap();
        let mut start = None;
        inside(ui, rect.shrink2(vec2(12.0, 14.0)), |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            heading(ui, "Run an agent");
            ui.add_space(-8.0);
            ui.label(soft(
                "It works in a terminal here, and can change this project.",
            ));
            ui.add_space(4.0);
            for kind in Kind::ALL {
                let icon = match kind {
                    Kind::Shell => icons::SHELL,
                    _ => icons::AGENT,
                };
                if self.agents.is_installed(kind) != Some(false) {
                    if row_button(ui, icon, kind.name(), kind.program()).clicked() {
                        start = Some((kind, None));
                    }
                } else if self.missing_agent(ui, kind) {
                    start = Some((Kind::Shell, Some(kind.install().into())));
                }
            }
        });
        if let Some((kind, then)) = start {
            self.start_agent(kind, then);
        }
    }

    /// How to get an agent. Returns true if it should be installed.
    fn missing_agent(&self, ui: &mut Ui, kind: Kind) -> bool {
        let size = vec2(ui.available_width(), 62.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let edge = Stroke::new(1.0, LINE);
        ui.painter()
            .rect_stroke(rect, 3.0, edge, StrokeKind::Inside);
        let (top, bottom) = rect.split_top_bottom_at_y(rect.top() + 29.0);
        let square = Rect::from_center_size(top.left_center() + vec2(21.0, 1.0), Vec2::splat(16.0));
        icons::AGENT.paint(ui.painter(), square, DIM);
        let name = top.with_min_x(top.left() + 37.0);
        text_in(ui, name, Align::Min, kind.name(), font(NORMAL), SOFT);
        let note = top.shrink2(vec2(12.0, 0.0));
        text_in(ui, note, Align::Max, "Not installed", font(SMALL), DIM);
        let mut install = false;
        let row = bottom
            .shrink2(vec2(12.0, 0.0))
            .with_max_y(bottom.top() + 24.0);
        inside(ui, row, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = if cfg!(windows) {
                    "Runs this command in a terminal here. Start Maximus again after it."
                } else {
                    "Runs this command in a terminal here"
                };
                install = ui.button("Install").on_hover_text(hint).clicked();
                if ui.button("Copy").clicked() {
                    ui.copy_text(kind.install().into());
                }
                let field = ui.available_rect_before_wrap();
                ui.painter().rect_filled(field, 3.0, FIELD);
                let text = field.shrink2(vec2(8.0, 0.0));
                let font = egui::FontId::monospace(11.0);
                text_in(ui, text, Align::Min, kind.install(), font, TEXT);
                ui.interact(field, ui.scope_id().with(kind.name()), Sense::hover())
                    .on_hover_text(kind.install());
            });
        });
        install
    }

    /// Below the terminal: what is selected, to talk about it, and taking back what was done.
    fn agent_bar(&mut self, ui: &mut Ui, id: u32) {
        bar(ui, 32.0, PANEL, 8.0, |ui| {
            let selected = self.selected_object().filter(|_| self.example.is_none());
            let selected = selected.map(|object| (object.name.clone(), shape_icon(object.shape)));
            let terminal = self.agents.list.iter().find(|agent| agent.id == id);
            let terminal = terminal.and_then(|agent| agent.terminal());
            if let (Some((name, icon)), Some(terminal)) = (selected, terminal) {
                let galley = (ui.painter()).layout_no_wrap(name.clone(), font(NORMAL), TEXT);
                let width = (galley.size().x + 38.0).min(ui.available_width() - 90.0);
                let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click());
                let fill = if response.hovered() { HOVER } else { BAR };
                let edge = Stroke::new(1.0, LINE);
                ui.painter().rect(rect, 3.0, fill, edge, StrokeKind::Inside);
                let center = rect.left_center() + vec2(16.0, 0.0);
                let square = Rect::from_center_size(center, Vec2::splat(14.0));
                icon.paint(ui.painter(), square, TEXT);
                let place = Rect::from_min_max(pos2(rect.left() + 29.0, rect.top()), rect.max);
                text_in(ui, place, Align::Min, &name, font(NORMAL), TEXT);
                show_focus(ui, &response);
                let hint = "Put the name of the selected object into what you are typing";
                if response.on_hover_text(hint).clicked() {
                    // A name is never more than text in the line.
                    let name = name.replace(char::is_control, " ");
                    terminal.paste(&format!("\"{name}\" "));
                    self.agents.wants_focus = true;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let can_undo = self.can_edit() && self.can_undo();
                let undo = ui.add_enabled(can_undo, egui::Button::new("Undo"));
                let hint = "Take back the last change in the editor, whoever made it";
                if undo.on_hover_text(hint).clicked() {
                    self.commands.push(Command::Undo);
                }
            });
        });
    }

    /// The question before agents are closed while they work.
    pub fn end_agent_dialog(&mut self, context: &Context) {
        let closing = self.agents.closing;
        let agent = closing.and_then(|id| self.agents.list.iter().find(|agent| agent.id == id));
        let question = match (agent, &self.agents.leaving) {
            (_, Some(_)) => "End what is still at work in the Agents panel?".into(),
            (Some(agent), None) => format!("End {}?", agent.name),
            (None, None) => {
                self.agents.closing = None;
                return;
            }
        };
        let modal = Modal::new(Id::unique("end agent"))
            .frame(dialog_frame())
            .show(context, |ui| {
                ui.set_width(320.0);
                heading(ui, &question);
                ui.label(soft(
                    "The work isn't finished, or waits for your answer. What is done so far stays in \
                     the project.",
                ));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let end = wide_button(ui, icons::CLOSE, "End", true, 84.0).clicked();
                    let cancel = ui.button("Cancel").clicked();
                    (end, cancel)
                })
                .inner
            });
        let (end, cancel) = modal.inner;
        if end {
            if let Some(command) = self.agents.leaving.take() {
                self.agents.may_end = true;
                self.commands.push(command);
            } else if let Some(id) = closing {
                self.agents.end(id);
            }
        } else if cancel || modal.should_close() {
            (self.agents.closing, self.agents.leaving) = (None, None);
            self.agents.wants_focus = true;
        }
    }
}
