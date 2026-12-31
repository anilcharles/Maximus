//! The main window of the editor: menus and playing at the top, the hierarchy on the left, the
//! viewport in the middle, the inspector on the right, and assets, messages
//! and animation below.

use egui::{
    Align, Align2, CentralPanel, Color32, Event, Frame, Id, Layout, Margin, MouseWheelUnit, Panel,
    PointerButton, Popup, Pos2, Rect, Response, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2,
    pos2, vec2,
};

use crate::{
    animation::Property,
    camera_ui::note_at,
    document::{Body, Object, SHAPES, Shape, World},
    editor::{
        Below, Command, Editor, Handle, Level, Mode, Page, Play, Request, Tab, Tool, View,
        axes_in_view,
    },
    folder_ui::{Dragged, Line},
    folders::{FolderAct, Kind},
    icons::{self, Icon},
    material_editor::{Act, Asset},
    mcp::State,
    mesh_edit::MeshCommand,
    path_settings::{DENOISE, DENOISE_STATIC, GROUPS, OPTIONS, PathOption, PathSettings, Value},
    scenes::{self, SCENES},
    settings::{PRESETS, SCALES, Settings, TECHNIQUES},
    sky::LOOKS,
    still_denoiser,
    timeline::{Action, key_button},
    widgets::*,
    window_target::VIEWPORT,
};

/// In front of keys in menus.
pub const COMMAND: &str = if cfg!(target_os = "macos") {
    "⌘ "
} else {
    "Ctrl "
};
pub const SHIFT: &str = if cfg!(target_os = "macos") {
    "⇧ "
} else {
    "Shift "
};

const TOOLS: [(Icon, &str, Tool); 4] = [
    (icons::SELECT, "Select  Q", Tool::Select),
    (icons::MOVE, "Move  W", Tool::Move),
    (icons::ROTATE, "Rotate  E", Tool::Rotate),
    (icons::SCALE, "Scale  R", Tool::Scale),
];

const BELOW: [(&str, Below); 3] = [
    ("Assets", Below::Assets),
    ("Console", Below::Console),
    ("Animation", Below::Animation),
];

pub fn shape_icon(shape: Shape) -> Icon {
    match shape {
        Shape::Plane => icons::PLANE,
        Shape::Cube => icons::CUBE,
        Shape::Sphere => icons::SPHERE,
        Shape::Torus => icons::TORUS,
        Shape::Post => icons::POST,
        Shape::Rock => icons::ROCK,
        Shape::Tree => icons::TREE,
        Shape::Grass => icons::GRASS,
        Shape::Lamp => icons::LAMP,
        Shape::Decal => icons::DECAL,
        Shape::Water => icons::WATER,
        Shape::Smoke => icons::SMOKE,
        Shape::Dust => icons::DUST,
        Shape::Sparks => icons::SPARKS,
        Shape::Camera => icons::CAMERA,
        Shape::Sun => icons::SUN,
        Shape::Sky => icons::SKY,
        Shape::Generator => icons::GENERATOR,
        Shape::Model => icons::CUBE,
    }
}

impl Editor {
    /// Draws everything. Returns what the window has to do.
    pub fn show(&mut self, ui: &mut Ui) -> Option<Request> {
        self.check_editing();
        self.previews.clear();
        self.pictures.scale = ui.ctx().pixels_per_point();
        if self.full_window {
            CentralPanel::no_frame().show(ui, |ui| {
                let rect = ui.max_rect();
                self.set_viewport(rect);
                paint_scene(ui, rect);
                self.full_window_notes(ui, rect);
            });
        } else if self.show_start {
            // Nothing of the scene is seen, so it is drawn as small as possible.
            self.set_viewport(Rect::from_min_size(Pos2::ZERO, vec2(16.0, 9.0)));
            self.start_screen(ui);
        } else {
            self.workspace(ui);
        }
        self.settings_window(ui.ctx());
        if !self.full_window {
            self.update_window(ui.ctx());
            self.update_message(ui.ctx());
        }
        self.queue_window(ui.ctx());
        self.saved_screenshot(ui.ctx());
        self.dialogs(ui.ctx())
    }

    /// What can't be clicked in the full window, because the mouse turns the camera there.
    fn full_window_notes(&self, ui: &Ui, rect: Rect) {
        let mode = self.mode();
        let mut text = mode.name().to_string();
        if self.can_path_trace {
            text += &format!("     M for {}", mode.next().name());
        }
        text += "     Esc to stop";
        let place = rect.left_top() + vec2(12.0, 10.0);
        label_at(ui, place, Align2::LEFT_TOP, &text);
        self.paint_frame_rate(ui, place + vec2(0.0, 28.0));
        if let Some(progress) = self.path_progress() {
            let place = rect.left_bottom() + vec2(12.0, -10.0);
            label_at(ui, place, Align2::LEFT_BOTTOM, &progress);
        }
    }

    fn paint_frame_rate(&self, ui: &Ui, place: Pos2) {
        if let Some(text) = self.frame_rate.text().filter(|_| self.show_frame_rate) {
            label_at(ui, place, Align2::LEFT_TOP, &text);
        }
    }

    /// How far the path-traced picture is. `None` if there is none.
    fn path_progress(&self) -> Option<String> {
        let (samples, enough) = self.path_samples?;
        Some(match samples >= enough {
            true if self.is_cleaning => "Static picture, denoising".into(),
            true if self.still => "Static picture, done".into(),
            true => format!("Path traced, {}", count(samples as usize, "sample")),
            false => format!(
                "{}: {} of {} samples",
                if self.still {
                    "Static picture"
                } else {
                    "Path tracing"
                },
                grouped(samples),
                grouped(enough)
            ),
        })
    }

    fn workspace(&mut self, ui: &mut Ui) {
        ui.painter().rect_filled(ui.max_rect(), 0.0, GAP);
        let panel = |margin: Margin| Frame::new().fill(PANEL).outer_margin(margin);
        let none = Margin::ZERO;
        Panel::top("top")
            .exact_size(64.0)
            .show_separator_line(false)
            .frame(panel(Margin { bottom: 2, ..none }))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                self.menus(ui);
                self.toolbar(ui);
            });
        Panel::bottom("status")
            .exact_size(24.0)
            .show_separator_line(false)
            .frame(panel(Margin { top: 2, ..none }))
            .show(ui, |ui| self.status(ui));
        if self.materials.shown.is_some() {
            Panel::bottom("below")
                .resizable(true)
                .default_size(210.0)
                .size_range(110.0..=460.0)
                .show_separator_line(false)
                .frame(panel(Margin { top: 2, ..none }))
                .show(ui, |ui| self.below(ui));
            // The viewport keeps its size, so that nothing has to be made again when the scene
            // is back.
            return self.material_workspace(ui);
        }
        Panel::right("right")
            .default_size(314.0)
            .size_range(250.0..=520.0)
            .show_separator_line(false)
            .frame(panel(Margin { left: 2, ..none }))
            .show(ui, |ui| self.right_side(ui));
        Panel::bottom("below")
            .resizable(true)
            .default_size(210.0)
            .size_range(110.0..=460.0)
            .show_separator_line(false)
            .frame(panel(Margin { top: 2, ..none }))
            .show(ui, |ui| self.below(ui));
        Panel::left("hierarchy")
            .default_size(246.0)
            .size_range(170.0..=460.0)
            .show_separator_line(false)
            .frame(panel(Margin { right: 2, ..none }))
            .show(ui, |ui| self.hierarchy(ui));
        CentralPanel::no_frame()
            .frame(panel(none))
            .show(ui, |ui| self.middle(ui));
    }

    pub fn item(&mut self, ui: &mut Ui, name: &str, keys: &str, enabled: bool, command: Command) {
        if menu_item(ui, name, keys, false, enabled) {
            self.commands.push(command);
        }
    }

    fn menus(&mut self, ui: &mut Ui) {
        let editable = self.can_edit();
        let selected = editable
            && match self.materials.shown {
                Some(_) => !self.materials.nodes.is_empty(),
                None => self.selected_object().is_some() || self.materials.asset.is_some(),
            };
        let playing = self.play != Play::Stopped;
        let key = |key: &str| format!("{COMMAND}{key}");
        let shift_key = |key: &str| format!("{SHIFT}{COMMAND}{key}");
        bar(ui, 26.0, STRIP, 6.0, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(26.0, 16.0), Sense::hover());
            logo(ui, Rect::from_center_size(rect.center(), Vec2::splat(16.0)));
            ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
            ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::NONE;
            ui.visuals_mut().widgets.open.bg_stroke = Stroke::NONE;
            let style = |style: &mut egui::Style| {
                egui::containers::menu::menu_style(style);
                style.spacing.button_padding = vec2(9.0, 2.0);
                style.visuals.widgets.open.weak_bg_fill = HOVER;
                style.visuals.widgets.hovered.weak_bg_fill = HOVER;
            };
            egui::MenuBar::new().style(style).ui(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                menu(ui, "File", |ui| {
                    let saves = self.example.is_none();
                    self.item(ui, "New Scene", &key("N"), true, Command::New);
                    self.item(ui, "Open Scene…", &key("O"), true, Command::Open);
                    self.item(ui, "Start Screen", "", true, Command::ShowStart);
                    self.item(ui, "Edit a Copy", "", !saves, Command::EditCopy);
                    menu_line(ui);
                    self.item(ui, "Import 3D Model…", "", editable, Command::Import);
                    let command = Command::Material(Act::Import(None));
                    self.item(ui, "Import Image…", &shift_key("I"), editable, command);
                    menu_line(ui);
                    self.item(ui, "Save", &key("S"), saves, Command::Save);
                    self.item(ui, "Save As…", &shift_key("S"), saves, Command::SaveAs);
                    menu_line(ui);
                    self.recent_items(ui);
                    let command = Command::ShowSettings(Page::Render);
                    self.item(ui, "Settings…", &key(","), true, command);
                    let command = Command::ShowSettings(Page::AiTools);
                    self.item(ui, "Connect AI Tools…", "", true, command);
                    self.item(ui, "Quit", &key("Q"), true, Command::Quit);
                });
                menu(ui, "Edit", |ui| {
                    let undo = editable && self.can_undo();
                    let redo = editable && self.can_redo();
                    self.item(ui, "Undo", &key("Z"), undo, Command::Undo);
                    self.item(ui, "Redo", &shift_key("Z"), redo, Command::Redo);
                    menu_line(ui);
                    self.item(ui, "Rename", "F2", selected, Command::Rename);
                    self.item(ui, "Duplicate", &key("D"), selected, Command::Duplicate);
                    self.item(ui, "Delete", "Delete", selected, Command::Delete);
                    let some = editable && !self.document.objects.is_empty();
                    let object = editable && !self.selected.is_empty() && self.is_scene_seen();
                    self.item(ui, "Hide or Show", "H", object, Command::HideSelected);
                    menu_line(ui);
                    self.item(ui, "Select All", &key("A"), some, Command::SelectAll);
                    let any = selected || !self.selected.is_empty();
                    self.item(ui, "Select Nothing", "Esc", any, Command::Select(None));
                });
                menu(ui, "View", |ui| {
                    self.views(ui);
                    menu_line(ui);
                    self.item(ui, "Look at Selected", "F", true, Command::Focus);
                    self.item(ui, "Show Hidden Objects", "", editable, Command::ShowAll);
                    if menu_item(ui, "Grid", "", self.show_grid, true) {
                        self.show_grid = !self.show_grid;
                    }
                    if menu_item(ui, "Frame Rate", "", self.show_frame_rate, true) {
                        self.show_frame_rate = !self.show_frame_rate;
                    }
                });
                menu(ui, "Object", |ui| {
                    self.shapes(ui, editable);
                    menu_line(ui);
                    let folder = FolderAct::New(Kind::Objects, Vec::new());
                    self.new_folder_item(ui, "New Folder", folder, editable);
                    self.object_folder_menu(ui, editable);
                    menu_line(ui);
                    self.movement(ui);
                });
                menu(ui, "Material", |ui| self.material_menu(ui));
                menu(ui, "Mesh", |ui| self.mesh_menu(ui));
                menu(ui, "Animation", |ui| self.animation_menu(ui));
                menu(ui, "Render", |ui| {
                    self.modes(ui);
                    menu_line(ui);
                    let queue = Command::ShowQueue(None);
                    self.item(ui, "Render Queue…", "", editable, queue);
                    let window = Command::ShowScreenshot;
                    self.item(ui, "High Resolution Screenshot…", "", true, window);
                    self.item(ui, "Take Screenshot", "F9", true, Command::Screenshot(1));
                    menu_line(ui);
                    presets(ui, &mut self.settings);
                    menu_line(ui);
                    let command = Command::ShowSettings(Page::Render);
                    self.item(ui, "Render Settings…", "", true, command);
                    let command = Command::ShowSettings(Page::PathTracing);
                    self.item(ui, "Path Tracing Settings…", "", true, command);
                });
                menu(ui, "Game", |ui| {
                    let pause = if self.play == Play::Paused {
                        "Continue"
                    } else {
                        "Pause"
                    };
                    self.item(ui, "Play", "F5", self.play != Play::Playing, Command::Play);
                    let keys = format!("{SHIFT}F5");
                    self.item(
                        ui,
                        "Play in Full Window",
                        &keys,
                        true,
                        Command::PlayFullWindow,
                    );
                    self.item(ui, pause, "", playing, Command::Pause);
                    self.item(ui, "Step One Frame", "", playing, Command::Step);
                    self.item(ui, "Stop", "Esc", playing, Command::Stop);
                });
                menu(ui, "Window", |ui| {
                    for (name, below) in BELOW {
                        if menu_item(ui, name, "", self.below == below, true) {
                            self.open_below(below);
                        }
                    }
                    menu_line(ui);
                    let shown = self.materials.shown;
                    if menu_item(ui, &self.scene_tab(), "", shown.is_none(), true) {
                        self.act(Act::ShowScene);
                    }
                    for id in self.materials.open.clone() {
                        let name = self.document.material(id).map(|known| known.name.clone());
                        let name = name.unwrap_or_default();
                        if menu_item(ui, &name, "", shown == Some(id), true) {
                            self.act(Act::Open(id));
                        }
                    }
                    menu_line(ui);
                    self.item(ui, "Fullscreen", "F11", true, Command::ToggleFullscreen);
                });
                menu(ui, "Help", |ui| {
                    let command = Command::ShowSettings(Page::Controls);
                    self.item(ui, "Keys and Mouse", "", true, command);
                    if menu_item(ui, "Check for Updates…", "", false, true) {
                        self.updates.check(false);
                    }
                    if menu_item(ui, "About Maximus", "", false, true) {
                        self.show_about = true;
                    }
                });
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.update_notice(ui);
                ui.add_space(4.0);
                ui.label(soft(self.name()));
            });
        });
    }

    /// The last scenes, in the File menu.
    fn recent_items(&mut self, ui: &mut Ui) {
        let recent = self.preferences.recent.iter();
        let recent: Vec<_> = recent.filter(|path| path.exists()).take(5).collect();
        for path in &recent {
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            if menu_item(ui, &name, "", false, true) {
                self.commands.push(Command::OpenFile(path.to_path_buf()));
            }
        }
        if !recent.is_empty() {
            menu_line(ui);
        }
    }

    fn shapes(&mut self, ui: &mut Ui, enabled: bool) {
        for (name, shape) in SHAPES {
            let name = match shape {
                Shape::Camera => {
                    menu_line(ui);
                    "Create Camera Here".into()
                }
                Shape::Sun => {
                    menu_line(ui);
                    format!("Add {name}")
                }
                Shape::Generator => {
                    menu_line(ui);
                    format!("Add {name}")
                }
                _ => format!("Add {name}"),
            };
            let free = !shape.is_far() || self.far_object(shape).is_none();
            self.item(ui, &name, "", enabled && free, Command::Add(shape, None));
        }
    }

    /// The choice of how the scene is drawn, in a menu.
    fn modes(&mut self, ui: &mut Ui) {
        for mode in Mode::ALL {
            let enabled = mode == Mode::Realtime || self.can_path_trace;
            if menu_item(ui, mode.name(), "", self.mode() == mode, enabled) {
                self.set_mode(mode);
            }
        }
    }

    /// The same choice as buttons.
    pub fn mode_buttons(&mut self, ui: &mut Ui) {
        let names = Mode::ALL.map(Mode::name);
        if let Some(clicked) = choices(ui, &names, Some(self.mode() as usize)) {
            self.set_mode(Mode::ALL[clicked]);
        }
    }

    /// The same choice where there is less room.
    fn mode_menu(&mut self, ui: &mut Ui) {
        let name = self.mode().name();
        Popup::menu(&drop_button(ui, name)).show(|ui| self.modes(ui));
    }

    /// Also for a static picture.
    pub fn is_path_tracing(&self) -> bool {
        self.mode() != Mode::Realtime
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let editable = self.can_edit();
        let whole = bar(ui, 36.0, PANEL, 8.0, |ui| {
            let buttons = [
                (
                    icons::SAVE,
                    format!("Save  {COMMAND}S"),
                    self.example.is_none(),
                    Command::Save,
                ),
                (
                    icons::UNDO,
                    format!("Undo  {COMMAND}Z"),
                    editable && self.can_undo(),
                    Command::Undo,
                ),
                (
                    icons::REDO,
                    format!("Redo  {SHIFT}{COMMAND}Z"),
                    editable && self.can_redo(),
                    Command::Redo,
                ),
            ];
            for (index, (icon, hint, enabled, command)) in buttons.into_iter().enumerate() {
                if index == 1 {
                    separator(ui);
                }
                if icon_button(ui, icon, &hint, Look::Plain, enabled).clicked() {
                    self.commands.push(command);
                }
            }
            let whole = ui.max_rect();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let name = preset_name(self.settings);
                Popup::menu(&drop_button(ui, &name)).show(|ui| presets(ui, &mut self.settings));
                ui.add_space(6.0);
                ui.label(soft("Quality"));
                ui.add_space(10.0);
                let about = "Render pictures from the cameras in the scene";
                let queue = wide_button(ui, icons::PICTURE, "Render Queue", false, 128.0);
                if queue.on_hover_text(about).clicked() {
                    self.commands.push(Command::ShowQueue(None));
                }
            });
            whole
        });
        let playing = self.play != Play::Stopped;
        let look = |on: bool| if on { Look::Selected } else { Look::Plain };
        let rect = Rect::from_center_size(whole.center(), vec2(122.0, 28.0));
        ui.painter().rect(
            rect,
            4.0,
            STRIP,
            Stroke::new(1.0, LINE),
            egui::StrokeKind::Inside,
        );
        inside(ui, rect.shrink(2.0), |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.horizontal_centered(|ui| {
                let start = if playing {
                    look(self.play == Play::Playing)
                } else {
                    Look::Filled(GO)
                };
                let paused = look(self.play == Play::Paused);
                let stop = if playing {
                    Look::Filled(HALT)
                } else {
                    Look::Plain
                };
                for (icon, hint, look, enabled, command) in [
                    (icons::PLAY, "Play  F5", start, true, Command::Play),
                    (icons::PAUSE, "Pause", paused, playing, Command::Pause),
                    (
                        icons::STEP,
                        "Step one frame",
                        Look::Plain,
                        playing,
                        Command::Step,
                    ),
                    (icons::STOP, "Stop  Esc", stop, playing, Command::Stop),
                ] {
                    if icon_button(ui, icon, hint, look, enabled).clicked() {
                        self.commands.push(command);
                    }
                }
            });
        });
    }

    fn hierarchy(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let editable = self.can_edit();
        tabs(ui, &["Hierarchy"], 0);
        bar(ui, 32.0, PANEL, 6.0, |ui| {
            let add = icon_button(ui, icons::PLUS, "Add an object", Look::Plain, editable);
            Popup::menu(&add).show(|ui| tall_menu(ui, |ui| self.shapes(ui, true)));
            let width = ui.available_width();
            search(ui, &mut self.searches[0], width);
        });
        if self.example.is_some() {
            Frame::new()
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.label(soft(
                        "This is an example. To see its objects and change them, edit a copy.",
                    ));
                    ui.add_space(8.0);
                    if ui.button("Edit a Copy").clicked() {
                        self.commands.push(Command::EditCopy);
                    }
                });
            return;
        }
        bar(ui, 20.0, PANEL, 10.0, |ui| {
            ui.label(soft("Name").size(SMALL));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(24.0);
                ui.label(soft("Type").size(SMALL));
            });
        });
        let line = |ui: &Ui| {
            let y = ui.cursor().top();
            ui.painter()
                .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, LINE));
        };
        line(ui);
        // A new folder has to be seen, to type its name.
        if self.name_new_folder == Some(Kind::Objects) {
            self.searches[0].clear();
        }
        let wanted = self.searches[0].to_lowercase();
        let objects = self.document.objects.iter().enumerate();
        let mut found: Vec<usize> = objects
            .filter(|(_, object)| wanted.is_empty() || object.name.to_lowercase().contains(&wanted))
            .map(|(index, _)| index)
            .collect();
        // The sun and the sky are at the top, where they are always found.
        found.sort_by_key(|&index| match self.document.objects[index].shape {
            Shape::Sun => 0,
            Shape::Sky => 1,
            _ => 2,
        });
        self.name_the_new_folder();
        let lines = self.hierarchy_lines(&found, !wanted.is_empty());
        let shown = lines.iter().filter_map(|line| match line {
            Line::Object(index, _) => Some(*index),
            Line::Folder(_) => None,
        });
        let shown: Vec<usize> = shown.collect();
        // Under the rows, for what misses them.
        let rect = ui.available_rect_before_wrap();
        let rect = rect.with_max_y(rect.bottom() - 22.0);
        let empty = ui.interact(rect, ui.scope_id().with("empty"), Sense::hover());
        empty.container_context_menu(|ui| {
            let folder = FolderAct::New(Kind::Objects, Vec::new());
            self.new_folder_item(ui, "New Folder", folder, editable);
            menu_line(ui);
            ui.add_enabled_ui(editable, |ui| {
                sub_menu(ui, "Add", |ui| self.shapes(ui, true));
            });
        });
        // Only the rows that are seen, because there can be thousands.
        let mut list = ScrollArea::vertical();
        let new = self.renaming.as_ref().filter(|renaming| renaming.focus);
        if let Some(new) = new.filter(|renaming| renaming.kind == Kind::Objects) {
            let is_it = |line: &Line| matches!(line, Line::Folder(name) if *name == new.old);
            if let Some(row) = lines.iter().position(is_it) {
                list = list.vertical_scroll_offset(row.saturating_sub(2) as f32 * 22.0);
            }
        }
        list.auto_shrink(false)
            .max_height(ui.available_height() - 22.0)
            .show_rows(ui, 22.0, lines.len(), |ui, rows| {
                for line in &lines[rows] {
                    match line {
                        Line::Folder(name) => {
                            ui.push_id(name, |ui| self.folder_row(ui, name, editable));
                        }
                        &Line::Object(index, inside) => {
                            ui.push_id(index, |ui| {
                                self.object_row(ui, index, inside, editable, &shown);
                            });
                        }
                    }
                }
            });
        // Dropped below the rows, it leaves its folder.
        if let Some(dragged) = empty.dnd_release_payload::<Dragged>() {
            let act = FolderAct::MoveObjects(dragged.0.clone(), None);
            self.commands.push(Command::Folder(act));
        }
        line(ui);
        bar(ui, 22.0, PANEL, 10.0, |ui| {
            ui.label(soft(count(self.document.objects.len(), "object")).size(SMALL));
        });
    }

    /// `found` are the objects in the list, for selecting all from one to another.
    fn object_row(
        &mut self,
        ui: &mut Ui,
        index: usize,
        inside: bool,
        editable: bool,
        found: &[usize],
    ) {
        let object = &self.document.objects[index];
        let hidden = object.hidden;
        let selected = self.selected.contains(&index);
        let row = Row {
            icon: Some(shape_icon(object.shape)),
            text: &object.name,
            right: object.kind(),
            selected,
            dim: hidden,
            indent: if inside { 16.0 } else { 0.0 },
        };
        let response = row.show(ui, 22.0, 34.0);
        self.drag_object(&response, index, editable);
        if response.clicked() {
            let modifiers = ui.input(|input| input.modifiers);
            let place = |index: usize| found.iter().position(|known| *known == index);
            let main = self.selected.last().and_then(|&main| place(main));
            self.commands.push(match (main, place(index)) {
                _ if modifiers.command => Command::ToggleSelected(index),
                (Some(from), Some(to)) if modifiers.shift => {
                    let mut all = found[from.min(to)..=from.max(to)].to_vec();
                    // The one that was clicked becomes the main one.
                    all.retain(|known| *known != index);
                    all.push(index);
                    Command::AddSelected(all)
                }
                _ => Command::Select(Some(index)),
            });
        } else if response.secondary_clicked() {
            // The menu is for everything that is selected, and its Rename for this one.
            self.commands.push(match selected {
                true => Command::AddSelected(vec![index]),
                false => Command::Select(Some(index)),
            });
        }
        if response.double_clicked() {
            self.commands.push(Command::Rename);
        }
        let eye = Rect::from_center_size(
            response.rect.right_center() - vec2(17.0, 0.0),
            vec2(28.0, 22.0),
        );
        let click = ui.interact(eye, response.id.with("eye"), Sense::click());
        let icon = if hidden { icons::SHUT } else { icons::EYE };
        let color = match selected {
            _ if click.hovered() => BRIGHT,
            true => ON_SELECTED,
            false => SOFT,
        };
        icon.paint(
            ui.painter(),
            Rect::from_center_size(eye.center(), Vec2::splat(14.0)),
            color,
        );
        let show = if hidden { "Show" } else { "Hide" };
        if click.on_hover_text(show).clicked() {
            self.commands.push(Command::ToggleHidden(index));
        }
        response.context_menu(|ui| {
            tall_menu(ui, |ui| self.object_menu(ui, editable));
        });
    }

    fn middle(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        self.document_tabs(ui, &self.scene_tab());
        bar(ui, 32.0, PANEL, 6.0, |ui| {
            let editable = self.can_edit();
            // A camera has no size.
            let camera = self.selected.len() == 1 && self.selected_camera().is_some();
            for (icon, hint, tool) in TOOLS {
                let sizes_camera = camera && tool == Tool::Scale;
                let hint = match sizes_camera {
                    true => "A camera has no size",
                    false => hint,
                };
                let editable = editable && !sizes_camera;
                let look = match self.tool == tool && editable {
                    true => Look::Selected,
                    false => Look::Plain,
                };
                if icon_button(ui, icon, hint, look, editable).clicked() {
                    self.tool = tool;
                }
            }
            separator(ui);
            let look = if self.snapping {
                Look::Selected
            } else {
                Look::Plain
            };
            let hint = format!("Snap to steps: 0.25 m, 15° and 0.1  (or hold {COMMAND})");
            if icon_button(ui, icons::SNAP, &hint, look, editable).clicked() {
                self.snapping = !self.snapping;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = "Settings for this picture";
                let look = match self.tab {
                    Tab::Render => Look::Selected,
                    _ => Look::Plain,
                };
                if icon_button(ui, icons::GEAR, hint, look, true).clicked() {
                    self.tab = Tab::Render;
                }
                // Next to the tools in a small window, there is only room for the chosen one, or
                // for none. The menus at the top and a right click in the scene have them too.
                let room = ui.available_width();
                if room >= 350.0 {
                    self.mode_buttons(ui);
                } else if room >= 105.0 {
                    self.mode_menu(ui);
                }
                ui.add_space(6.0);
                if ui.available_width() >= self.view_button_width(ui) {
                    self.view_button(ui);
                }
            });
        });
        self.mesh_bar(ui);
        self.viewport_area(ui);
    }

    fn viewport_area(&mut self, ui: &mut Ui) {
        let rect = ui.available_rect_before_wrap();
        self.viewport.rect = rect;
        self.follow_pilot();
        self.set_viewport(rect);
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        paint_scene(ui, rect);
        // Before the camera, which only turns if no handle is held.
        if self.can_edit() {
            self.select_or_drag(ui, &response);
        }
        self.navigate(ui, &response);
        // The camera may have moved since.
        self.follow_pilot();
        self.set_viewport(rect);
        if self.can_edit() {
            self.paint_cameras(&ui.painter_at(rect));
            self.paint_sun(&ui.painter_at(rect));
            self.paint_selection(ui);
        }
        self.viewport_menu(ui, &response);
        self.paint_pilot(ui);
        if self.piloted().is_none() {
            self.paint_axes(ui, rect);
        }
        self.show_previews(ui);
        self.pilot_bar(ui);
        // Below the bar of a piloted camera.
        let top = if self.piloted().is_some() { 46.0 } else { 8.0 };
        self.paint_frame_rate(ui, rect.min + vec2(8.0, top));
        if self.can_edit() {
            self.paint_mesh_warning(ui);
        }
        self.screenshot_window(ui, rect);
        if self.play != Play::Stopped {
            let line = rect.with_max_y(rect.top() + 2.0);
            ui.painter().rect_filled(line, 0.0, GO);
        } else if self.is_recording() {
            let line = rect.with_max_y(rect.top() + 2.0);
            ui.painter().rect_filled(line, 0.0, HALT);
        }
        let (samples, enough) = self.pictures.progress;
        let note = if self.flying {
            Some("W A S D to move, Q and E for down and up, Shift to go faster".into())
        } else if enough > 0 && self.pictures.screen.is_none() {
            Some(format!(
                "Screenshot: {samples} of {enough} samples. Esc stops it."
            ))
        } else {
            let pilot = || self.pilot_note().map(String::from);
            self.path_progress().or_else(pilot)
        };
        if let Some(note) = note {
            note_at(ui, rect, &note);
        }
    }

    fn navigate(&mut self, ui: &Ui, response: &Response) {
        let moved = ui.input(|input| input.pointer.delta());
        if response.dragged_by(PointerButton::Middle) {
            self.pan(moved);
        }
        if ui.input(|input| input.pointer.button_pressed(PointerButton::Secondary)) {
            self.flew = false;
        }
        // The window sees when it is let go: until then, all keys are for flying.
        if response.contains_pointer()
            && !self.is_following()
            && ui.input(|input| {
                // After a quick click, the button is up again already.
                input.pointer.button_pressed(PointerButton::Secondary)
                    && input.pointer.secondary_down()
            })
        {
            self.flying = true;
        }
        if response.dragged_by(PointerButton::Primary)
            && self.drag.is_none()
            && self.select_box.is_none()
            && !self.is_following()
            && !(self.editing.as_ref()).is_some_and(|editing| editing.box_from.is_some())
        {
            self.orbit(moved);
        }
        if !response.contains_pointer() {
            return;
        }
        let events = ui.input(|input| input.events.clone());
        for event in events {
            match event {
                Event::Zoom(factor) => self.zoom(factor),
                Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                    ..
                } => match unit {
                    // A trackpad. Only a mouse wheel moves in whole lines.
                    MouseWheelUnit::Point if modifiers.shift => self.pan(delta),
                    MouseWheelUnit::Point if modifiers.command || modifiers.ctrl => {
                        self.zoom((delta.y * 0.01).exp());
                    }
                    MouseWheelUnit::Point => self.orbit(delta),
                    _ => self.zoom((delta.y * 0.12).exp()),
                },
                _ => {}
            }
        }
    }

    fn select_or_drag(&mut self, ui: &Ui, response: &Response) {
        if self.model_with_mouse(ui, response) {
            return;
        }
        let (pointer, modifiers) = ui.input(|input| (input.pointer.clone(), input.modifiers));
        if response.clicked()
            && self.editing.is_none()
            && let Some(point) = pointer.interact_pos()
        {
            let adds = modifiers.shift || modifiers.command;
            let picked = self.pick(point);
            match picked {
                Some(index) if adds => self.commands.push(Command::ToggleSelected(index)),
                // Missing an object doesn't lose the others.
                None if adds => {}
                index => self.commands.push(Command::Select(index)),
            }
            let object = picked.and_then(|index| self.document.objects.get(index));
            let can_start = !adds && object.is_some_and(Object::can_be_modelled);
            if response.double_clicked() && can_start {
                self.commands.push(Command::Mesh(MeshCommand::Toggle));
            }
        }
        if response.drag_started_by(PointerButton::Primary)
            && modifiers.shift
            && self.editing.is_none()
        {
            self.select_box = pointer.press_origin();
        }
        if let (Some(from), Some(to)) = (self.select_box, pointer.latest_pos()) {
            let area = Rect::from_two_pos(from, to).intersect(response.rect);
            let (fill, edge) = (FOCUS.gamma_multiply(0.15), Stroke::new(1.0, FOCUS));
            let inside = egui::StrokeKind::Inside;
            ui.painter().rect(area, 0.0, fill, edge, inside);
            if !pointer.primary_down() {
                self.select_box = None;
                let found = self.objects_in(area);
                self.commands.push(Command::AddSelected(found));
            }
        }
        if response.drag_started_by(PointerButton::Primary)
            && !modifiers.alt
            && self.select_box.is_none()
            && let Some(point) = pointer.press_origin()
            && let Some(handle) = self.handle_at(point)
        {
            self.start_drag(handle, point, modifiers.shift);
        }
        if self.drag.is_some() {
            if let Some(point) = pointer.latest_pos() {
                self.drag_to(point, self.snapping != modifiers.command);
            }
            if !pointer.primary_down() {
                self.end_drag(true);
            }
        }
        self.drop_on_scene(ui, response);
    }

    fn paint_selection(&self, ui: &Ui) {
        let painter = ui.painter_at(self.viewport.rect);
        if let Some((line, keys)) = self.trajectory() {
            for ends in line.windows(2) {
                if let Some(line) = self.viewport.line(ends[0], ends[1]) {
                    painter.line_segment(line, Stroke::new(1.5, FOCUS));
                }
            }
            for place in keys
                .into_iter()
                .filter_map(|key| self.viewport.project(key))
            {
                painter.circle(place, 3.0, FOCUS, Stroke::new(1.0, GAP));
            }
        }
        let edges = [(3.5, Color32::from_rgb(7, 9, 12)), (1.8, OUTLINE)];
        if self.editing.is_some() {
            self.paint_mesh(ui);
        }
        // More lines than this can't be told apart, and would take long to draw.
        const MOST: usize = 100;
        let seen = self.selected.iter().rev();
        let seen = seen.filter(|_| self.editing.is_none());
        let seen = seen.filter(|&&index| self.is_shown(index));
        let seen = seen.map(|&index| &self.document.objects[index]);
        for object in seen.take(MOST) {
            if let Some(outline) = self.outline(object) {
                for (width, color) in edges {
                    let stroke = Stroke::new(width, color);
                    painter.add(egui::Shape::closed_line(outline.clone(), stroke));
                }
                continue;
            }
            // Too close to see all of it, so only the edges of its box are cut off correctly.
            let corners = self.box_around(object);
            for corner in 0..8 {
                for other in [1, 2, 4].map(|side| corner | side) {
                    if other != corner
                        && let Some(line) = self.viewport.line(corners[corner], corners[other])
                    {
                        painter.line_segment(line, Stroke::new(1.5, OUTLINE));
                    }
                }
            }
        }
        let held = self.drag.as_ref().map(|drag| drag.handle);
        let hovered = || self.handle_at(ui.input(|input| input.pointer.hover_pos())?);
        let lit = held.or_else(hovered);
        let color = |axis: usize| match lit == Some(Handle::Axis(axis)) {
            true => Color32::WHITE,
            false => AXES[axis],
        };
        for axis in 0..3 {
            if let Some(ring) = self.ring(axis) {
                painter.add(egui::Shape::closed_line(
                    ring,
                    Stroke::new(2.2, color(axis)),
                ));
            }
        }
        let Some((center, ends)) = self.arrows() else {
            return;
        };
        for (axis, end) in ends.into_iter().enumerate() {
            let Some([from, to]) = self.viewport.line(center, end) else {
                continue;
            };
            let color = color(axis);
            painter.line_segment([from, to], Stroke::new(2.4, color));
            let along = (to - from).normalized();
            // Seen from its end, an arrow has no direction.
            if (to - from).length() < 8.0 {
                continue;
            }
            let side = along.rot90();
            let points = if self.tool == Tool::Scale {
                let side = side * 5.0;
                vec![
                    to - side,
                    to + side,
                    to + side + along * 10.0,
                    to - side + along * 10.0,
                ]
            } else {
                vec![
                    to + along * 13.0,
                    to - along * 2.0 + side * 6.0,
                    to - along * 2.0 - side * 6.0,
                ]
            };
            painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
        }
        if let Some(middle) = self.viewport.project(center) {
            let lit = lit == Some(Handle::Middle);
            let color = if lit { Color32::WHITE } else { OUTLINE };
            painter.circle_filled(middle, if lit { 6.0 } else { 4.5 }, color);
        }
    }

    /// Small axes that show where the camera looks. A click looks along one of them.
    fn paint_axes(&mut self, ui: &mut Ui, rect: Rect) {
        let center = rect.right_top() + vec2(-46.0, 46.0);
        let mut axes: Vec<_> = axes_in_view(&self.camera).into_iter().enumerate().collect();
        // The one that points away is behind the others.
        axes.sort_by(|(_, a), (_, b)| a.z.total_cmp(&b.z));
        for (index, axis) in axes {
            let end = center + vec2(axis.x, -axis.y) * 26.0;
            let area = Rect::from_center_size(end, Vec2::splat(16.0));
            let view = [View::Right, View::Top, View::Front][index];
            let response = ui.interact(area, Id::unique(("axis", index)), Sense::click());
            if response.on_hover_text(view.name()).clicked() {
                self.commands.push(Command::Look(view));
            }
            let painter = ui.painter_at(rect);
            painter.line_segment([center, end], Stroke::new(2.0, AXES[index]));
            painter.circle_filled(end, 7.5, AXES[index]);
            let name = ["X", "Y", "Z"][index];
            painter.text(end, Align2::CENTER_CENTER, name, bold(11.0), GAP);
        }
    }

    fn right_side(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        const TABS: [Tab; 3] = [Tab::Inspector, Tab::World, Tab::Render];
        let chosen = TABS.iter().position(|tab| *tab == self.tab).unwrap_or(0);
        if let Some(clicked) = tabs(ui, &["Inspector", "World", "Render"], chosen) {
            self.tab = TABS[clicked];
        }
        let editable = self.can_edit();
        ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| match self.tab {
                Tab::Render => self.render_tab(ui),
                _ if self.example.is_some() => {
                    empty(ui, "An example can't be changed. Edit a copy of it.")
                }
                Tab::World => {
                    ui.add_enabled_ui(editable, |ui| self.world_tab(ui));
                }
                Tab::Inspector => {
                    ui.add_enabled_ui(editable, |ui| self.inspector(ui));
                }
            });
    }

    /// The button that adds a key for a property, or removes it.
    pub(crate) fn mark(&self, ui: &mut Ui, property: Property, clicked: &mut Option<Property>) {
        if key_button(ui, property, self.key_state(property)) {
            *clicked = Some(property);
        }
    }

    fn inspector(&mut self, ui: &mut Ui) {
        if let (Some(asset), true) = (self.materials.asset, self.selected.is_empty()) {
            return self.asset_inspector(ui, asset);
        }
        let rename = std::mem::take(&mut self.rename);
        let count = self.selected.len();
        let (Some(&index), Some(object)) = (self.selected.last(), self.selected_object()) else {
            return empty(
                ui,
                "Nothing is selected. Click an object to see and change it here.",
            );
        };
        let mut shown = self.shown(object);
        let object = &mut shown.clone();
        let usual = Object::new(object.shape);
        let kind = object.kind();
        bar(ui, 36.0, PANEL, 10.0, |ui| {
            let (square, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            shape_icon(object.shape).paint(ui.painter(), square, TEXT);
            ui.add_space(5.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(soft(kind).size(SMALL));
                ui.add_space(5.0);
                let field = TextEdit::singleline(&mut object.name)
                    .font(bold(13.0))
                    .text_color(BRIGHT)
                    .margin(Margin::symmetric(7, 4))
                    .desired_width(ui.available_width());
                let response = ui.add(field);
                if rename {
                    response.request_focus();
                }
                if response.lost_focus() && object.name.trim().is_empty() {
                    object.name = object.shape.name().into();
                }
            });
        });
        if count > 1 {
            Frame::new()
                .inner_margin(Margin::symmetric(12, 4))
                .show(ui, |ui| {
                    let text = format!(
                        "One of {} selected objects. Changes here, except the name, are made to all.",
                        grouped(count)
                    );
                    ui.label(soft(text));
                });
        }
        self.mesh_section(ui);
        // It can have changed the mesh already.
        shown.mesh.clone_from(&self.document.objects[index].mesh);
        object.mesh.clone_from(&shown.mesh);
        let mut key = None;
        let mut new_shape = false;
        let meters = Range {
            limits: -1e5..=1e5,
            speed: 0.02,
            unit: "In meters. Drag, or click and type.",
        };
        let degrees = Range {
            limits: -3600.0..=3600.0,
            speed: 0.5,
            unit: "In degrees. Drag, or click and type.",
        };
        let factor = Range {
            limits: 0.001..=1e4,
            speed: 0.01,
            unit: "Drag, or click and type.",
        };
        if object.shape == Shape::Sun {
            self.sun_sections(ui, object, &mut key);
        } else if object.shape == Shape::Sky {
            self.sky_sections(ui, object);
        }
        if !object.shape.is_far() {
            section(ui, "Transform", |ui| {
                let zero = glam::Vec3::ZERO;
                self.mark(ui, Property::Location, &mut key);
                vector(ui, "Location", &mut object.position, zero, &meters);
                self.mark(ui, Property::Rotation, &mut key);
                vector(ui, "Rotation", &mut object.rotation, zero, &degrees);
                if object.shape != Shape::Camera {
                    self.mark(ui, Property::Scale, &mut key);
                    vector(ui, "Scale", &mut object.scale, usual.scale, &factor);
                }
            });
        }
        if object.shape == Shape::Generator {
            self.generator_sections(ui, index, object);
        } else if object.shape.is_far() {
            // Their sections are above.
        } else if object.shape == Shape::Camera {
            self.camera_section(ui, index, object);
        } else if object.shape == Shape::Lamp {
            section(ui, "Light", |ui| {
                self.mark(ui, Property::Color, &mut key);
                color(ui, "Color", &mut object.color, usual.color);
                self.mark(ui, Property::Power, &mut key);
                number(
                    ui,
                    "Power",
                    &mut object.power,
                    usual.power,
                    0.0..=1000.0,
                    true,
                );
                self.mark(ui, Property::Reach, &mut key);
                number(
                    ui,
                    "Reach",
                    &mut object.reach,
                    usual.reach,
                    0.1..=200.0,
                    true,
                );
            });
        } else if object.shape.is_particles() {
            section(ui, object.shape.name(), |ui| {
                self.mark(ui, Property::Color, &mut key);
                color(ui, "Color", &mut object.color, usual.color);
                number(
                    ui,
                    "Amount",
                    &mut object.power,
                    usual.power,
                    0.0..=1000.0,
                    true,
                );
                if object.shape != Shape::Dust {
                    number(
                        ui,
                        "Reach",
                        &mut object.reach,
                        usual.reach,
                        0.1..=200.0,
                        true,
                    );
                }
                number(
                    ui,
                    "In wind",
                    &mut object.sway,
                    usual.sway,
                    0.0..=5.0,
                    false,
                );
                ui.label(soft(match object.shape {
                    Shape::Dust => {
                        "Fills its box. In the Hierarchy it can be chosen without the things in it. \
                         Path tracing leaves it out."
                    }
                    _ => "Come out of its box, and move while the scene plays. Path tracing leaves \
                          them out.",
                }));
            });
        } else if object.shape == Shape::Water {
            section(ui, "Water", |ui| {
                self.mark(ui, Property::Color, &mut key);
                color(ui, "Color", &mut object.color, usual.color);
                self.mark(ui, Property::Rough, &mut key);
                number(
                    ui,
                    "Rough",
                    &mut object.roughness,
                    usual.roughness,
                    0.03..=1.0,
                    false,
                );
                number(
                    ui,
                    "Clear to",
                    &mut object.reach,
                    usual.reach,
                    0.1..=200.0,
                    true,
                );
                number(ui, "Waves", &mut object.sway, usual.sway, 0.0..=5.0, false);
                ui.label(soft(
                    "The wind in the World tab makes the waves. Path tracing leaves water out.",
                ));
            });
        } else {
            section(ui, "Material", |ui| {
                let has_material = self.object_material(ui, &shown);
                if has_material || object.shape == Shape::Model {
                    return;
                }
                self.mark(ui, Property::Color, &mut key);
                color(ui, "Color", &mut object.color, usual.color);
                self.mark(ui, Property::Rough, &mut key);
                number(
                    ui,
                    "Rough",
                    &mut object.roughness,
                    usual.roughness,
                    0.03..=1.0,
                    false,
                );
                // The surface below keeps its own light, and paint is no metal.
                if object.shape == Shape::Decal {
                    return;
                }
                let reset = property(
                    ui,
                    "Through",
                    object.translucent != usual.translucent,
                    |ui| {
                        slider(ui, &mut object.translucent, 0.0..=1.0, false, "").on_hover_text(
                            "How much light shines through to the other side, as in a leaf. Not for \
                             what glows",
                        );
                    },
                );
                if reset {
                    object.translucent = usual.translucent;
                }
                let reset = property(
                    ui,
                    "Subsurface",
                    object.subsurface != usual.subsurface,
                    |ui| {
                        let limits = 0.0..=crate::subsurface::FURTHEST;
                        slider(ui, &mut object.subsurface, limits, false, " mm").on_hover_text(
                            "How far light gets inside, as in skin, which has about 4 mm. Seen with \
                             the technique Subsurface scattering, and not for what glows",
                        );
                    },
                );
                if reset {
                    object.subsurface = usual.subsurface;
                }
                self.mark(ui, Property::Glow, &mut key);
                number(ui, "Glow", &mut object.glow, usual.glow, 0.0..=50.0, true);
                property(ui, "Metal", false, |ui| {
                    check(ui, &mut object.metallic, "");
                });
            });
        }
        if object.shape == Shape::Decal {
            section(ui, "Decal", |ui| {
                ui.label(soft(
                    "Puts its material on every surface in its box that faces its upper side. A \
                     transparent image keeps its shape. Path tracing leaves decals out.",
                ));
            });
        }
        let stands =
            |shape| !matches!(shape, Shape::Camera | Shape::Generator) && !Shape::is_far(shape);
        section(ui, "Object", |ui| {
            if let Some(model) = &object.model {
                property(ui, "File", false, |ui| {
                    let name = model.file_name().unwrap_or_default().to_string_lossy();
                    let label = egui::Label::new(soft(name)).truncate();
                    ui.add(label).on_hover_text(model.display().to_string());
                });
            } else if object.mesh.is_some() || stands(object.shape) {
                property(ui, "Shape", false, |ui| {
                    Popup::menu(&drop_button(ui, kind)).show(|ui| {
                        let shapes = SHAPES.into_iter();
                        // Cameras and the like are something else.
                        let shapes = shapes.filter(|(_, shape)| stands(*shape));
                        for (name, shape) in shapes {
                            let chosen = object.mesh.is_none() && object.shape == shape;
                            if menu_item(ui, name, "", chosen, true) {
                                object.shape = shape;
                                let new = Object::new(shape);
                                (object.sway, object.reach, object.power) =
                                    (new.sway, new.reach, new.power);
                                object.translucent = new.translucent;
                                object.mesh = None;
                                new_shape = true;
                            }
                        }
                    });
                });
            }
            property(ui, "Visible", false, |ui| {
                let mut visible = !object.hidden;
                let visible_box = check(ui, &mut visible, "");
                if object.shape == Shape::Camera {
                    let text = "Hides it in the viewport. It can still take pictures.";
                    visible_box.on_hover_text(text);
                }
                object.hidden = !visible;
            });
        });
        // Both are only seen while the scene plays.
        let moves = stands(object.shape);
        let physics = |ui: &mut Ui| {
            if object.shape == Shape::Decal {
                ui.label(soft("Nothing can touch a decal."));
                return;
            }
            if object.shape.is_particles() {
                ui.label(soft("Everything goes through these."));
                return;
            }
            if object.shape == Shape::Water {
                ui.label(soft("Everything falls through water."));
                return;
            }
            if object.shape == Shape::Grass {
                ui.label(soft("Everything goes through grass."));
                return;
            }
            const BODIES: [(&str, Body, &str); 3] = [
                ("None", Body::None, "Others go through"),
                ("Fixed", Body::Fixed, "Stays in place"),
                ("Moving", Body::Moving, "Falls and collides"),
            ];
            property(ui, "Body", false, |ui| {
                let name = BODIES.iter().find(|(_, body, _)| *body == object.body);
                Popup::menu(&drop_button(ui, name.map_or("", |(name, ..)| name))).show(|ui| {
                    for (name, body, about) in BODIES {
                        if menu_item(ui, name, about, object.body == body, true) {
                            object.body = body;
                        }
                    }
                });
            });
            if object.shape == Shape::Tree && object.body != Body::None {
                ui.label(soft("Others only hit the trunk."));
            }
            if (object.shape == Shape::Model || object.mesh.is_some())
                && object.body == Body::Moving
            {
                ui.label(soft("Collides without its dents and holes."));
            }
            if object.body == Body::Moving {
                number(ui, "Mass", &mut object.mass, 1.0, 0.01..=1000.0, true);
            }
            if object.body != Body::None {
                number(ui, "Bounce", &mut object.bounce, 0.0, 0.0..=1.0, false);
            }
        };
        if moves {
            section(ui, "Physics", physics);
        }
        let motion = |ui: &mut Ui| {
            if object.body == Body::Moving
                && !matches!(object.shape, Shape::Grass | Shape::Decal | Shape::Water)
                && !object.shape.is_particles()
            {
                ui.label(soft(match object.tracks.is_empty() {
                    true => "Physics moves this object.",
                    false => {
                        "Physics moves this object in the game, instead of its keys for location, \
                         rotation and scale."
                    }
                }));
                return;
            }
            let [width, depth] = &mut object.circle;
            for (name, value, limits) in [
                ("Turning", &mut object.turning, -360.0..=360.0),
                ("Tumbling", &mut object.tumbling, -360.0..=360.0),
                ("Circling", &mut object.circling, -360.0..=360.0),
                ("Circle X", width, 0.0..=50.0),
                ("Circle Z", depth, 0.0..=50.0),
                ("Start", &mut object.circle_start, 0.0..=360.0),
            ] {
                number(ui, name, value, 0.0, limits, false);
            }
            if !matches!(object.shape, Shape::Decal | Shape::Water) && !object.shape.is_particles()
            {
                number(ui, "Sway", &mut object.sway, usual.sway, 0.0..=5.0, false);
            }
        };
        if moves {
            section(ui, "Motion", motion);
        }
        if new_shape {
            self.editing = None;
        }
        if *object != shown {
            for &other in &self.selected.clone() {
                let Some(known) = self.document.objects.get(other).filter(|_| other != index)
                else {
                    continue;
                };
                let before = self.shown(known);
                let mut after = before.clone();
                after.take_changes(&shown, object);
                if after != before {
                    self.change(other, after);
                }
            }
            let object = std::mem::take(object);
            self.change(index, object);
        }
        let action = key.map(|property| Command::Animate(Action::ToggleKey(property)));
        self.commands.extend(action);
    }

    fn world_tab(&mut self, ui: &mut Ui) {
        // The longest name, Wind direction, has to fit.
        const NAME: f32 = 94.0;
        let world = &mut self.document.world;
        let usual = World::default();
        section(ui, "Air", |ui| {
            wide_number(ui, "Fog", NAME, &mut world.fog, usual.fog, 0.0..=0.5, true);
            let (weather, usual) = (&mut world.weather, usual.weather);
            wide_number(
                ui,
                "Fog height",
                NAME,
                &mut weather.fog_height,
                usual.fog_height,
                0.0..=1000.0,
                false,
            );
            wide_number(
                ui,
                "Clouds",
                NAME,
                &mut weather.clouds,
                usual.clouds,
                0.0..=1.0,
                false,
            );
            wide_number(
                ui,
                "Cloud height",
                NAME,
                &mut weather.cloud_height,
                usual.cloud_height,
                200.0..=5000.0,
                false,
            );
            wide_number(
                ui,
                "Wind",
                NAME,
                &mut weather.wind,
                usual.wind,
                0.0..=40.0,
                false,
            );
            wide_number(
                ui,
                "Wind direction",
                NAME,
                &mut weather.wind_direction,
                usual.wind_direction,
                0.0..=360.0,
                false,
            );
            if !self.settings.has("volumetrics") {
                ui.label(soft(
                    "Fog height and clouds are seen with Fog and clouds on in the Render tab.",
                ));
            }
            if !self.settings.has("wind") {
                ui.label(soft("Plants sway with Wind on in the Render tab."));
            }
        });
        section(ui, "Camera", |ui| {
            wide_number(
                ui,
                "Exposure",
                NAME,
                &mut world.exposure,
                usual.exposure,
                0.05..=10.0,
                true,
            );
        });
        section(ui, "Look", |ui| {
            let (look, usual) = (&mut world.look, usual.look);
            let reset = property(ui, "Look", *look != usual, |ui| {
                let name = look.name().unwrap_or("Your own");
                Popup::menu(&drop_button(ui, name)).show(|ui| {
                    for (name, ready) in LOOKS {
                        if ui.selectable_label(*look == ready, name).clicked() {
                            *look = ready;
                        }
                    }
                });
            });
            if reset {
                *look = usual;
            }
            flag(ui, "Film tones", &mut look.film_tone, usual.film_tone);
            for (name, value, usual, limits) in [
                ("Bloom", &mut look.bloom, usual.bloom, 0.0..=1.0),
                ("Contrast", &mut look.contrast, usual.contrast, 0.5..=2.0),
                (
                    "Saturation",
                    &mut look.saturation,
                    usual.saturation,
                    0.0..=2.0,
                ),
                (
                    "Warmth",
                    &mut look.temperature,
                    usual.temperature,
                    -1.0..=1.0,
                ),
                ("Tint", &mut look.tint, usual.tint, -1.0..=1.0),
                ("Vignette", &mut look.vignette, usual.vignette, 0.0..=1.0),
                ("Grain", &mut look.grain, usual.grain, 0.0..=1.0),
            ] {
                number(ui, name, value, usual, limits, false);
            }
            if !self.settings.has("film") {
                ui.label(soft("Only seen with Film look on in the Render tab."));
            }
        });
    }

    fn render_tab(&mut self, ui: &mut Ui) {
        section(ui, "Picture", |ui| {
            property(ui, "Mode", false, |ui| self.mode_menu(ui));
            property(ui, "Quality", false, |ui| {
                let name = preset_name(self.settings);
                Popup::menu(&drop_button(ui, &name)).show(|ui| presets(ui, &mut self.settings));
            });
            property(ui, "Drawn at", false, |ui| self.scale(ui));
        });
        if self.is_path_tracing() {
            self.path_sections(ui);
        }
        section(ui, "Techniques", |ui| {
            for (index, (name, _)) in TECHNIQUES.iter().enumerate() {
                let mut on = self.has(name);
                let Technique { title, about, .. } = *technique(name);
                let shown = ui.add_enabled_ui(self.can(name), |ui| check(ui, &mut on, title));
                let response = shown.inner.on_disabled_hover_text(why_not(name));
                if response.on_hover_text(about).changed() {
                    self.settings.toggle(index);
                }
            }
        });
        Frame::new()
            .inner_margin(Margin::symmetric(8, 8))
            .show(ui, |ui| {
                if self.is_path_tracing() {
                    let text = "A path-traced or static picture only follows Sun, Lamps, Sky, Automatic exposure and Film look.";
                    ui.label(soft(text));
                    ui.add_space(6.0);
                }
                if ui.button("Render Settings…").clicked() {
                    self.commands.push(Command::ShowSettings(Page::Render));
                }
            });
    }

    /// False if this computer can't do a technique.
    pub fn can(&self, technique: &str) -> bool {
        match technique {
            PAGED => self.can_page_shadows,
            _ => !NEEDS_RAYS.contains(&technique) || self.can_bounce_light,
        }
    }

    /// True if a technique is on and this computer can do it.
    pub fn has(&self, technique: &str) -> bool {
        self.settings.has(technique) && self.can(technique)
    }

    /// How the path-traced picture is made.
    fn path_sections(&mut self, ui: &mut Ui) {
        // Each mode has a denoiser of its own. The settings show both.
        let other = match self.mode() {
            Mode::Static => DENOISE,
            _ => DENOISE_STATIC,
        };
        let options = || OPTIONS.iter().filter(|option| option.name != other);
        for group in GROUPS {
            section(ui, group, |ui| {
                for option in options().filter(|option| option.group == group) {
                    let paths = &mut self.path_settings;
                    let changed = option.is_changed(*paths);
                    let row = ui.scope(|ui| {
                        let name = match option.name {
                            DENOISE_STATIC => DENOISE,
                            name => name,
                        };
                        property(ui, name, changed, |ui| path_value(ui, option, paths))
                    });
                    if row.inner {
                        option.put_back(paths);
                    }
                    let about = format!("{} {}", option.about, option.more);
                    row.response.on_hover_text(about);
                }
            });
        }
    }

    /// The size that the picture is drawn at.
    pub fn scale(&mut self, ui: &mut Ui) {
        if self.settings.has("upscaling") && !self.can_upscale {
            let text = "Upscaling needs MetalFX, which this computer doesn't have.";
            ui.label(soft("100%")).on_hover_text(text);
            return;
        }
        // Every new size needs new textures, so it changes when the slider is let go.
        let id = Id::unique("dragged scale");
        let dragged = ui.data(|data| data.get_temp::<f32>(id));
        let mut scale = dragged.unwrap_or(self.settings.scale as f32);
        let limits = *SCALES.start() as f32..=*SCALES.end() as f32;
        let response = slider(ui, &mut scale, limits, false, "%");
        if response.is_pointer_button_down_on() {
            ui.data_mut(|data| data.insert_temp(id, scale));
        } else if dragged.is_some() || response.changed() {
            ui.data_mut(|data| data.remove::<f32>(id));
            self.settings.scale = scale.round() as u32;
        }
    }

    fn below(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let chosen = BELOW.iter().position(|(_, below)| *below == self.below);
        if let Some(clicked) = tabs(ui, &BELOW.map(|(name, _)| name), chosen.unwrap_or(0)) {
            self.open_below(BELOW[clicked].1);
        }
        match self.below {
            Below::Assets => self.assets(ui),
            Below::Console => self.console(ui),
            Below::Animation => self.animation_tab(ui),
        }
    }

    fn assets(&mut self, ui: &mut Ui) {
        const FOLDERS: [&str; 6] = ASSET_FOLDERS;
        // Its folder may be gone after undo.
        let own = match self.example {
            Some(_) => 0,
            None => self.document.asset_folders.len(),
        };
        if self.folder >= FOLDERS.len() + own {
            self.folder = 0;
        }
        self.name_the_new_folder();
        let title = self.asset_folder_title();
        let editable = self.can_edit();
        bar(ui, 32.0, PANEL, 11.0, |ui| {
            // In a small window, the search gets narrower first and then the title is cut off.
            let room = ui.available_width() - 330.0;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                search(ui, &mut self.searches[1], room.clamp(70.0, 200.0));
                ui.add_space(4.0);
                ui.add_enabled_ui(editable, |ui| {
                    if ui.button("Import Image…").clicked() {
                        self.act(Act::Import(None));
                    }
                    if ui.button("New Material").clicked() {
                        self.act(Act::New(Vec::new()));
                    }
                });
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(format!("Assets  /  {title}")).truncate());
                });
            });
        });
        let rect = ui.available_rect_before_wrap();
        // For the whole panel. Before the tiles, so that the menu of one of them wins.
        let panel = ui.allocate_rect(rect, Sense::hover());
        panel.container_context_menu(|ui| self.create_menu(ui, editable));
        let line = Stroke::new(1.0, LINE);
        ui.painter().hline(rect.x_range(), rect.top(), line);
        let left = rect.with_max_x(rect.left() + 148.0);
        ui.painter().vline(left.right(), left.y_range(), line);
        inside(ui, left.shrink2(vec2(0.0, 4.0)), |ui| {
            ScrollArea::vertical().id_salt("folders").show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let (materials, images) = match self.example {
                    Some(_) => (0, 0),
                    None => (self.document.materials.len(), self.document.images.len()),
                };
                let sky = self.far_object(Shape::Sky);
                let file =
                    sky.and_then(|index| self.document.objects[index].sky.as_ref()?.file.as_ref());
                let skies = usize::from(file.is_some() && self.example.is_none());
                let (shapes, scenes) = (SHAPES.len(), SCENES.len());
                let all = shapes + materials + images + scenes + skies;
                let sizes: [usize; 6] = [all, shapes, materials, images, scenes, skies];
                for (index, name) in FOLDERS.into_iter().enumerate() {
                    let row = Row {
                        icon: Some(icons::FOLDER),
                        text: name,
                        right: &sizes[index].to_string(),
                        selected: self.folder == index,
                        dim: false,
                        indent: 0.0,
                    };
                    let response = row.show(ui, 22.0, 10.0);
                    if response.clicked() {
                        self.folder = index;
                    }
                    // Dropped here, it leaves its folder.
                    if matches!(index, 0 | 2 | 3) {
                        self.drop_asset(&response, None, editable);
                    }
                    // The person's own folders come first, where a new one is seen at once.
                    if index == 0 {
                        self.asset_folder_rows(ui, FOLDERS.len(), editable);
                    }
                }
            });
        });
        let wanted = self.searches[1].to_lowercase();
        let found = |name: &str| name.to_lowercase().contains(&wanted);
        let adds = editable && self.materials.shown.is_none();
        inside(ui, rect.with_min_x(left.right() + 1.0).shrink(8.0), |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                ui.horizontal_wrapped(|ui| {
                    for (name, shape) in SHAPES {
                        if self.folder > 1 || !found(name) {
                            continue;
                        }
                        let adds = adds && !(shape.is_far() && self.far_object(shape).is_some());
                        let response = tile(ui, name, Some(shape_icon(shape)), adds);
                        if response.clicked() {
                            self.commands.push(Command::Add(shape, None));
                        }
                        if adds {
                            response.dnd_set_drag_payload(Asset::Shape(shape));
                        }
                        if response.dragged()
                            && let Some(point) = ui.ctx().pointer_latest_pos()
                        {
                            let layer = egui::LayerId::new(egui::Order::Tooltip, response.id);
                            let painter = ui.ctx().layer_painter(layer);
                            let square = Rect::from_center_size(point, Vec2::splat(28.0));
                            shape_icon(shape).paint(&painter, square, Color32::WHITE);
                        }
                        response.on_hover_text(match shape {
                            Shape::Camera => {
                                "Click to create it where you are looking from, or drag it into \
                                 the scene"
                            }
                            Shape::Generator => {
                                "Procedural Generation: places trees, rocks and other models by \
                                 rules. Click to add, or drag into the scene"
                            }
                            _ => "Click to add, or drag into the scene",
                        });
                    }
                    self.material_tiles(ui, &found);
                    if matches!(self.folder, 0 | 5) {
                        self.sky_tiles(ui, &found, editable);
                    }
                    for (id, about, _) in SCENES {
                        let name = scenes::title(id);
                        if !matches!(self.folder, 0 | 4) || !found(&name) {
                            continue;
                        }
                        let response = tile(ui, &name, None, true);
                        let picture = response.rect.with_max_y(response.rect.bottom() - 22.0);
                        example_picture(ui, id, picture);
                        if response.on_hover_text(about).clicked() {
                            self.commands.push(Command::OpenExample(id));
                        }
                    }
                });
            });
        });
    }

    /// What a right click in the assets offers, where nothing has a menu of its own.
    pub fn create_menu(&mut self, ui: &mut Ui, editable: bool) {
        let folder = FolderAct::New(Kind::Assets, Vec::new());
        self.new_folder_item(ui, "New Folder", folder, editable);
        let command = Command::Material(Act::New(Vec::new()));
        self.item(ui, "New Material", "", editable, command);
        menu_line(ui);
        let keys = format!("{SHIFT}{COMMAND}I");
        let command = Command::Material(Act::Import(None));
        self.item(ui, "Import Image…", &keys, editable, command);
        self.item(ui, "Import 3D Model…", "", editable, Command::Import);
    }

    fn console(&mut self, ui: &mut Ui) {
        const LEVELS: [(Level, Icon, &str, Color32); 3] = [
            (
                Level::Info,
                icons::INFO,
                "Messages",
                Color32::from_rgb(157, 180, 208),
            ),
            (Level::Warning, icons::WARN, "Warnings", WARNING),
            (Level::Error, icons::ERROR, "Errors", HALT),
        ];
        bar(ui, 32.0, PANEL, 6.0, |ui| {
            for (index, (level, icon, name, color)) in LEVELS.into_iter().enumerate() {
                let number = self
                    .messages
                    .iter()
                    .filter(|line| line.level == level)
                    .count();
                let galley =
                    ui.painter()
                        .layout_no_wrap(format!("{name}  {number}"), font(13.0), TEXT);
                let size = vec2(galley.size().x + 36.0, 24.0);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                let on = self.levels[index];
                let fill = match on {
                    true => BAR,
                    false if response.hovered() => HOVER,
                    false => Color32::TRANSPARENT,
                };
                ui.painter().rect_filled(rect, 3.0, fill);
                let middle = rect.left_center() + vec2(15.0, 0.0);
                icon.paint(
                    ui.painter(),
                    Rect::from_center_size(middle, Vec2::splat(14.0)),
                    color,
                );
                let place = pos2(rect.left() + 28.0, rect.center().y - galley.size().y / 2.0);
                let color = if on { TEXT } else { SOFT };
                ui.painter()
                    .galley_with_override_text_color(place, galley, color);
                if response.clicked() {
                    self.levels[index] = !on;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                search(ui, &mut self.searches[2], 200.0);
                ui.add_space(4.0);
                if ui.button("Clear").clicked() {
                    self.messages.clear();
                }
            });
        });
        let top = ui.cursor().top();
        ui.painter()
            .hline(ui.max_rect().x_range(), top, Stroke::new(1.0, LINE));
        let wanted = self.searches[2].to_lowercase();
        ScrollArea::vertical()
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                let mut dark = true;
                for message in &self.messages {
                    let index = message.level as usize;
                    if !self.levels[index] || !message.text.to_lowercase().contains(&wanted) {
                        continue;
                    }
                    dark = !dark;
                    let fill = if dark {
                        Color32::from_rgb(39, 41, 44)
                    } else {
                        PANEL
                    };
                    bar(ui, 22.0, fill, 10.0, |ui| {
                        let (_, icon, _, color) = LEVELS[index];
                        let (square, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                        icon.paint(ui.painter(), square, color);
                        ui.add_space(8.0);
                        ui.label(soft(format!(
                            "{}:{:02}",
                            message.time / 60,
                            message.time % 60
                        )));
                        ui.add_space(12.0);
                        ui.label(&message.text).on_hover_text(&message.text);
                    });
                }
            });
    }

    fn status(&mut self, ui: &mut Ui) {
        let time = self.time;
        let left = match self.play {
            Play::Playing | Play::Paused => {
                let state = match self.play {
                    Play::Paused => "Paused at",
                    _ => "Playing",
                };
                let physics = self.physics.as_ref().map_or(String::new(), |physics| {
                    let cost = physics.cost().as_secs_f32() * 1000.0;
                    format!(", physics {cost:.2} ms a step")
                });
                format!("{state} {time:.1} s{physics}. Stop puts everything back.")
            }
            Play::Stopped if self.is_recording() => {
                let time = self.shown_time();
                format!("Recording at {time:.2} s. Changes to an object become keys.")
            }
            Play::Stopped => {
                let selected = match self.selected_object() {
                    _ if self.materials.shown.is_some() => self.graph_status().unwrap_or_default(),
                    Some(_) if self.selected.len() > 1 => {
                        count(self.selected.len(), "object") + " selected"
                    }
                    Some(object) => format!("{} selected", object.name),
                    None if self.example.is_some() => "Example, edit a copy to change it".into(),
                    None => "Nothing selected".into(),
                };
                let unsaved = if self.is_unsaved() { ", not saved" } else { "" };
                selected + unsaved
            }
        };
        let mut right = match self.example {
            // What is seen is not the scene.
            _ if !self.is_scene_seen() => String::new(),
            Some(_) => String::new(),
            None => count(self.document.objects.len(), "object") + ", ",
        };
        right += &format!("{} triangles, ", grouped(self.triangles));
        right += &if self.is_path_tracing() {
            self.mode().name().to_lowercase()
        } else {
            let scale = match self.settings.has("upscaling") && !self.can_upscale {
                true => 100,
                false => self.settings.scale,
            };
            format!("{} quality, drawn at {scale}%", preset_name(self.settings))
        };
        if matches!(self.ai_tools.state, State::On { .. }) {
            right.insert_str(0, "AI tools can connect, ");
        }
        bar(ui, 22.0, STRIP, 10.0, |ui| {
            ui.label(soft(left).size(SMALL));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(soft(right).size(SMALL));
            });
        });
    }
}

/// The folders of the assets that are always there.
pub const ASSET_FOLDERS: [&str; 6] = ["All", "Shapes", "Materials", "Images", "Examples", "Skies"];

pub fn empty(ui: &mut Ui, text: &str) {
    Frame::new()
        .inner_margin(Margin::symmetric(12, 14))
        .show(ui, |ui| ui.label(soft(text)));
}

fn paint_scene(ui: &Ui, rect: Rect) {
    ui.painter().image(VIEWPORT, rect, WHOLE, Color32::WHITE);
}

/// Text over the scene, on a dark background so that it can be read on any color.
pub fn label_at(ui: &Ui, place: Pos2, align: Align2, text: &str) {
    let galley = ui.painter().layout_no_wrap(text.into(), font(13.0), TEXT);
    let rect = align.anchor_size(place, galley.size() + vec2(16.0, 6.0));
    let fill = FIELD.gamma_multiply(0.9);
    ui.painter().rect_filled(rect, 3.0, fill);
    ui.painter().galley(rect.min + vec2(8.0, 3.0), galley, TEXT);
}

/// A message over the scene about why something did nothing, centered below `top`.
pub fn warning_at(ui: &Ui, top: Pos2, width: f32, text: &str) {
    let galley = ui.painter().layout(text.into(), font(13.0), BRIGHT, width);
    let rect = Align2::CENTER_TOP.anchor_size(top, galley.size() + vec2(20.0, 10.0));
    let edge = Stroke::new(1.0, WARNING);
    let inside = egui::StrokeKind::Inside;
    ui.painter().rect(rect, 3.0, FIELD, edge, inside);
    ui.painter()
        .galley(rect.min + vec2(10.0, 5.0), galley, BRIGHT);
}

/// Something in the assets.
pub fn tile(ui: &mut Ui, name: &str, icon: Option<Icon>, enabled: bool) -> Response {
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(82.0, 76.0), sense);
    let lit = enabled && response.hovered();
    let fill = if lit {
        Color32::from_rgb(60, 64, 68)
    } else {
        BAR
    };
    let color = match enabled {
        false => DIM,
        true if lit => BRIGHT,
        true => TEXT,
    };
    ui.painter().rect_filled(rect, 3.0, fill);
    let picture = rect.with_max_y(rect.bottom() - 22.0);
    ui.painter()
        .rect_filled(picture, 3.0, Color32::from_rgb(27, 29, 31));
    if let Some(icon) = icon {
        let square = Rect::from_center_size(picture.center(), Vec2::splat(26.0));
        icon.paint(ui.painter(), square, color);
    }
    let place = rect.with_min_y(picture.bottom()).shrink2(vec2(4.0, 0.0));
    text_in(ui, place, Align::Center, name, font(12.5), color);
    response
}

/// A picture of an example, which is read when it is first needed.
pub fn example_picture(ui: &Ui, name: &str, rect: Rect) {
    let id = Id::unique(("picture of", name));
    let known = ui.data(|data| data.get_temp::<egui::TextureHandle>(id));
    let texture = known.or_else(|| {
        let picture = scenes::picture(name)?;
        let options = egui::TextureOptions::LINEAR;
        let texture = ui.ctx().load_texture(name, picture, options);
        ui.data_mut(|data| data.insert_temp(id, texture.clone()));
        Some(texture)
    });
    let Some(texture) = texture else { return };
    // Fills the place, without the parts that don't fit.
    let [width, height] = texture.resolution().map(|size| size as f32);
    let shown = (rect.width() / rect.height()) / (width / height);
    let size = vec2(shown.min(1.0), (1.0 / shown).min(1.0));
    let part = Rect::from_center_size(pos2(0.5, 0.5), size);
    ui.painter().image(texture.id(), rect, part, Color32::WHITE);
}

/// The control for a value of the path tracer.
pub fn path_value(ui: &mut Ui, option: &PathOption, paths: &mut PathSettings) {
    match (option.value)(paths) {
        Value::Whole(value, limits) => {
            let mut shown = *value as f32;
            let fine = *limits.end() > 100;
            let limits = *limits.start() as f32..=*limits.end() as f32;
            let before = shown;
            let response = slider(ui, &mut shown, limits, fine, "");
            if response.changed() {
                // An arrow key moves less than one, which must not be rounded away.
                if !response.dragged() && shown.round() == before && shown != before {
                    shown = before + (shown - before).signum();
                }
                *value = shown.round() as u32;
            }
        }
        Value::Number(value, limits) => {
            slider(ui, value, limits, true, "");
        }
        Value::Switch(on) => {
            let is_missing = option.name == DENOISE_STATIC && still_denoiser::library().is_none();
            ui.add_enabled_ui(!is_missing, |ui| {
                let mut shown = *on && !is_missing;
                if check(ui, &mut shown, "").changed() {
                    *on = shown;
                }
            });
            if is_missing {
                let text = "Releases of Maximus come with Open Image Denoise. If you build it \
                            yourself, run ./get-denoiser.sh and start it again.";
                ui.label(soft("Not installed")).on_hover_text(text);
            }
        }
    }
}

pub fn preset_name(settings: Settings) -> String {
    settings.preset().map_or("Custom".into(), capitalized)
}

fn presets(ui: &mut Ui, settings: &mut Settings) {
    let current = settings.preset();
    for (name, _) in PRESETS {
        let preset = Settings::parse(name).expect("presets are known");
        let scale = format!("{}%", preset.scale);
        if menu_item(ui, &capitalized(name), &scale, current == Some(*name), true) {
            *settings = preset;
        }
    }
}

/// A menu in the bar at the top.
fn menu(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui)) {
    ui.menu_button(name, |ui| tall_menu(ui, content));
}

/// How a technique is explained to people.
pub struct Technique {
    pub name: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub more: &'static str,
    pub is_light: bool,
}

pub const NO_RAYS: &str = "This needs a graphics card with ray queries.";
const PAGED: &str = "virtualshadows";
/// What to say about a technique that this computer can't do.
pub fn why_not(technique: &str) -> &'static str {
    match technique {
        PAGED => "This needs a graphics card with clip distances.",
        _ => NO_RAYS,
    }
}
/// The techniques that need them.
pub const NEEDS_RAYS: [&str; 2] = ["gi", "manylights"];

/// In the order of the settings window. It explains every one of `TECHNIQUES`.
pub const EXPLAINED: [Technique; 28] = [
    Technique {
        name: "sun",
        title: "Sun",
        about: "Direct light from the sun.",
        more: "Without it, only lamps and the sky light the scene.",
        is_light: true,
    },
    Technique {
        name: "lights",
        title: "Lamps",
        about: "Direct light from the lamps in the scene.",
        more: "How strong and how far a lamp shines is set on each lamp.",
        is_light: true,
    },
    Technique {
        name: "sky",
        title: "Sky",
        about: "Light from the sky.",
        more: "Fills the shadows. Without Bounced light, not even a roof blocks it.",
        is_light: true,
    },
    Technique {
        name: "gi",
        title: "Bounced light",
        about: "Light bounces from one surface to the next.",
        more: "A red wall colors what is next to it, and a closed room is dark. Follows changes \
               within about a second. Needs a graphics card with ray queries.",
        is_light: true,
    },
    Technique {
        name: "lampshadows",
        title: "Lamp shadows",
        about: "Shadows cast by the two lamps that light most of what is around the camera.",
        more: "Each of the two lamps draws the scene in six directions.",
        is_light: true,
    },
    Technique {
        name: "manylights",
        title: "Shadows for every lamp",
        about: "Every lamp casts shadows, however many there are.",
        more: "Each pixel looks for one lamp whether something is in the way, and earlier frames \
               smooth the result. Replaces Lamp shadows. Needs a graphics card with ray queries.",
        is_light: true,
    },
    Technique {
        name: "shadows",
        title: "Shadows",
        about: "Shadows cast by the sun, sharper near the camera.",
        more: "Uses cascaded shadow maps.",
        is_light: true,
    },
    Technique {
        name: "gtao",
        title: "Contact shading",
        about: "Darkens the light from all around where things block it.",
        more: "Corners and the foot of objects look darker, as they do in real light.",
        is_light: true,
    },
    Technique {
        name: "reflections",
        title: "Reflections",
        about: "Smooth surfaces mirror what else is in the picture.",
        more: "Only what the camera sees can be mirrored. Everything else comes from the sky and \
               the bounced light, as without it.",
        is_light: true,
    },
    Technique {
        name: "virtualizedgeometry",
        title: "Virtualized geometry",
        about: "Draws each part of a mesh only as detailed as can be seen.",
        more: "Meshes are cut into clusters, which takes a moment the first time. Shadows still \
               use the whole meshes.",
        is_light: false,
    },
    Technique {
        name: "showclusters",
        title: "Show clusters",
        about: "Gives each cluster of virtualized geometry a color of its own.",
        more: "Only does something while Virtualized geometry is on.",
        is_light: false,
    },
    Technique {
        name: "virtualtexturing",
        title: "Virtual texturing",
        about: "Only keeps the parts of images that can be seen in graphics memory.",
        more: "Shows images with up to 4096 instead of 2048 pixels on each side. What comes into \
               view can be blurry for a moment.",
        is_light: false,
    },
    Technique {
        name: "culling",
        title: "Skip what is out of view",
        about: "Only draws what the camera can see.",
        more: "Changes the speed, not the picture.",
        is_light: false,
    },
    Technique {
        name: "lod",
        title: "Simpler meshes far away",
        about: "Draws simpler meshes where nobody can tell.",
        more: "Helps most in scenes with a great many objects.",
        is_light: false,
    },
    Technique {
        name: "impostors",
        title: "Impostors",
        about: "Draws small, distant objects as flat pictures of them.",
        more: "Each picture is taken once, from all around. Worth it in large scenes with detailed \
               models. Simple shapes, glowing things, materials made of nodes and images that repeat \
               every meter keep their meshes.",
        is_light: false,
    },
    Technique {
        name: "virtualshadows",
        title: "Virtual shadows",
        about: "Sharp shadows of the sun, close to the camera and far away.",
        more: "Only draws the parts of the shadow that the picture needs, and keeps them until \
               something moves. Replaces the usual shadow map of Shadows, which has to be on, except \
               on water, smoke and dust, and in fog that light shines through. \
               Needs a graphics card with clip distances.",
        is_light: true,
    },
    Technique {
        name: "volumetrics",
        title: "Fog and clouds",
        about: "Light shines through fog, and clouds drift across the sky.",
        more: "Shows beams of light where the sun or a lamp shines past something, fog that lies low, \
               and clouds with their shadows. World has the settings for them. Path tracing shows \
               even fog instead, and no clouds.",
        is_light: true,
    },
    Technique {
        name: "wind",
        title: "Wind",
        about: "Trees and grass sway in the wind.",
        more: "Moves everything whose Sway is above 0, while the scene plays. World says how the \
               wind blows. Bounced light, impostors and path tracing show plants standing still.",
        is_light: false,
    },
    Technique {
        name: "occlusion",
        title: "Occlusion culling",
        about: "Skips objects that are hidden behind others.",
        more: "Draws what the last frame showed, then compares everything else with that. The \
               picture stays the same. Virtualized geometry doesn't use it.",
        is_light: false,
    },
    Technique {
        name: "contactshadows",
        title: "Contact shadows",
        about: "Fine shadows where things touch.",
        more: "Looks for small things next to each point that are too fine for the other shadows. \
               For the sun with Shadows on, and for the lamps of Lamp shadows. Only sees what is in \
               the picture.",
        is_light: true,
    },
    Technique {
        name: "subsurface",
        title: "Subsurface scattering",
        about: "Light gets into skin and wax, which makes them soft.",
        more: "For objects and materials whose Subsurface is above 0. Light comes out next to \
               where it went in, red light the furthest. Only sees what is in the picture. Path \
               tracing leaves it out.",
        is_light: true,
    },
    Technique {
        name: "depthoffield",
        title: "Depth of field",
        about: "Blurs what is out of focus.",
        more: "Each camera has its own aperture and focus distance. The view of the editor focuses \
               on what is in its middle. Path tracing shows everything sharp.",
        is_light: false,
    },
    Technique {
        name: "motionblur",
        title: "Motion blur",
        about: "Blurs what moves, as in a film.",
        more: "Also when the camera moves. The shutter is open half of the time from one picture to \
               the next. Path tracing and saved pictures show everything sharp.",
        is_light: false,
    },
    Technique {
        name: "autoexposure",
        title: "Automatic exposure",
        about: "Shows dark places brighter and bright ones darker.",
        more: "Gets used to the light like an eye, faster when it gets brighter. A night still looks \
               darker than a day. Exposure in the World tab makes everything brighter or darker than \
               that. Works with path tracing too.",
        is_light: true,
    },
    Technique {
        name: "streaming",
        title: "World streaming",
        about: "Only keeps detailed models in graphics memory where the camera is close.",
        more: "The simplest version of every model stays, so distant things never disappear. For \
               worlds with many different models. Path tracing always has all of them.",
        is_light: false,
    },
    Technique {
        name: "film",
        title: "Film look",
        about: "The look of the World tab: glow, tones and colors.",
        more: "Costs nothing while the look is Plain. Path-traced pictures have it too.",
        is_light: false,
    },
    Technique {
        name: "clusters",
        title: "Lamp clusters",
        about: "Only lights a pixel with the lamps that reach it.",
        more: "Helps in scenes with many lamps.",
        is_light: false,
    },
    Technique {
        name: "upscaling",
        title: "Upscaling",
        about: "Sharpens the picture with earlier frames.",
        more: "Uses MetalFX. The engine can draw at a lower size and still show a sharp picture.",
        is_light: false,
    },
];

fn technique(name: &str) -> &'static Technique {
    let known = EXPLAINED.iter().find(|technique| technique.name == name);
    known.expect("every technique is explained")
}

pub fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// A number with commas, such as 1,234,567.
pub fn grouped(number: impl ToString) -> String {
    let digits = number.to_string();
    let groups = digits.as_bytes().rchunks(3).rev();
    let groups: Vec<_> = groups.map(String::from_utf8_lossy).collect();
    groups.join(",")
}

pub fn count(number: usize, name: &str) -> String {
    let end = if number == 1 { "" } else { "s" };
    format!("{} {name}{end}", grouped(number))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws one frame of the editor, and returns where each text is.
    fn draw(editor: &mut Editor, context: &egui::Context, events: Vec<egui::Event>) -> Texts {
        draw_in(editor, context, events, vec2(1280.0, 800.0))
    }

    /// The same in a window of another size.
    fn draw_in(
        editor: &mut Editor,
        context: &egui::Context,
        events: Vec<egui::Event>,
        size: Vec2,
    ) -> Texts {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        let mut output = context.run_ui(input, |ui| {
            editor.show(ui);
        });
        let text = |clipped: &egui::epaint::ClippedShape| match &clipped.shape {
            egui::Shape::Text(text) => {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                Some((text.galley.text().to_string(), rect.center()))
            }
            _ => None,
        };
        output.textures_delta.clear();
        output.shapes.iter().filter_map(text).collect()
    }

    type Texts = Vec<(String, Pos2)>;

    fn click(editor: &mut Editor, context: &egui::Context, at: Pos2, button: PointerButton) {
        for pressed in [true, false] {
            let event = egui::Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: Default::default(),
            };
            draw(editor, context, vec![egui::Event::PointerMoved(at), event]);
        }
    }

    #[test]
    fn a_right_click_in_the_assets_can_create_a_material() {
        // Empty space, a folder and a tile.
        for target in ["", "Images", "Cube"] {
            let mut editor = Editor::new(None, None);
            editor.run_now(Command::New);
            let context = egui::Context::default();
            apply_style(&context);
            draw(&mut editor, &context, Vec::new());
            let texts = draw(&mut editor, &context, Vec::new());
            let at = match target {
                "" => pos2(700.0, 755.0),
                // The hierarchy has a cube too, above the assets.
                _ => {
                    let below = |(text, at): &&(String, Pos2)| text == target && at.y > 560.0;
                    texts.iter().find(below).expect("in the assets").1
                }
            };
            let before = editor.document.materials.len();
            click(&mut editor, &context, at, PointerButton::Secondary);
            let texts = draw(&mut editor, &context, Vec::new());
            let item = texts.iter().rfind(|(text, _)| text == "New Material");
            let item = item.expect("the menu is open").1;
            click(&mut editor, &context, item, PointerButton::Primary);
            editor.run_commands();
            assert_eq!(editor.document.materials.len(), before + 1, "{target:?}");
        }
    }

    #[test]
    fn a_material_in_the_assets_keeps_its_own_menu() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        editor.run_now(Command::Material(Act::New(Vec::new())));
        editor.materials.shown = None;
        let name = editor.document.materials[0].name.clone();
        let context = egui::Context::default();
        apply_style(&context);
        draw(&mut editor, &context, Vec::new());
        let texts = draw(&mut editor, &context, Vec::new());
        let below = |(text, at): &&(String, Pos2)| *text == name && at.y > 560.0;
        let at = texts.iter().find(below).expect("in the assets").1;
        click(&mut editor, &context, at, PointerButton::Secondary);
        let texts = draw(&mut editor, &context, Vec::new());
        let has = |name: &str| texts.iter().any(|(text, _)| text == name);
        assert!(has("Duplicate") && !has("Import 3D Model…"));
    }

    /// Right clicks at a place, and chooses from the menu.
    fn choose(editor: &mut Editor, context: &egui::Context, at: Pos2, item: &str) {
        click(editor, context, at, PointerButton::Secondary);
        let texts = draw(editor, context, Vec::new());
        let found = texts.iter().rfind(|(text, _)| text == item);
        let place = found.expect("in the menu").1;
        click(editor, context, place, PointerButton::Primary);
        editor.run_commands();
        editor.finish_frame(false);
    }

    fn place(editor: &mut Editor, context: &egui::Context, name: &str, below: bool) -> Pos2 {
        let texts = draw(editor, context, Vec::new());
        // The inspector, on the right, has some of the same words.
        let fits = |(text, at): &&(String, Pos2)| {
            text == name && (at.y > 560.0) == below && (below || at.x < 250.0)
        };
        texts.iter().find(fits).expect(name).1
    }

    fn drag(editor: &mut Editor, context: &egui::Context, from: Pos2, to: Pos2) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let moved = egui::Event::PointerMoved;
        draw(editor, context, vec![moved(from), button(from, true)]);
        draw(editor, context, vec![moved(from + vec2(0.0, -20.0))]);
        draw(editor, context, vec![moved(to)]);
        draw(editor, context, vec![button(to, false)]);
        editor.run_commands();
        editor.finish_frame(false);
    }

    #[test]
    fn folders_sort_the_hierarchy_and_the_assets() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        editor.finish_frame(false);
        let context = egui::Context::default();
        apply_style(&context);
        draw(&mut editor, &context, Vec::new());
        draw(&mut editor, &context, Vec::new());

        // Empty space in the hierarchy.
        choose(&mut editor, &context, pos2(100.0, 450.0), "New Folder");
        assert_eq!(editor.document.object_folders, ["New Folder"]);
        for _ in 0..2 {
            draw(&mut editor, &context, Vec::new());
        }
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        let typed = egui::Event::Text("Props".into());
        draw(&mut editor, &context, vec![typed]);
        draw(&mut editor, &context, vec![enter]);
        draw(&mut editor, &context, Vec::new());
        editor.run_commands();
        editor.finish_frame(false);
        assert_eq!(editor.document.object_folders, ["Props"]);

        // An object is dragged into it, and out again.
        let cube = place(&mut editor, &context, "Cube", false);
        let folder = place(&mut editor, &context, "Props", false);
        drag(&mut editor, &context, cube, folder);
        let cube_folder = |editor: &Editor| {
            let mut objects = editor.document.objects.iter();
            let cube = objects.find(|object| object.name == "Cube");
            cube.expect("a cube").folder.clone()
        };
        assert_eq!(cube_folder(&editor).as_deref(), Some("Props"));
        let cube = place(&mut editor, &context, "Cube", false);
        drag(&mut editor, &context, cube, pos2(100.0, 450.0));
        assert_eq!(cube_folder(&editor), None);
        editor.run_now(Command::Undo);
        assert_eq!(cube_folder(&editor).as_deref(), Some("Props"));

        // A small drag on a selected object doesn't take the others out of their folder.
        let ground = editor.document.objects.iter();
        let ground = ground.map(|object| object.name.as_str());
        let ground = ground.clone().position(|name| name == "Ground").unwrap();
        let cube_place = editor
            .document
            .objects
            .iter()
            .position(|o| o.name == "Cube");
        editor.run_now(Command::AddSelected(vec![cube_place.unwrap(), ground]));
        let row = place(&mut editor, &context, "Ground", false);
        drag(&mut editor, &context, row + vec2(20.0, 0.0), row);
        assert_eq!(cube_folder(&editor).as_deref(), Some("Props"));

        // A folder in the assets, and a material that is made while it is seen.
        let empty = pos2(700.0, 755.0);
        choose(&mut editor, &context, empty, "New Folder");
        for _ in 0..3 {
            draw(&mut editor, &context, Vec::new());
        }
        draw(&mut editor, &context, vec![egui::Event::PointerGone]);
        click(&mut editor, &context, empty, PointerButton::Primary);
        let folder = place(&mut editor, &context, "New Folder", true);
        click(&mut editor, &context, folder, PointerButton::Primary);
        editor.run_commands();
        choose(&mut editor, &context, empty, "New Material");
        let material = &editor.document.materials[0];
        assert_eq!(material.folder.as_deref(), Some("New Folder"));

        // Saved, and still there when it is read again.
        let file = serde_json::to_string(&editor.document).unwrap();
        let read: crate::document::Document = serde_json::from_str(&file).unwrap();
        assert_eq!(read.object_folders, ["Props"]);
        assert_eq!(read.asset_folders, ["New Folder"]);

        // Deleting keeps what is in it.
        let delete = FolderAct::Delete(Kind::Objects, "Props".into());
        editor.run_now(Command::Folder(delete));
        assert!(editor.document.object_folders.is_empty());
        assert_eq!(cube_folder(&editor), None);
    }

    #[test]
    fn names_in_the_world_tab_are_not_cut_off() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        editor.tab = Tab::World;
        let context = egui::Context::default();
        apply_style(&context);
        draw(&mut editor, &context, Vec::new());
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
                ..Default::default()
            },
            |ui| {
                editor.show(ui);
            },
        );
        output.textures_delta.clear();
        let mut names = Vec::new();
        for clipped in &output.shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                names.push(text.galley.text().to_string());
                if ["Cloud height", "Wind direction"].contains(&text.galley.text()) {
                    assert!(!text.galley.elided, "{}", text.galley.text());
                }
            }
        }
        assert!(names.iter().any(|name| name == "Wind direction"));
    }

    #[test]
    fn a_long_menu_can_be_scrolled_in_a_small_window() {
        let size = vec2(1040.0, 420.0);
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        let context = egui::Context::default();
        apply_style(&context);
        draw_in(&mut editor, &context, Vec::new(), size);
        let texts = draw_in(&mut editor, &context, Vec::new(), size);
        let at = texts.iter().find(|(text, _)| text == "Object").unwrap().1;
        for pressed in [true, false] {
            let event = egui::Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let events = vec![egui::Event::PointerMoved(at), event];
            draw_in(&mut editor, &context, events, size);
        }
        draw_in(&mut editor, &context, Vec::new(), size);
        let inside = at + vec2(20.0, 120.0);
        let last = |texts: &Texts| {
            let found = texts.iter().find(|(text, _)| text == "Exact Camera View");
            found.map(|(_, at)| at.y)
        };
        for _ in 0..40 {
            let wheel = egui::Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0.0, -60.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Default::default(),
            };
            let events = vec![egui::Event::PointerMoved(inside), wheel];
            draw_in(&mut editor, &context, events, size);
        }
        let texts = draw_in(&mut editor, &context, Vec::new(), size);
        let bottom = last(&texts).expect("the last entry is drawn");
        assert!(bottom < size.y - 10.0, "{bottom}");
    }

    #[test]
    fn a_long_menu_is_whole_in_a_tall_window() {
        let size = vec2(1600.0, 1000.0);
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        let context = egui::Context::default();
        apply_style(&context);
        draw_in(&mut editor, &context, Vec::new(), size);
        let texts = draw_in(&mut editor, &context, Vec::new(), size);
        let at = texts.iter().find(|(text, _)| text == "Object").unwrap().1;
        for pressed in [true, false] {
            let event = egui::Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let events = vec![egui::Event::PointerMoved(at), event];
            draw_in(&mut editor, &context, events, size);
        }
        draw_in(&mut editor, &context, Vec::new(), size);
        let texts = draw_in(&mut editor, &context, Vec::new(), size);
        let has = |name: &str| texts.iter().any(|(text, _)| text == name);
        // egui leaves out what is scrolled out of view.
        assert!(has("Add Plane") && has("Move Object to Camera"));
    }

    #[test]
    fn the_frame_rate_is_shown_when_it_is_switched_on() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        let context = egui::Context::default();
        apply_style(&context);
        for _ in 0..60 {
            editor.frame_rate.count(1.0 / 50.0);
        }
        let seen = |editor: &mut Editor| {
            let texts = draw(editor, &context, Vec::new());
            texts.iter().any(|(text, _)| text == "50 fps  20.0 ms")
        };
        assert!(!seen(&mut editor));
        editor.show_frame_rate = true;
        assert!(seen(&mut editor));
        editor.full_window = true;
        assert!(seen(&mut editor));
        // A pause says nothing about the speed.
        editor.frame_rate.count(30.0);
        assert_eq!(editor.frame_rate.text(), None);
    }

    #[test]
    fn every_technique_is_explained() {
        for (name, _) in TECHNIQUES {
            assert_eq!(technique(name).name, *name);
        }
    }

    #[test]
    fn arrow_keys_change_whole_numbers_by_one() {
        let context = egui::Context::default();
        let option = OPTIONS.iter().find(|option| option.name == "Bounces");
        let option = option.expect("the option is known");
        let mut paths = PathSettings::default();
        let mut press = |key: Option<egui::Key>| {
            let event = |key| Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            let input = egui::RawInput {
                events: key.map(event).into_iter().collect(),
                ..Default::default()
            };
            let mut output = context.run_ui(input, |ui| path_value(ui, option, &mut paths));
            output.textures_delta.clear();
            paths.bounces
        };
        press(None);
        // To the slider.
        press(Some(egui::Key::Tab));
        press(None);
        assert_eq!(press(Some(egui::Key::ArrowRight)), 9);
        assert_eq!(press(Some(egui::Key::ArrowRight)), 10);
        assert_eq!(press(Some(egui::Key::ArrowLeft)), 9);
    }
}
