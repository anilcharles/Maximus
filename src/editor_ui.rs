//! The main window of the editor: menus and playing at the top, the hierarchy on the left, the
//! viewport in the middle, the inspector on the right, and assets, messages,
//! animation and the Mixer below.

use egui::{
    Align, Align2, CentralPanel, Color32, Event, Frame, Id, Layout, Margin, MouseWheelUnit, Panel,
    PointerButton, Popup, Pos2, Rect, Response, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2,
    pos2, vec2,
};

use crate::{
    animation::Property,
    camera_ui::note_at,
    code_editor::CodeAct,
    demo_ui::{demo_command, demo_hint, demo_state},
    demos::V8,
    document::{Body, CONE_ANGLES, LightType, Object, SHAPES, Shape, World},
    editor::{
        Below, Command, Editor, Handle, Level, Mode, Page, Play, Request, Tab, Tool, View,
        axes_in_view,
    },
    editor_windows::short,
    file_assets::{FileAct, FileKind},
    folder_ui::{Dragged, Line},
    folders::{FolderAct, Kind},
    icons::{self, Icon},
    material_editor::{Act, Asset},
    mcp::State,
    mesh_edit::MeshCommand,
    particle_ui::particle_sections,
    path_settings::{
        CLEAN_UP, Choice, DEVICE, Device, Devices, GROUPS, METHOD, Method, OPTIONS, PathOption,
        PathSettings, Value,
    },
    scene_tabs::SceneAct,
    scenery_ui::{look_rows, volume_sections},
    scenes::{self, SCENES},
    screen_ui::ScreenAct,
    scripts::Start,
    settings::{PRESETS, SCALES, Settings},
    sound_editor::SoundAct,
    still_denoiser,
    surfaces::SoundsLike,
    technique_ui::NOT_TRACED,
    templates::Template,
    timeline::{Action, key_button},
    update_ui::open_outside,
    walk::speed_text,
    widgets::*,
    window_target::VIEWPORT,
};

/// In front of keys in menus.
pub const COMMAND: &str = if cfg!(target_os = "macos") {
    "⌘ "
} else {
    "Ctrl "
};
pub const ALT: &str = if cfg!(target_os = "macos") {
    "⌥ "
} else {
    "Alt "
};
pub const SHIFT: &str = if cfg!(target_os = "macos") {
    "⇧ "
} else {
    "Shift "
};

const TOOLS: [(Icon, &str, Tool); 5] = [
    (icons::SELECT, "Select  Q", Tool::Select),
    (icons::MOVE, "Move  W", Tool::Move),
    (icons::ROTATE, "Rotate  E", Tool::Rotate),
    (icons::SCALE, "Scale  R", Tool::Scale),
    (
        icons::MEASURE,
        "Measure  T: click two points, or drag from one to the other",
        Tool::Measure,
    ),
];

const BELOW: [(&str, Below); 4] = [
    ("Assets", Below::Assets),
    ("Console", Below::Console),
    ("Animation", Below::Animation),
    ("Mixer", Below::Mixer),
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
        Shape::Fire => icons::FIRE,
        Shape::Rain => icons::RAIN,
        Shape::Snow => icons::SNOW,
        Shape::Camera => icons::CAMERA,
        Shape::Sun => icons::SUN,
        Shape::Sky => icons::SKY,
        Shape::Generator => icons::GENERATOR,
        Shape::Terrain => icons::TERRAIN,
        Shape::Volume => icons::VOLUME,
        Shape::Sound => icons::SOUND,
        Shape::Model => icons::CUBE,
    }
}

impl Editor {
    /// Draws everything. Returns what the window has to do.
    pub fn show(&mut self, ui: &mut Ui) -> Option<Request> {
        if self.player.is_some() {
            self.show_player(ui);
            return None;
        }
        self.check_editing();
        self.notice_preset();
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
        self.find_window(ui);
        self.dialogs(ui.ctx())
    }

    /// What can't be clicked in the full window, because the mouse turns the camera there.
    fn full_window_notes(&mut self, ui: &mut Ui, rect: Rect) {
        let (mode, next) = (self.mode().name(), self.mode_after().name());
        let text = match self.game {
            // All other keys are for the game.
            Some(_) if self.esc_closes_screen() => "Esc to close it".into(),
            Some(_) if self.can_pause_with_screen() => "Esc to pause".into(),
            Some(_) => "Esc to stop".into(),
            None => format!("{mode}     M for {next}     Esc to stop"),
        };
        let place = rect.left_top() + vec2(12.0, 10.0);
        label_at(ui, place, Align2::LEFT_TOP, &text);
        self.paint_counters(ui, place + vec2(0.0, 28.0));
        self.paint_game_text(ui, rect);
        self.show_screens(ui, rect);
    }

    /// The frame rate and the memory. A path-traced picture has its samples instead of the frame
    /// rate, which says nothing about when it is done. They show even if the rest is switched off.
    fn paint_counters(&self, ui: &Ui, place: Pos2) {
        let first = match self.is_path_tracing() {
            true => self.path_progress(),
            false => self.frame_rate.text().filter(|_| self.show_frame_rate),
        };
        let memory = self.memory.text().filter(|_| self.show_frame_rate);
        // One below the other: in one line, they would reach what is in the middle.
        let texts = [first, memory];
        for (line, text) in texts.into_iter().flatten().enumerate() {
            let place = place + vec2(0.0, 28.0 * line as f32);
            label_at(ui, place, Align2::LEFT_TOP, &text);
        }
    }

    /// How far the path-traced picture is. `None` if there is none.
    fn path_progress(&self) -> Option<String> {
        let (samples, enough) = self.path_samples?;
        Some(match samples >= enough {
            true if self.is_cleaning => "Path traced, denoising".into(),
            true => format!("Path traced, {}", count(samples as usize, "sample")),
            false => format!(
                "Path tracing: {} of {} samples",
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
        self.agents_panel(ui);
        if self.codes.shown.is_some() {
            self.below_panel(ui);
            return self.code_workspace(ui);
        }
        if self.materials.shown.is_some() {
            self.below_panel(ui);
            // The viewport keeps its size, so that nothing has to be made again when the scene
            // is back.
            return self.material_workspace(ui);
        }
        if self.cues.shown.is_some() {
            self.below_panel(ui);
            return self.cue_workspace(ui);
        }
        if self.screens.shown.is_some() {
            return self.screen_workspace(ui);
        }
        Panel::right("right")
            .default_size(314.0)
            .size_range(250.0..=520.0)
            .show_separator_line(false)
            .frame(panel(Margin { left: 2, ..none }))
            .show(ui, |ui| self.right_side(ui));
        self.below_panel(ui);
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
                self.all_menus(ui);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.update_notice(ui);
                ui.add_space(4.0);
                ui.label(soft(self.name()));
            });
        });
    }

    /// Every menu at the top. `list_menus` goes through them too.
    pub fn all_menus(&mut self, ui: &mut Ui) {
        let editable = self.can_edit();
        let selected = editable
            && match self.materials.shown {
                _ if self.codes.shown.is_some() => false,
                _ if self.screens.shown.is_some() => self.screens.part.is_some(),
                _ if self.cues.shown.is_some() => {
                    !self.cues.nodes.is_empty() || self.cues.part.is_some()
                }
                Some(_) => !self.materials.nodes.is_empty(),
                None => self.selected_object().is_some() || self.materials.asset.is_some(),
            };
        let playing = self.play != Play::Stopped;
        let changeable = selected || self.group_in_play().is_some();
        let key = |key: &str| format!("{COMMAND}{key}");
        let shift_key = |key: &str| format!("{SHIFT}{COMMAND}{key}");
        menu(ui, "File", |ui| {
            let saves = self.example.is_none();
            self.item(ui, "New Project…", &key("N"), true, Command::NewProject);
            self.item(ui, "Open Project…", &key("O"), true, Command::Open);
            self.item(ui, "Start Screen", "", true, Command::ShowStart);
            self.item(ui, "Edit a Copy", "", !saves, Command::EditCopy);
            menu_line(ui);
            let command = Command::Scene(SceneAct::Add);
            self.item(ui, "New Scene", &shift_key("N"), editable, command);
            self.scene_menu(ui, self.scenes.place());
            menu_line(ui);
            if is_listing(ui) {
                self.import_items(ui, editable);
            } else {
                sub_menu(ui, "Import", |ui| self.import_items(ui, editable));
            }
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
            self.item(ui, "Find…", &key("K"), true, Command::Find);
            menu_line(ui);
            let undo = editable && self.can_undo();
            let redo = editable && self.can_redo();
            self.item(ui, "Undo", &key("Z"), undo, Command::Undo);
            self.item(ui, "Redo", &shift_key("Z"), redo, Command::Redo);
            menu_line(ui);
            self.item(ui, "Rename", "F2", changeable, Command::Rename);
            self.item(ui, "Duplicate", &key("D"), selected, Command::Duplicate);
            self.item(ui, "Delete", "Delete", changeable, Command::Delete);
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
            self.item(ui, "Focus on Selected", "F", true, Command::Focus);
            self.item(ui, "Show Hidden Objects", "", editable, Command::ShowAll);
            if menu_item(ui, "Grid", "", self.show_grid, true) {
                self.show_grid = !self.show_grid;
            }
            if menu_item(ui, "Frame Rate", "", self.show_frame_rate, true) {
                self.show_frame_rate = !self.show_frame_rate;
            }
            self.camera_speeds(ui);
        });
        menu(ui, "Object", |ui| {
            if is_listing(ui) {
                self.shapes(ui, editable);
            } else {
                sub_menu(ui, "Add", |ui| self.shapes(ui, editable));
            }
            menu_line(ui);
            let folder = FolderAct::New(Kind::Objects, Vec::new());
            self.new_folder_item(ui, "New Folder", folder, editable);
            self.object_folder_menu(ui, editable);
            menu_line(ui);
            self.reuse_menu(ui, editable);
            menu_line(ui);
            self.movement(ui);
            menu_line(ui);
            let name = if self.sculpts() {
                "Stop Sculpting"
            } else {
                "Sculpt Terrain"
            };
            self.item(ui, name, "", self.can_sculpt(), Command::Sculpt);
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
            let used = !self.is_path_tracing();
            presets(ui, &mut self.settings, used);
            menu_line(ui);
            if menu_item(ui, "VSync", "", self.vsync, true) {
                self.vsync = !self.vsync;
            }
            self.hdr_item(ui);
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
            let several = self.example.is_none() && self.scenes.count() > 1;
            let command = Command::PlayFromFirst;
            self.item(ui, "Play From First Scene", "", several, command);
            self.item(ui, pause, "", playing, Command::Pause);
            self.item(ui, "Step One Frame", "", playing, Command::Step);
            self.item(ui, "Stop", "Esc", playing, Command::Stop);
            menu_line(ui);
            let exports = editable && !playing;
            let command = Command::DeleteSavedGames;
            let saved = !playing && !self.saves().get().is_empty();
            self.item(ui, "Delete Saved Games", "", saved, command);
            self.item(ui, "Export Game…", "", exports, Command::ExportGame);
            menu_line(ui);
            let command = Command::Code(CodeAct::AddPlayer);
            self.item(ui, "Add Player", "", editable, command);
            self.kind_menu(ui, editable);
            menu_line(ui);
            self.new_code_items(ui, editable);
            let missing = self.builds.can_set_up();
            let command = Command::Code(CodeAct::SetUp);
            self.item(ui, "Set Up Rust for Code", "", missing, command);
        });
        menu(ui, "Window", |ui| {
            for (name, below) in BELOW {
                let is_open = self.below == below && !self.is_below_folded;
                if menu_item(ui, name, "", is_open, true) {
                    self.open_below(below);
                }
            }
            if menu_item(ui, "Bottom Panel", &key("B"), !self.is_below_folded, true) {
                self.commands.push(Command::FoldBelow);
            }
            let (keys, is_open) = (shift_key("B"), self.agents.open);
            if menu_item(ui, "Agents", &keys, is_open, true) {
                self.commands.push(Command::ShowAgents);
            }
            menu_line(ui);
            let shown = self.materials.shown;
            for place in 0..self.scenes.count() {
                let is_shown = !self.is_tab_open() && place == self.scenes.place();
                if menu_item(ui, &self.scene_tab(place), "", is_shown, true) {
                    self.act(Act::ShowScene);
                    self.commands.push(Command::Scene(SceneAct::Open(place)));
                }
            }
            for id in self.materials.open.clone() {
                let name = self.document.material(id).map(|known| known.name.clone());
                let name = name.unwrap_or_default();
                if menu_item(ui, &name, "", shown == Some(id), true) {
                    self.act(Act::Open(id));
                }
            }
            for id in self.codes.open.clone() {
                let name = self.document.script(id).map(|known| known.file());
                let is_shown = self.codes.shown == Some(id);
                if menu_item(ui, &name.unwrap_or_default(), "", is_shown, true) {
                    self.code_act(CodeAct::Open(id));
                }
            }
            for id in self.cues.open.clone() {
                let name = self.document.sound(id).map(|known| known.name.clone());
                let is_shown = self.cues.shown == Some(id);
                if menu_item(ui, &name.unwrap_or_default(), "", is_shown, true) {
                    self.sound_act(SoundAct::OpenCue(id));
                }
            }
            for id in self.screens.open.clone() {
                let name = self.document.screen(id).map(|known| known.name.clone());
                let is_shown = self.screens.shown == Some(id);
                if menu_item(ui, &name.unwrap_or_default(), "", is_shown, true) {
                    self.screen_act(ScreenAct::Open(id));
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
    }

    /// The last scenes, in the File menu.
    fn recent_items(&mut self, ui: &mut Ui) {
        let recent = self.preferences.recent.iter();
        let recent: Vec<_> = recent.filter(|path| path.exists()).take(5).collect();
        for path in &recent {
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            // Two can have the same name, and only the menu has little room.
            let place = match is_listing(ui) {
                true => path.parent().map(short).unwrap_or_default(),
                false => String::new(),
            };
            if menu_item(ui, &name, &place, false, true) {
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
            if shape == Shape::Lamp {
                for kind in [LightType::Spot, LightType::Rectangle] {
                    let name = format!("Add {}", kind.lamp_name());
                    self.item(ui, &name, "", enabled, Command::AddLamp(kind));
                }
            }
        }
    }

    /// The choice of how the scene is drawn, in a menu.
    fn modes(&mut self, ui: &mut Ui) {
        for mode in Mode::ALL {
            let enabled = mode != Mode::PathTraced || self.can_path_trace;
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
    pub fn mode_menu(&mut self, ui: &mut Ui) {
        let name = self.mode().name();
        Popup::menu(&drop_button(ui, name)).show(|ui| self.modes(ui));
    }

    pub fn is_path_tracing(&self) -> bool {
        self.mode() == Mode::PathTraced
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
            // As wide as what is left before the buttons in the middle.
            let room = whole.center().x - 61.0 - 14.0 - ui.cursor().left() - 11.0;
            if room >= 28.0 {
                separator(ui);
                if self.find_button(ui, room.min(210.0)) {
                    self.commands.push(Command::Find);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.agents_button(ui);
                separator(ui);
                let name = preset_name(self.settings);
                let used = !self.is_path_tracing();
                let quality = ui.add_enabled_ui(used, |ui| {
                    Popup::menu(&drop_button(ui, &name))
                        .show(|ui| presets(ui, &mut self.settings, used));
                    ui.add_space(6.0);
                    ui.label(soft("Quality"));
                });
                if !used {
                    quality.response.on_hover_text(NOT_TRACED);
                }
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
        self.document_tabs(ui);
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
                let editable =
                    editable && !sizes_camera && (tool != Tool::Measure || self.editing.is_none());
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
                let hint = "Open the Render tab";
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
                let speed = self.speed_button_width(ui);
                if room >= 350.0 + speed {
                    self.mode_buttons(ui);
                } else if room >= 105.0 {
                    self.mode_menu(ui);
                }
                ui.add_space(6.0);
                if ui.available_width() >= self.view_button_width(ui) {
                    self.view_button(ui);
                }
                // A menu that isn't drawn isn't open either.
                self.shows_speeds = ui.available_width() >= speed && self.speed_button(ui);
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
        if self.play_with_mouse(ui, &response) {
            self.navigate(ui, &response);
        }
        // The camera may have moved since.
        self.follow_pilot();
        self.set_viewport(rect);
        if self.can_edit() {
            self.paint_cameras(&ui.painter_at(rect));
            self.paint_sun(&ui.painter_at(rect));
            self.paint_sounds(&ui.painter_at(rect));
            self.paint_lamps(&ui.painter_at(rect));
            match self.sculpts() {
                true => self.paint_brush(ui, &response),
                false => self.paint_selection(ui),
            }
            self.paint_measured(ui, &response);
        }
        self.viewport_menu(ui, &response);
        self.paint_pilot(ui);
        // They would be in the way of a screen of the game.
        if self.piloted().is_none() && !self.overlay.has_any() {
            self.paint_axes(ui, rect);
        }
        self.show_previews(ui);
        self.pilot_bar(ui);
        // Below the bar of a piloted camera.
        let top = if self.piloted().is_some() { 46.0 } else { 8.0 };
        self.paint_counters(ui, rect.min + vec2(8.0, top));
        if self.can_edit() {
            self.paint_mesh_warning(ui);
        }
        self.screenshot_window(ui, rect);
        self.paint_game_text(ui, rect);
        self.show_screens(ui, rect);
        if self.play != Play::Stopped {
            let line = rect.with_max_y(rect.top() + 2.0);
            ui.painter().rect_filled(line, 0.0, GO);
        } else if self.is_recording() {
            let line = rect.with_max_y(rect.top() + 2.0);
            ui.painter().rect_filled(line, 0.0, HALT);
        }
        let (samples, enough) = self.pictures.progress;
        let note = if self.flying {
            let speed = speed_text(self.walk.speed);
            Some(format!(
                "W A S D to move, Q and E for down and up, Shift to go faster. Mouse wheel: {speed}"
            ))
        } else if let Some(note) = self.game_note() {
            Some(note.into())
        } else if enough > 0 && self.pictures.screen.is_none() {
            Some(format!(
                "Screenshot: {samples} of {enough} samples. Esc stops it."
            ))
        } else {
            self.pilot_note().map(String::from)
        };
        if let Some(note) = note {
            // Health bars are often in the corner.
            let side = match self.overlay.has_any() {
                true => rect.width() * 0.38,
                false => 0.0,
            };
            note_at(ui, rect.with_min_x(rect.left() + side), &note);
        }
    }

    fn navigate(&mut self, ui: &Ui, response: &Response) {
        let scrolling = self.walk.scrolling;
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
            && !self.measures()
            && (!self.sculpts() || ui.input(|input| input.modifiers.alt))
            && !self.is_sculpting()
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
                Event::Zoom(factor) => self.zoom_softly(factor.max(0.01).ln()),
                Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                    ..
                } => match unit {
                    // A trackpad. Only a mouse wheel moves in whole lines.
                    MouseWheelUnit::Point if modifiers.shift => self.pan(delta * scrolling),
                    MouseWheelUnit::Point if modifiers.command || modifiers.ctrl => {
                        self.zoom_softly(delta.y * 0.01);
                    }
                    MouseWheelUnit::Point => self.walk.turn(delta * scrolling),
                    _ => self.zoom_softly(delta.y * 0.12),
                },
                _ => {}
            }
        }
    }

    fn select_or_drag(&mut self, ui: &Ui, response: &Response) {
        if self.sculpt_with_mouse(ui, response) {
            return self.drop_on_scene(ui, response);
        }
        if self.model_with_mouse(ui, response) {
            return;
        }
        if self.measures() {
            self.measure_with_mouse(ui, response);
            return self.drop_on_scene(ui, response);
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
            // The view is in the middle of it, and its box would be lines across the whole picture.
            if object.shape == Shape::Terrain {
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
        // The search and the scrolling need them while `self` is used.
        let mut searches = std::mem::take(&mut self.side_searches);
        match self.tab {
            Tab::Render => {
                let search = &mut searches[2];
                section_search(ui, "render", search, "Search techniques");
                scrolled(ui, "render", |ui| {
                    searched_sections(ui, "render", search, |ui| self.render_tab(ui));
                });
                // Going to a technique ends the search for others.
                if self
                    .pointed
                    .as_ref()
                    .is_some_and(|pointed| !pointed.is_seen())
                {
                    search.clear();
                }
            }
            _ if self.example.is_some() => {
                empty(ui, "An example can't be changed. Edit a copy of it.");
            }
            Tab::World => {
                let search = &mut searches[1];
                section_search(ui, "world", search, "Search the world");
                scrolled(ui, "world", |ui| {
                    ui.add_enabled_ui(editable, |ui| {
                        searched_sections(ui, "world", search, |ui| self.world_tab(ui));
                    });
                });
            }
            Tab::Inspector => self.inspector(ui, editable, &mut searches[0]),
        }
        self.side_searches = searches;
    }

    /// The button that adds a key for a property, or removes it.
    pub(crate) fn mark(&self, ui: &mut Ui, property: Property, clicked: &mut Option<Property>) {
        if key_button(ui, property, self.key_state(property)) {
            *clicked = Some(property);
        }
    }

    fn inspector(&mut self, ui: &mut Ui, editable: bool, search: &mut String) {
        if let (Some(asset), true) = (self.materials.asset, self.selected.is_empty()) {
            // A mix is made while the scene plays.
            let editable = editable || matches!(asset, Asset::Group(_));
            return scrolled(ui, "asset", |ui| {
                ui.add_enabled_ui(editable, |ui| self.asset_inspector(ui, asset));
            });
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
        let kind = object.kind();
        bar(ui, 36.0, PANEL, 10.0, |ui| {
            if !editable {
                ui.disable();
            }
            let (square, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            shape_icon(object.shape).paint(ui.painter(), square, TEXT);
            ui.add_space(5.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // There is room for the whole name here.
                let whole = match object.mesh {
                    Some(_) => kind,
                    None => object.shape.name(),
                };
                ui.label(soft(whole).size(SMALL));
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
        section_search(ui, "inspector", search, "Search properties");
        let (mut key, mut new_shape) = (None, false);
        scrolled(ui, "inspector", |ui| {
            ui.add_enabled_ui(editable, |ui| {
                searched_sections(ui, "inspector", search, |ui| {
                    self.object_sections(ui, index, object, &mut shown, &mut key, &mut new_shape);
                });
            });
        });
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

    /// Everything about an object that can be changed in the inspector, below its name. `shown` is
    /// how it was before that.
    fn object_sections(
        &mut self,
        ui: &mut Ui,
        index: usize,
        object: &mut Object,
        shown: &mut Object,
        key: &mut Option<Property>,
        new_shape: &mut bool,
    ) {
        // The longest names of a material and of water have to fit.
        const NAME: f32 = 92.0;
        let usual = Object::new(object.shape);
        let kind = object.kind();
        self.mesh_section(ui);
        // It can have changed the mesh already.
        shown.mesh.clone_from(&self.document.objects[index].mesh);
        object.mesh.clone_from(&shown.mesh);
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
            self.sun_sections(ui, object, key);
        } else if object.shape == Shape::Sky {
            self.sky_sections(ui, object);
        }
        if !object.shape.is_far() {
            section(ui, "Transform", |ui| {
                let zero = glam::Vec3::ZERO;
                self.mark(ui, Property::Location, key);
                vector(ui, "Location", &mut object.position, zero, &meters);
                self.mark(ui, Property::Rotation, key);
                vector(ui, "Rotation", &mut object.rotation, zero, &degrees);
                if object.shape != Shape::Camera {
                    self.mark(ui, Property::Scale, key);
                    let usual = match object.shape {
                        Shape::Lamp => object.light_type.usual_scale(),
                        _ => usual.scale,
                    };
                    vector(ui, "Scale", &mut object.scale, usual, &factor);
                }
            });
        }
        self.reuse_section(ui, index);
        self.character_section(ui, index, object);
        self.attached_section(ui, index, object);
        self.script_sections(ui, object);
        self.object_sound(ui, object);
        if object.shape == Shape::Terrain {
            self.terrain_section(ui, index, object);
        }
        if object.shape == Shape::Generator {
            self.generator_sections(ui, index, object);
        } else if object.shape == Shape::Volume {
            if let Some(volume) = &mut object.volume {
                volume_sections(ui, volume);
            }
        } else if object.shape.is_far() || object.shape == Shape::Sound {
            // Their sections are above.
        } else if object.shape == Shape::Camera {
            self.camera_section(ui, index, object);
        } else if object.shape == Shape::Lamp {
            section(ui, "Light", |ui| {
                property(ui, "Type", false, |ui| {
                    let kinds = LightType::ALL;
                    let chosen = kinds
                        .iter()
                        .position(|(_, kind)| *kind == object.light_type);
                    if let Some(clicked) = choices(ui, &kinds.map(|(name, _)| name), chosen) {
                        object.set_light_type(kinds[clicked].1);
                    }
                });
                property(ui, "Show Lamp", false, |ui| {
                    check(ui, &mut object.lamp_visible, "")
                        .on_hover_text("If the lamp itself is seen, and not only its light");
                });
                self.mark(ui, Property::Color, key);
                color(ui, "Color", &mut object.color, usual.color);
                self.mark(ui, Property::Power, key);
                number(
                    ui,
                    "Intensity",
                    &mut object.power,
                    usual.power,
                    0.0..=1000.0,
                    true,
                );
                self.mark(ui, Property::Reach, key);
                number(
                    ui,
                    "Range",
                    &mut object.reach,
                    usual.reach,
                    0.1..=200.0,
                    true,
                );
                if object.light_type == LightType::Spot {
                    let (angle, softness) = (&mut object.cone_angle, &mut object.cone_softness);
                    number(
                        ui,
                        "Cone Angle",
                        angle,
                        usual.cone_angle,
                        CONE_ANGLES,
                        false,
                    );
                    number(
                        ui,
                        "Softness",
                        softness,
                        usual.cone_softness,
                        0.0..=1.0,
                        false,
                    );
                }
                if object.light_type == LightType::Rectangle {
                    for (name, axis) in [("Width", 0), ("Height", 1)] {
                        number(ui, name, &mut object.scale[axis], 1.0, 0.01..=100.0, true);
                    }
                    ui.label(soft(
                        "A larger rectangle gives softer shadows, with Many Lights and in Path Traced.",
                    ));
                    return;
                }
                number(
                    ui,
                    "Source Radius",
                    &mut object.light_size,
                    usual.light_size,
                    0.0..=5.0,
                    true,
                );
                ui.label(soft(
                    "A larger Source Radius gives softer shadows, with Many Lights and in Path Traced.",
                ));
            });
        } else if object.shape.is_particles() {
            section(ui, object.shape.name(), |ui| {
                self.mark(ui, Property::Color, key);
                color(ui, "Color", &mut object.color, usual.color);
                number(
                    ui,
                    "Amount",
                    &mut object.power,
                    usual.power,
                    0.0..=1000.0,
                    true,
                );
                if !object.shape.particles().is_some_and(|kind| kind.fills()) {
                    number(
                        ui,
                        "Range",
                        &mut object.reach,
                        usual.reach,
                        0.1..=200.0,
                        true,
                    );
                }
                number(
                    ui,
                    "In Wind",
                    &mut object.sway,
                    usual.sway,
                    0.0..=5.0,
                    false,
                );
                let is_on = self.is_previewing_characters();
                let follows = self.previewed_clip().is_some();
                let can = self.play == Play::Stopped && !follows;
                ui.add_enabled_ui(can, |ui| {
                    let (icon, text) = match is_on && !follows {
                        true => (icons::STOP, "Stop"),
                        false => (icons::PLAY, "Preview"),
                    };
                    let width = ui.available_width();
                    let button = wide_button(ui, icon, text, false, width).on_hover_text(
                        "Lets all particles and characters move in the viewport, without the game",
                    );
                    if button.clicked() {
                        self.commands.push(Command::PreviewCharacters);
                    }
                });
                ui.label(soft(match object.shape {
                    Shape::Dust => {
                        "Fills its box. In the Hierarchy it can be chosen without the things in it."
                    }
                    Shape::Rain | Shape::Snow => {
                        "Falls while the scene plays or with Preview, with the wind of the World tab."
                    }
                    _ => "Come out of its box, and move while the scene plays or with Preview.",
                }));
            });
            particle_sections(ui, object, self.can_bounce_light);
        } else if object.shape == Shape::Water {
            section(ui, "Water", |ui| {
                self.mark(ui, Property::Color, key);
                wide_color(ui, "Color", NAME, &mut object.color, usual.color);
                self.mark(ui, Property::Rough, key);
                wide_number(
                    ui,
                    "Roughness",
                    NAME,
                    &mut object.roughness,
                    usual.roughness,
                    0.03..=1.0,
                    false,
                );
                wide_number(
                    ui,
                    "Visibility Depth",
                    NAME,
                    &mut object.reach,
                    usual.reach,
                    0.1..=200.0,
                    true,
                );
                wide_number(
                    ui,
                    "Waves",
                    NAME,
                    &mut object.sway,
                    usual.sway,
                    0.0..=5.0,
                    false,
                );
                ui.label(soft(
                    "The wind in the World tab makes the waves. Path tracing leaves water out.",
                ));
            });
        } else {
            section(ui, "Material", |ui| {
                let has_material = self.object_material(ui, shown);
                if has_material || object.shape == Shape::Model {
                    return;
                }
                self.mark(ui, Property::Color, key);
                wide_color(ui, "Base Color", NAME, &mut object.color, usual.color);
                self.mark(ui, Property::Rough, key);
                wide_number(
                    ui,
                    "Roughness",
                    NAME,
                    &mut object.roughness,
                    usual.roughness,
                    0.03..=1.0,
                    false,
                );
                // The surface below keeps its own light, and paint is no metal.
                if object.shape == Shape::Decal {
                    return;
                }
                let reset = wide_property(
                    ui,
                    "Translucency",
                    NAME,
                    object.translucent != usual.translucent,
                    |ui| {
                        value_bar(ui, &mut object.translucent, 0.0..=1.0, false, "", Some(usual.translucent)).on_hover_text(
                            "How much light shines through to the other side, as in a leaf. Not for \
                             what glows",
                        );
                    },
                );
                if reset {
                    object.translucent = usual.translucent;
                }
                let reset = wide_property(
                    ui,
                    "Scatter Radius",
                    NAME,
                    object.subsurface != usual.subsurface,
                    |ui| {
                        let limits = 0.0..=crate::subsurface::FURTHEST;
                        value_bar(
                            ui,
                            &mut object.subsurface,
                            limits,
                            false,
                            " mm",
                            Some(usual.subsurface),
                        )
                        .on_hover_text(
                            "How far light gets inside, as in skin, which has about 4 mm. Realtime \
                             needs the technique Subsurface Scattering. Not for what glows",
                        );
                    },
                );
                if reset {
                    object.subsurface = usual.subsurface;
                }
                self.mark(ui, Property::Glow, key);
                wide_number(
                    ui,
                    "Emissive",
                    NAME,
                    &mut object.glow,
                    usual.glow,
                    0.0..=50.0,
                    true,
                );
                wide_property(ui, "Metallic", NAME, false, |ui| {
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
        let stands = |shape| {
            let is_other = matches!(
                shape,
                Shape::Camera | Shape::Generator | Shape::Terrain | Shape::Volume | Shape::Sound
            );
            !is_other && !Shape::is_far(shape)
        };
        section(ui, "Object", |ui| {
            if let Some(model) = &object.model {
                property(ui, "File", false, |ui| {
                    let name = model.file_name().unwrap_or_default().to_string_lossy();
                    let label = egui::Label::new(soft(name)).truncate();
                    ui.add(label).on_hover_text(model.display().to_string());
                });
            } else if object.mesh.is_some() || stands(object.shape) {
                let can_model = self.can_model() && self.modelling().is_none();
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
                                object.light_size = new.light_size;
                                object.translucent = new.translucent;
                                object.mesh = None;
                                *new_shape = true;
                            }
                        }
                    });
                    let hint = "Change its points, edges and faces  Tab";
                    if can_model && ui.button("Edit Mesh").on_hover_text(hint).clicked() {
                        self.commands.push(Command::Mesh(MeshCommand::Toggle));
                    }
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
        let is_still = object.body != Body::Moving
            && object.bounce == 0.0
            && object.soft == 0.0
            && object.sounds_like.is_automatic();
        // For these, sway means something else, or nothing.
        let is_loose =
            matches!(object.shape, Shape::Decal | Shape::Water) || object.shape.is_particles();
        let has_body = !is_loose && object.shape != Shape::Grass;
        let is_still = is_still || !has_body;
        let physics_summary = match object.body {
            _ if !has_body => "None",
            Body::None => "None",
            Body::Fixed if object.soft > 0.0 => "Soft ground",
            Body::Fixed => "Fixed in place",
            Body::Moving => "Moving",
        }
        .to_string();
        const NO_MOTION: &str = "Not moving";
        let motions = [
            ("Turning", object.turning != 0.0),
            ("Tumbling", object.tumbling != 0.0),
            ("Circling", object.circling != 0.0),
            ("Sway", object.sway != usual.sway && !is_loose),
        ];
        let motions = motions.iter().filter(|(_, is_set)| *is_set);
        let motions: Vec<_> = motions.map(|(name, _)| *name).collect();
        let motion_summary = match motions[..] {
            _ if object.body == Body::Moving && has_body => "By physics".into(),
            [] => NO_MOTION.to_string(),
            _ => motions.join(", "),
        };
        let physics = |ui: &mut Ui| {
            if object.shape == Shape::Decal {
                ui.label(soft("Nothing can touch a decal."));
                return;
            }
            if object.shape.is_particles() {
                ui.label(soft(
                    "Things go through these. What they do on a hit is under Collision.",
                ));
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
            if object.body == Body::Fixed || object.shape == Shape::Terrain {
                let changed = object.soft != 0.0;
                let reset = property(ui, "Soft Ground", changed, |ui| {
                    let mut deep = object.soft * 100.0;
                    let limits = 0.0..=crate::tracks::SOFT.end() * 100.0;
                    let bar = value_bar(ui, &mut deep, limits, false, " cm", Some(0.0));
                    let bar = bar.on_hover_text(
                        "How deep feet, balls and crates are pressed into it while the game plays, as \
                         into snow, sand or mud. 0 is hard",
                    );
                    if bar.changed() {
                        object.soft = deep / 100.0;
                    }
                });
                if reset {
                    object.soft = 0.0;
                }
            }
            if object.body != Body::None {
                number(ui, "Bounce", &mut object.bounce, 0.0, 0.0..=1.0, false);
                let like = &mut object.sounds_like;
                let changed = !like.is_automatic();
                let reset = property(ui, "Sounds Like", changed, |ui| {
                    let known = SoundsLike::ALL.iter().find(|(_, known)| known == like);
                    let name = known.map_or("", |(name, _)| name);
                    let button = drop_button(ui, name).on_hover_text(
                        "For sounds with Reflections. Automatic goes by the names of its material and \
                         the object",
                    );
                    Popup::menu(&button).show(|ui| {
                        for (name, other) in SoundsLike::ALL {
                            if menu_item(ui, name, "", *like == other, true) {
                                *like = other;
                            }
                        }
                    });
                });
                if reset {
                    *like = SoundsLike::Automatic;
                }
            }
        };
        if moves {
            // Folded while it is as usual, with what it is at the right.
            let section = Section {
                summary: &physics_summary,
                quiet: is_still,
                owner: index,
                ..Section::new("Physics")
            };
            section.show(ui, physics);
        }
        let motion = |ui: &mut Ui| {
            if let Some(attached) = &object.attached {
                ui.label(soft(format!("It moves along with {}.", attached.to)));
                return;
            }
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
            let section = Section {
                summary: &motion_summary,
                quiet: motion_summary == NO_MOTION,
                owner: index,
                ..Section::new("Motion")
            };
            section.show(ui, motion);
        }
        self.add_script_button(ui, object);
        self.add_sound_button(ui, object);
    }

    fn world_tab(&mut self, ui: &mut Ui) {
        // The longest name, Wind Direction, has to fit.
        const NAME: f32 = 94.0;
        let world = &mut self.document.world;
        let usual = World::default();
        let mut linked = None;
        section(ui, "Air", |ui| {
            wide_number(ui, "Fog", NAME, &mut world.fog, usual.fog, 0.0..=0.5, true);
            let (weather, usual) = (&mut world.weather, usual.weather);
            wide_number(
                ui,
                "Fog Height",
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
                "Cloud Height",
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
                "Wind Direction",
                NAME,
                &mut weather.wind_direction,
                usual.wind_direction,
                0.0..=360.0,
                false,
            );
            for (name, value) in [("Wetness", &mut weather.wet), ("Snow", &mut weather.snow)] {
                wide_number(ui, name, NAME, value, 0.0, 0.0..=1.0, false);
            }
            if !self.settings.has("volumetrics") {
                let text = "Fog Height and Clouds are only seen with Fog and Clouds on.";
                hint_with_link(ui, text, "volumetrics", &mut linked);
            }
            if !self.settings.has("wind") {
                hint_with_link(ui, "Plants only sway with Wind on.", "wind", &mut linked);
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
            look_rows(ui, &mut world.look, &usual.look);
            if !self.settings.has("film") {
                hint_with_link(ui, "Only seen with Film Look on.", "film", &mut linked);
            }
        });
        if let Some(name) = linked {
            self.show_technique(name);
        }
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
    pub fn path_sections(&mut self, ui: &mut Ui) {
        for group in GROUPS {
            section(ui, group, |ui| {
                for option in OPTIONS.iter().filter(|option| option.group == group) {
                    let paths = &mut self.path_settings;
                    let changed = option.is_changed(*paths);
                    let row = ui.scope(|ui| {
                        let used = (option.used)(*paths);
                        property_if(ui, used, option.name, changed, |ui| {
                            path_value(ui, option, paths, &self.devices);
                        })
                    });
                    if row.inner {
                        option.put_back(paths);
                    }
                    let about = format!("{} {}", option.about, option.more);
                    row.response.on_hover_text(about);
                    if !is_searching(ui) {
                        self.path_help(ui, option);
                    }
                }
            });
        }
    }

    /// Explains what was chosen, below the options that need it.
    pub fn path_help(&self, ui: &mut Ui, option: &PathOption) {
        match option.name {
            METHOD => method_help(ui, self.path_settings.method),
            DEVICE => device_help(ui, &self.devices, self.path_settings.device),
            _ => {}
        }
    }

    /// Remembers which preset the settings were before something was changed.
    pub fn notice_preset(&mut self) {
        self.base_preset = self.settings.preset().unwrap_or(self.base_preset);
    }

    /// The preset that the settings are, or were before something was changed.
    pub fn base(&self) -> Settings {
        Settings::parse(self.base_preset).expect("presets are known")
    }

    /// The size that the picture is drawn at.
    pub fn scale(&mut self, ui: &mut Ui) {
        // Every new size needs new textures, so it changes when the bar is let go.
        let id = Id::unique("dragged scale");
        let dragged = ui.data(|data| data.get_temp::<f32>(id));
        let mut scale = dragged.unwrap_or(self.drawn_scale() as f32);
        let usual = Some(self.base().scale as f32);
        let limits = *SCALES.start() as f32..=*SCALES.end() as f32;
        let response = value_bar(ui, &mut scale, limits, false, "%", usual)
            .on_hover_text(DRAWN_AT)
            .on_disabled_hover_text(DRAWN_AT_NEEDS);
        if response.is_pointer_button_down_on() {
            ui.data_mut(|data| data.insert_temp(id, scale));
        } else if dragged.is_some() || response.changed() {
            ui.data_mut(|data| data.remove::<f32>(id));
            self.settings.scale = scale.round() as u32;
        }
    }

    /// The panel at the bottom. Only its tabs are left when it is folded.
    pub fn below_panel(&mut self, ui: &mut Ui) {
        let frame = Frame::new().fill(PANEL).outer_margin(Margin {
            top: 2,
            ..Margin::ZERO
        });
        let whole = Panel::bottom("below")
            .resizable(true)
            .default_size(268.0)
            .size_range(110.0..=460.0)
            .show_separator_line(false)
            .frame(frame);
        let folded = Panel::bottom("folded below")
            .resizable(false)
            .exact_size(28.0)
            .show_separator_line(false)
            .frame(frame);
        let mut is_open = !self.is_below_folded;
        let before = is_open;
        Panel::show_switched(ui, &mut is_open, folded, whole, |ui, is_open| {
            self.below(ui, is_open);
        });
        // Dragged shut, or open again.
        if is_open != before {
            self.is_below_folded = !is_open;
        }
    }

    fn below(&mut self, ui: &mut Ui, is_open: bool) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let chosen = BELOW.iter().position(|(_, below)| *below == self.below);
        let names = BELOW.map(|(name, _)| name);
        let mut folds = false;
        let clicked = tabs_with(ui, &names, chosen.unwrap_or(0), |ui| {
            ui.add_space(6.0);
            let (icon, hint) = match is_open {
                true => (icons::DOWN, format!("Fold  {COMMAND}B")),
                false => (icons::UP, format!("Unfold  {COMMAND}B")),
            };
            folds = icon_button(ui, icon, &hint, Look::Plain, true).clicked();
        });
        if folds || clicked.is_some() && clicked == chosen {
            self.commands.push(Command::FoldBelow);
        } else if let Some(clicked) = clicked {
            self.open_below(BELOW[clicked].1);
        }
        if !is_open {
            return;
        }
        match self.below {
            Below::Assets => self.assets(ui),
            Below::Console => self.console(ui),
            Below::Animation => self.animation_tab(ui),
            Below::Mixer => self.mixer_tab(ui),
        }
    }

    fn assets(&mut self, ui: &mut Ui) {
        const FOLDERS: [&str; 11] = ASSET_FOLDERS;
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
            let room = ui.available_width() - 440.0;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                search(ui, &mut self.searches[1], room.clamp(70.0, 200.0));
                ui.add_space(4.0);
                ui.add_enabled_ui(editable, |ui| {
                    if self.folder == SOUND_FOLDER {
                        if ui.button("Import Sound…").clicked() {
                            self.sound_act(SoundAct::Import(Vec::new()));
                        }
                        Popup::menu(&drop_button(ui, "New")).show(|ui| {
                            self.new_sound_items(ui, editable);
                        });
                    } else {
                        Popup::menu(&drop_button(ui, "Import")).show(|ui| {
                            self.import_items(ui, editable);
                        });
                    }
                    if matches!(self.folder, 0 | SCREEN_FOLDER) {
                        self.new_screen_button(ui);
                    }
                    if ui.button("New Script").clicked() {
                        self.code_act(CodeAct::New(Vec::new(), Start::Script));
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
                let document = &self.document;
                let (materials, images, codes, reusables, sounds, screens) = match self.example {
                    Some(_) => (0, 0, 0, 0, 0, 0),
                    None => (
                        document.materials.len(),
                        document.images.len(),
                        document.scripts.len(),
                        document.reusables.len(),
                        document.sounds.len() + document.attenuations.len(),
                        document.screens.len(),
                    ),
                };
                let files = |kind| match self.example {
                    Some(_) => 0,
                    None => document.files_of_kind(kind).count(),
                };
                let (models, skies) = (files(FileKind::Model), files(FileKind::Hdri));
                let (shapes, scenes) = (SHAPES.len(), SCENES.len() + 1);
                let all = shapes + models + materials + images + scenes;
                let all = all + skies + codes + reusables + sounds + screens;
                let sizes = [
                    all, shapes, models, materials, images, skies, codes, reusables, sounds,
                    screens, scenes,
                ];
                for (index, name) in FOLDERS.into_iter().enumerate() {
                    let row = Row {
                        icon: Some(icons::FOLDER),
                        text: name,
                        right: &sizes[index].to_string(),
                        selected: self.folder == index,
                        ..Row::default()
                    };
                    let response = row.show(ui, 22.0, 10.0);
                    if response.clicked() {
                        self.folder = index;
                    }
                    // Dropped here, it leaves its folder.
                    if !matches!(index, 1 | EXAMPLE_FOLDER) {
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
        let adds = editable && !self.is_tab_open();
        inside(ui, rect.with_min_x(left.right() + 1.0).shrink(8.0), |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                ui.horizontal_wrapped(|ui| {
                    for (name, shape) in SHAPES {
                        if self.folder > 1 || !found(name) {
                            continue;
                        }
                        let adds = adds && !(shape.is_far() && self.far_object(shape).is_some());
                        // The others have an icon, such as the sun and smoke.
                        let picture = shape_picture(ui, shape);
                        let icon = picture.is_none().then(|| shape_icon(shape));
                        let response = tile(ui, name, icon, adds);
                        if let Some(picture) = &picture {
                            let place = response.rect.with_max_y(response.rect.bottom() - 22.0);
                            let color = Color32::WHITE.gamma_multiply(if adds { 1.0 } else { 0.5 });
                            ui.painter().image(picture.id(), place, WHOLE, color);
                        }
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
                            if let Some(picture) = &picture {
                                let place = Rect::from_center_size(point, vec2(82.0, 54.0));
                                let color = Color32::from_white_alpha(230);
                                painter.image(picture.id(), place, WHOLE, color);
                            } else {
                                let square = Rect::from_center_size(point, Vec2::splat(28.0));
                                shape_icon(shape).paint(&painter, square, Color32::WHITE);
                            }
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
                            Shape::Terrain => {
                                "Hills with a valley and a river bed. Click to add, or drag into the \
                                 scene"
                            }
                            Shape::Volume => {
                                "Post Process Volume: gives a place its own fog, brightness and \
                                 colors. Click to add, or drag into the scene"
                            }
                            Shape::Sound => {
                                "A place that a sound comes from, such as a stream or birds. Click to \
                                 add, or drag into the scene"
                            }
                            _ => "Click to add, or drag into the scene",
                        });
                    }
                    self.reusable_tiles(ui, &found);
                    self.file_tiles(ui, &found);
                    self.material_tiles(ui, &found);
                    self.code_tiles(ui, &found);
                    self.sound_tiles(ui, &found);
                    self.screen_tiles(ui, &found);
                    let name = scenes::title(V8.id);
                    if matches!(self.folder, 0 | EXAMPLE_FOLDER) && found(&name) {
                        let response = tile(ui, &name, None, true);
                        let picture = response.rect.with_max_y(response.rect.bottom() - 22.0);
                        example_picture(ui, V8.id, picture);
                        demo_state(ui, &self.demos, picture);
                        if response.on_hover_text(demo_hint(&self.demos)).clicked() {
                            self.commands.push(demo_command(&self.demos));
                        }
                    }
                    for (id, about, _) in SCENES {
                        let name = scenes::title(id);
                        if !matches!(self.folder, 0 | EXAMPLE_FOLDER) || !found(&name) {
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

    fn new_code_items(&mut self, ui: &mut Ui, editable: bool) {
        for start in [Start::Script, Start::Game] {
            let command = Command::Code(CodeAct::New(Vec::new(), start));
            self.item(ui, start.label(), "", editable, command);
        }
        if is_listing(ui) {
            return self.new_kind_items(ui, editable);
        }
        sub_menu(ui, "New Script for a Kind", |ui| {
            self.new_kind_items(ui, editable);
        });
    }

    /// Objects that are ready to play, such as enemies and doors.
    fn kind_menu(&mut self, ui: &mut Ui, editable: bool) {
        // They are found by their name too.
        if is_listing(ui) {
            return self.kind_items(ui, editable);
        }
        sub_menu(ui, "Add Ready-Made Object", |ui| {
            self.kind_items(ui, editable)
        });
    }

    /// What a right click in the assets offers, where nothing has a menu of its own.
    pub fn create_menu(&mut self, ui: &mut Ui, editable: bool) {
        let folder = FolderAct::New(Kind::Assets, Vec::new());
        self.new_folder_item(ui, "New Folder", folder, editable);
        let command = Command::Material(Act::New(Vec::new()));
        self.item(ui, "New Material", "", editable, command);
        let command = Command::Material(Act::NewFunction);
        self.item(ui, "New Material Function", "", editable, command);
        self.new_code_items(ui, editable);
        self.new_sound_items(ui, editable);
        sub_menu(ui, "New Screen", |ui| self.new_screen_items(ui, editable));
        menu_line(ui);
        self.import_items(ui, editable);
    }

    fn new_sound_items(&mut self, ui: &mut Ui, editable: bool) {
        for (name, act) in [
            ("New Sound Cue", SoundAct::NewCue(Vec::new())),
            ("New Synth", SoundAct::NewSynth),
            ("New Music", SoundAct::NewMusic),
            (
                "New Sound Attenuation",
                SoundAct::NewAttenuation(Vec::new()),
            ),
        ] {
            self.item(ui, name, "", editable, Command::Sound(act));
        }
    }

    /// Everything that can be brought into the assets.
    fn import_items(&mut self, ui: &mut Ui, editable: bool) {
        self.file_import_items(ui, editable);
        let command = Command::Code(CodeAct::Import);
        self.item(ui, "Import Script…", "", editable, command);
    }

    fn file_import_items(&mut self, ui: &mut Ui, editable: bool) {
        let command = Command::File(FileAct::Import(FileKind::Model));
        self.item(ui, "Import 3D Model…", "", editable, command);
        let keys = format!("{SHIFT}{COMMAND}I");
        let command = Command::Material(Act::Import(None));
        self.item(ui, "Import Image…", &keys, editable, command);
        let command = Command::File(FileAct::Import(FileKind::Hdri));
        self.item(ui, "Import HDRI…", "", editable, command);
        let command = Command::Sound(SoundAct::Import(Vec::new()));
        self.item(ui, "Import Sound…", "", editable, command);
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
        let messages = self.messages.iter();
        let found: Vec<_> = messages
            .filter(|message| {
                self.levels[message.level as usize]
                    && (wanted.is_empty() || message.text.to_lowercase().contains(&wanted))
            })
            .collect();
        ScrollArea::vertical()
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show_rows(ui, 22.0, found.len(), |ui, rows| {
                for row in rows {
                    let message = found[row];
                    let index = message.level as usize;
                    let fill = match row % 2 {
                        0 => PANEL,
                        _ => Color32::from_rgb(39, 41, 44),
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

    /// The name of what is selected in the assets or the Mixer.
    fn asset_label(&self, asset: Asset) -> Option<String> {
        let document = &self.document;
        Some(match asset {
            Asset::Shape(shape) => shape.name().into(),
            Asset::Material(id) => document.material(id)?.name.clone(),
            Asset::Image(id) => document.image(id)?.name.clone(),
            Asset::Code(id) => document.script(id)?.file(),
            Asset::Sound(id) => document.sound(id)?.name.clone(),
            Asset::Attenuation(id) => document.attenuation(id)?.name.clone(),
            Asset::Screen(id) => document.screen(id)?.name.clone(),
            Asset::Reusable(id) => document.reusable(id)?.name.clone(),
            Asset::Group(id) => document.mixer.group(id)?.name.clone(),
            Asset::File(id) => document.file(id)?.name.clone(),
        })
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
                format!("{state} {time:.1} s{physics}. Stop puts everything back but the mix.")
            }
            Play::Stopped if self.is_recording() => {
                let time = self.shown_time();
                format!("Recording at {time:.2} s. Changes to an object become keys.")
            }
            Play::Stopped => {
                let selected = match self.selected_object() {
                    _ if self.waits_to_play.is_some() => "Compiling the code".into(),
                    _ if self.codes.shown.is_some() => self.code_status(),
                    _ if self.cues.shown.is_some() => self.cue_status(),
                    _ if self.screens.shown.is_some() => self.screen_status(),
                    _ if self.materials.shown.is_some() => self.graph_status().unwrap_or_default(),
                    Some(_) if self.selected.len() > 1 => {
                        count(self.selected.len(), "object") + " selected"
                    }
                    Some(object) => format!("{} selected", object.name),
                    None if self.example.is_some() => "Example, edit a copy to change it".into(),
                    None => match self
                        .materials
                        .asset
                        .and_then(|asset| self.asset_label(asset))
                    {
                        Some(name) => format!("{name} selected"),
                        None => "Nothing selected".into(),
                    },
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
            let scale = self.drawn_scale();
            format!(
                "{} quality, rendered at {scale}%",
                preset_name(self.settings)
            )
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
pub const ASSET_FOLDERS: [&str; 11] = [
    "All",
    "Shapes",
    "Models",
    "Materials",
    "Images",
    "Skies",
    "Scripts",
    "Reusable",
    "Sounds",
    "Screens",
    "Examples",
];
/// Where they are in that list.
pub const MODEL_FOLDER: usize = 2;
pub const MATERIAL_FOLDER: usize = 3;
pub const IMAGE_FOLDER: usize = 4;
pub const SKY_FOLDER: usize = 5;
pub const CODE_FOLDER: usize = 6;
pub const REUSABLE_FOLDER: usize = 7;
pub const SOUND_FOLDER: usize = 8;
pub const SCREEN_FOLDER: usize = 9;
const EXAMPLE_FOLDER: usize = 10;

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

/// A picture that comes with Maximus, which is read when it is first needed.
fn known_picture(
    ui: &Ui,
    name: &str,
    read: impl FnOnce() -> Option<egui::ColorImage>,
) -> Option<egui::TextureHandle> {
    let id = Id::unique(("picture of", name));
    let known = ui.data(|data| data.get_temp::<egui::TextureHandle>(id));
    known.or_else(|| {
        // It is shown smaller than it is.
        let options = egui::TextureOptions::LINEAR;
        let texture = ui.ctx().load_texture(name, read()?, options);
        ui.data_mut(|data| data.insert_temp(id, texture.clone()));
        Some(texture)
    })
}

pub fn shape_picture(ui: &Ui, shape: Shape) -> Option<egui::TextureHandle> {
    let name = format!("shape {}", shape.name());
    known_picture(ui, &name, || scenes::shape_picture(shape))
}

/// A picture of an example.
pub fn example_picture(ui: &Ui, name: &str, rect: Rect) {
    if let Some(texture) = known_picture(ui, name, || scenes::picture(name)) {
        fill_with(ui, &texture, rect);
    }
}

pub fn template_picture(ui: &Ui, template: &Template, rect: Rect) {
    let name = format!("template {}", template.name);
    if let Some(texture) = known_picture(ui, &name, || template.picture()) {
        fill_with(ui, &texture, rect);
    }
}

fn fill_with(ui: &Ui, texture: &egui::TextureHandle, rect: Rect) {
    // Fills the place, without the parts that don't fit.
    let [width, height] = texture.resolution().map(|size| size as f32);
    let shown = (rect.width() / rect.height()) / (width / height);
    let size = vec2(shown.min(1.0), (1.0 / shown).min(1.0));
    let part = Rect::from_center_size(pos2(0.5, 0.5), size);
    ui.painter().image(texture.id(), rect, part, Color32::WHITE);
}

/// Says which device it is, and why there is no choice.
fn device_help(ui: &mut Ui, devices: &Devices, chosen: Device) {
    let used = devices.used(chosen);
    Frame::new()
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            if let Some(name) = devices.name(used) {
                ui.label(name);
            }
            if used != chosen {
                ui.label(soft(chosen.missing()));
            } else if used == Device::Cpu {
                ui.label(soft(
                    "The window can feel slower while it works, and other programs too.",
                ));
            }
        });
}

/// What a method of path tracing does, what to expect from it, and where to read more.
fn method_help(ui: &mut Ui, method: Method) {
    let help = method.help();
    Frame::new()
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            ui.label(help.does);
            ui.label(soft(help.expect));
            ui.label(soft(format!("Good for {}", help.good_for)));
            let link = ui.link(egui::RichText::new("How it works").color(FOCUS));
            if link.on_hover_text(help.page).clicked() {
                open_outside(help.page.as_ref());
            }
        });
}

/// Lists the graphics card and the processor by their names, as Cycles does.
fn device_value(ui: &mut Ui, chosen: &mut Device, devices: &Devices) {
    let used = devices.used(*chosen);
    let kinds = used.names();
    Popup::menu(&drop_button(ui, kinds[used.chosen()])).show(|ui| {
        for (index, kind) in kinds.iter().enumerate() {
            let mut device = used;
            device.choose(index);
            let name = devices.name(device);
            let text = match name {
                Some(name) => format!("{name} ({kind})"),
                None => (*kind).into(),
            };
            ui.add_enabled_ui(name.is_some(), |ui| {
                let item = ui.selectable_label(device == used, text);
                if item.on_disabled_hover_text(device.missing()).clicked() {
                    *chosen = device;
                }
            });
        }
    });
}

/// The control for a value of the path tracer.
pub fn path_value(ui: &mut Ui, option: &PathOption, paths: &mut PathSettings, devices: &Devices) {
    if option.name == DEVICE {
        device_value(ui, &mut paths.device, devices);
        return;
    }
    match (option.value)(paths) {
        Value::Whole(value, limits) => {
            let mut shown = *value as f32;
            let fine = *limits.end() > 100;
            let limits = *limits.start() as f32..=*limits.end() as f32;
            let before = shown;
            let response = value_bar(ui, &mut shown, limits, fine, "", None);
            if response.changed() {
                // An arrow key moves less than one, which must not be rounded away.
                if !response.dragged() && shown.round() == before && shown != before {
                    shown = before + (shown - before).signum();
                }
                *value = shown.round() as u32;
            }
        }
        Value::Number(value, limits) => {
            value_bar(ui, value, limits, true, "", None);
        }
        Value::Choice(value) => {
            let names = value.names();
            Popup::menu(&drop_button(ui, names[value.chosen()])).show(|ui| {
                for (index, name) in names.iter().enumerate() {
                    if ui
                        .selectable_label(value.chosen() == index, *name)
                        .clicked()
                    {
                        value.choose(index);
                    }
                }
            });
        }
        Value::Switch(on) => {
            let is_missing = option.name == CLEAN_UP && still_denoiser::library().is_none();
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

pub fn presets(ui: &mut Ui, settings: &mut Settings, enabled: bool) {
    let current = settings.preset();
    for (name, _) in PRESETS {
        let preset = Settings::parse(name).expect("presets are known");
        let scale = format!("{}%", preset.scale);
        let mut shown = capitalized(name);
        if is_listing(ui) {
            // Only in the menu is it clear what they are about.
            shown = format!("Quality: {shown}");
        }
        if menu_item(ui, &shown, &scale, current == Some(*name), enabled) {
            settings.choose(name);
        }
    }
}

/// A panel's part that scrolls, at a place of its own.
fn scrolled(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical()
        .id_salt(name)
        .auto_shrink(false)
        .show(ui, content);
}

/// Says that a technique is needed, with a link to it.
fn hint_with_link(
    ui: &mut Ui,
    text: &str,
    technique: &'static str,
    linked: &mut Option<&'static str>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(soft(text));
        if ui.link("Show it").clicked() {
            *linked = Some(technique);
        }
    });
}

/// A menu in the bar at the top.
fn menu(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui)) {
    if is_listing(ui) {
        list_menu(ui, name);
        return content(ui);
    }
    ui.menu_button(name, |ui| tall_menu(ui, content));
}

/// How a technique is explained to people.
pub struct Technique {
    pub name: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub more: &'static str,
}

/// About the size that upscaling starts from.
pub const DRAWN_AT: &str = "How large the picture is drawn before Upscaling enlarges it, in percent of \
                            the full width and height. Lower is faster, higher is sharper.";
pub const DRAWN_AT_NEEDS: &str =
    "Only used with Upscaling. Without it, everything is drawn at full size.";

/// What makes the picture large.
pub fn upscaler_name(has_metal_fx: bool) -> &'static str {
    match has_metal_fx {
        true => "Uses MetalFX from Apple.",
        false => "Uses the upscaler of Maximus, because MetalFX is not available.",
    }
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
pub const NEEDS_RAYS: [&str; 5] = [
    "gi",
    "demandprobes",
    "simpleleaves",
    "manylights",
    "rayreflections",
];

/// In the order of the settings window. It explains every one of `TECHNIQUES`.
pub const EXPLAINED: [Technique; 33] = [
    Technique {
        name: "sun",
        title: "Sun",
        about: "Direct light from the sun.",
        more: "Without it, only lamps and the sky light the scene.",
    },
    Technique {
        name: "lights",
        title: "Lamps",
        about: "Direct light from the lamps in the scene.",
        more: "How strong and how far a lamp shines is set on each lamp.",
    },
    Technique {
        name: "sky",
        title: "Sky",
        about: "Light from the sky.",
        more: "Fills the shadows. Without Bounced Light, not even a roof blocks it.",
    },
    Technique {
        name: "gi",
        title: "Bounced Light",
        about: "Light bounces from one surface to the next.",
        more: "A red wall colors what is next to it, and a closed room is dark. Follows changes \
               within about a second. Needs a graphics card with ray queries.",
    },
    Technique {
        name: "demandprobes",
        title: "Demand-Driven Probes",
        about: "Spends the rays of bounced light where the picture needs them.",
        more: "Needs Bounced Light. More accurate indoors, with a quarter of the rays. Little to see \
               in the open. Older light may show after a quick turn.",
    },
    Technique {
        name: "lampshadows",
        title: "Lamp Shadows",
        about: "Shadows cast by the two lamps that light most of what is around the camera.",
        more: "Each of the two lamps draws the scene in six directions.",
    },
    Technique {
        name: "manylights",
        title: "Many Lights",
        about: "Every lamp casts shadows, however many there are, and soft ones if it has a Source Radius.",
        more: "Each pixel looks for one lamp whether something is in the way, and earlier frames smooth \
               the result. Replaces Lamp Shadows, except in fog. Needs a graphics card with ray queries.",
    },
    Technique {
        name: "shadows",
        title: "Sun Shadows",
        about: "Shadows cast by the sun, sharper near the camera.",
        more: "Uses cascaded shadow maps.",
    },
    Technique {
        name: "gtao",
        title: "Ambient Occlusion",
        about: "Darkens the light from all around where things block it.",
        more: "Corners and the foot of objects look darker, as they do in real light.",
    },
    Technique {
        name: "reflections",
        title: "Reflections",
        about: "Smooth surfaces mirror what else is in the picture.",
        more: "Only what the camera sees can be mirrored. Everything else comes from the sky and \
               the bounced light, as without it, or from Ray Reflections.",
    },
    Technique {
        name: "rayreflections",
        title: "Ray Reflections",
        about: "Mirrors what is outside of the picture, too.",
        more: "Where Reflections finds nothing in the picture, a ray looks for what is there: behind \
               the camera, below a table, around a corner. What it finds mirrors only the sky and the \
               bounced light itself. Glass and what has Emissive are missing in it, and water and glass \
               don't mirror with it yet.",
    },
    Technique {
        name: "virtualizedgeometry",
        title: "Virtualized Geometry",
        about: "Draws each part of a mesh only as detailed as can be seen.",
        more: "Meshes are cut into clusters, which takes a moment the first time. Shadows still \
               use the whole meshes.",
    },
    Technique {
        name: "showclusters",
        title: "Show Clusters",
        about: "Gives each cluster of virtualized geometry a color of its own.",
        more: "Only does something while Virtualized Geometry is on.",
    },
    Technique {
        name: "virtualtexturing",
        title: "Virtual Texturing",
        about: "Only keeps the parts of images that can be seen in graphics memory.",
        more: "Shows images with up to 4096 instead of 2048 pixels on each side. What comes into \
               view can be blurry for a moment.",
    },
    Technique {
        name: "culling",
        title: "Skip What Is Out of View",
        about: "Only draws what the camera can see.",
        more: "Changes the speed, not the picture.",
    },
    Technique {
        name: "lod",
        title: "Simpler Meshes Far Away",
        about: "Draws simpler meshes where nobody can tell.",
        more: "Helps most in scenes with a great many objects.",
    },
    Technique {
        name: "impostors",
        title: "Impostors",
        about: "Draws small, distant objects as flat pictures of them.",
        more: "Each picture is taken once, from all around. Worth it in large scenes with detailed \
               models. Simple shapes, glowing things, materials made of nodes and images that repeat \
               every meter keep their meshes.",
    },
    Technique {
        name: "voxeltrees",
        title: "Voxel Trees",
        about: "Draws distant leaves as voxels the size of a pixel.",
        more: "Trees keep their full shape far away, and the leaves need no images with holes there. \
               Close leaves, trunks, materials made of nodes and Virtual Shadows keep their meshes.",
    },
    Technique {
        name: "simpleleaves",
        title: "Simple Leaves",
        about: "Light that bounces sees simple leaves, made from voxels.",
        more: "They cover as much as the real ones and have no holes, so rays find them sooner. Leaves with materials made of nodes stay as they are. Only with \
               Bounced Light and without Many Lights, whose shadows show single leaves.",
    },
    Technique {
        name: "virtualshadows",
        title: "Virtual Shadows",
        about: "Sharp shadows of the sun, close to the camera and far away.",
        more: "Only draws the parts of the shadow that the picture needs, and keeps them until \
               something moves. Replaces the usual shadow map of Sun Shadows, which has to be on, except \
               on water and particles, and in fog that light shines through. \
               Needs a graphics card with clip distances.",
    },
    Technique {
        name: "volumetrics",
        title: "Fog and Clouds",
        about: "Light shines through fog, and clouds drift across the sky.",
        more: "Shows beams of light where the sun or a lamp shines past something, fog that lies low, \
               and clouds with their shadows. World has the settings for them. Path tracing shows \
               even fog instead, and no clouds.",
    },
    Technique {
        name: "wind",
        title: "Wind",
        about: "Trees and grass sway in the wind.",
        more: "Moves everything whose Sway is above 0, while the scene plays. World says how the \
               wind blows. Bounced light and path tracing show plants standing still.",
    },
    Technique {
        name: "occlusion",
        title: "Occlusion Culling",
        about: "Skips objects that are hidden behind others.",
        more: "Draws what the last frame showed, then compares everything else with that. The \
               picture stays the same. Virtualized Geometry and Voxel Trees don't use it.",
    },
    Technique {
        name: "contactshadows",
        title: "Contact Shadows",
        about: "Fine shadows where things touch.",
        more: "Looks for small things next to each point that are too fine for the other shadows. \
               For the sun with Sun Shadows on, and for the lamps of Lamp Shadows. Only sees what is in \
               the picture.",
    },
    Technique {
        name: "subsurface",
        title: "Subsurface Scattering",
        about: "Light gets into skin and wax, which makes them soft.",
        more: "For objects whose Scatter Radius is above 0, and materials with the Shading Model \
               Subsurface. Light comes out next to where it went in, red light the furthest. Only \
               sees what is in the picture. Path tracing always shows it.",
    },
    Technique {
        name: "depthoffield",
        title: "Depth of Field",
        about: "Blurs what is out of focus.",
        more: "Each camera has its own aperture and focus distance. The view of the editor focuses \
               on what is in its middle. Path tracing shows everything sharp.",
    },
    Technique {
        name: "motionblur",
        title: "Motion Blur",
        about: "Blurs what moves, as in a film.",
        more: "Also when the camera moves. The shutter is open half of the time from one picture to \
               the next. Path tracing and saved pictures show everything sharp.",
    },
    Technique {
        name: "autoexposure",
        title: "Automatic Exposure",
        about: "Shows dark places brighter and bright ones darker.",
        more: "Gets used to the light like an eye, faster when it gets brighter. A night still looks \
               darker than a day. Exposure in the World tab makes everything brighter or darker than \
               that. Works with path tracing too.",
    },
    Technique {
        name: "streaming",
        title: "World Streaming",
        about: "Only keeps detailed models in graphics memory where the camera is close.",
        more: "The simplest version of every model stays, so distant things never disappear. For \
               worlds with many different models. Path tracing always has all of them.",
    },
    Technique {
        name: "hierarchicalinstancing",
        title: "Hierarchical Instancing",
        about: "Keeps a branch that a tree repeats only once in graphics memory.",
        more: "Finds twigs and leaves that a model has hundreds of times, and draws close trees from \
               them. Light rays and Virtual Shadows use simpler trees. Does nothing for models that don't \
               repeat, or together with World Streaming. Path tracing always has whole trees.",
    },
    Technique {
        name: "film",
        title: "Film Look",
        about: "The look of the World tab: glow, tones and colors.",
        more: "Costs nothing while the look is Plain. Path-traced pictures have it too.",
    },
    Technique {
        name: "clusters",
        title: "Lamp Clusters",
        about: "Only lights a pixel with the lamps that reach it.",
        more: "Helps in scenes with many lamps.",
    },
    Technique {
        name: "upscaling",
        title: "Upscaling",
        about: "Draws the picture smaller, then enlarges it to full size with earlier frames. That gives you more frames per second.",
        more: "The size is set with Resolution: 60% means 60% of the width and height. At 100%, it smooths edges. Off, every pixel of the window is drawn. Uses MetalFX on a Mac.",
    },
];

pub fn technique(name: &str) -> &'static Technique {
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
pub mod tests {
    use super::*;
    use crate::settings::TECHNIQUES;

    /// Draws one frame of the editor, and returns where each text is.
    pub fn draw(editor: &mut Editor, context: &egui::Context, events: Vec<egui::Event>) -> Texts {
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

    pub type Texts = Vec<(String, Pos2)>;

    pub fn click(editor: &mut Editor, context: &egui::Context, at: Pos2, button: PointerButton) {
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
    fn the_speeds_of_the_camera_are_above_the_viewport() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        let context = egui::Context::default();
        apply_style(&context);
        draw(&mut editor, &context, Vec::new());
        let find = |texts: &Texts, name: &str| {
            let found = texts.iter().find(|(text, _)| text == name);
            found.map(|(_, at)| *at)
        };
        let button = find(&draw(&mut editor, &context, Vec::new()), "4 m/s").unwrap();
        click(&mut editor, &context, button, PointerButton::Primary);
        assert!(editor.shows_speeds);
        for name in ["Camera Speed", "Scroll Speed"] {
            let texts = draw(&mut editor, &context, Vec::new());
            let from = find(&texts, name).unwrap() + vec2(110.0, 0.0);
            let to = from + vec2(40.0, 0.0);
            let press = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let moved = egui::Event::PointerMoved;
            draw(&mut editor, &context, vec![moved(from), press(from, true)]);
            draw(&mut editor, &context, vec![moved(to)]);
            draw(&mut editor, &context, vec![press(to, false)]);
            assert!(editor.shows_speeds, "it stays open");
        }
        assert!(editor.walk.speed > 5.0, "{}", editor.walk.speed);
        assert!(editor.walk.scrolling > 1.2, "{}", editor.walk.scrolling);
        // The button doesn't move under what is open.
        let texts = draw(&mut editor, &context, Vec::new());
        let text = crate::walk::speed_text(editor.walk.speed);
        assert!((find(&texts, &text).unwrap().x - button.x).abs() < 12.0);
        click(
            &mut editor,
            &context,
            pos2(600.0, 400.0),
            PointerButton::Primary,
        );
        draw(&mut editor, &context, Vec::new());
        assert!(!editor.shows_speeds);
    }

    #[test]
    fn scrolling_is_as_fast_as_was_chosen() {
        let zoomed = |scrolling: f32| {
            let mut editor = Editor::new(None, None);
            editor.run_now(Command::New);
            editor.walk.set_scrolling(scrolling);
            let context = egui::Context::default();
            apply_style(&context);
            let at = egui::Event::PointerMoved(pos2(600.0, 400.0));
            draw(&mut editor, &context, vec![at]);
            let before = editor.distance;
            let wheel = egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                // Away, because coming closer depends on what is there.
                delta: vec2(0.0, -1.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Default::default(),
            };
            draw(&mut editor, &context, vec![wheel]);
            while editor.walk.is_moving() {
                editor.move_view(1.0 / 60.0);
            }
            (editor.distance / before).ln()
        };
        let usual = zoomed(1.0);
        assert!(usual > 0.0);
        assert!((zoomed(3.0) / usual - 3.0).abs() < 0.01);
    }

    #[test]
    fn scenes_are_added_and_renamed_in_their_tabs() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        let context = egui::Context::default();
        apply_style(&context);
        draw(&mut editor, &context, Vec::new());
        // The tabs are above the viewport, and the menu bar has the name of the project.
        let tab = |texts: &[(String, Pos2)], name: &str| {
            let tabs = |(text, at): &&(String, Pos2)| text == name && (55.0..90.0).contains(&at.y);
            texts.iter().find(tabs).expect("there is such a tab").1
        };
        let at = tab(&draw(&mut editor, &context, Vec::new()), "Scene");
        for _ in 0..2 {
            click(&mut editor, &context, at, PointerButton::Primary);
        }
        editor.run_commands();
        draw(&mut editor, &context, Vec::new());
        let typed = vec![egui::Event::Text("Forest".into())];
        draw(&mut editor, &context, typed);
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        draw(&mut editor, &context, vec![enter]);
        editor.run_commands();
        assert_eq!(editor.document.name, "Forest");
        editor.run_now(Command::Scene(SceneAct::Add));
        let texts = draw(&mut editor, &context, Vec::new());
        tab(&texts, "Scene *");
        let forest = tab(&texts, "Forest *");
        click(&mut editor, &context, forest, PointerButton::Primary);
        editor.run_commands();
        assert_eq!((editor.scenes.place(), editor.scenes.count()), (0, 2));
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
                if ["Cloud Height", "Wind Direction"].contains(&text.galley.text()) {
                    assert!(!text.galley.elided, "{}", text.galley.text());
                }
            }
        }
        assert!(names.iter().any(|name| name == "Wind Direction"));
    }

    #[test]
    fn the_console_shows_the_newest_of_many_messages() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        editor.messages.clear();
        for number in 0..900 {
            let level = if number % 2 == 0 {
                Level::Info
            } else {
                Level::Warning
            };
            editor.say(level, format!("Message {number}"));
        }
        editor.open_below(Below::Console);
        let context = egui::Context::default();
        apply_style(&context);
        let seen = |editor: &mut Editor| -> Vec<String> {
            (0..3).for_each(|_| drop(draw(editor, &context, Vec::new())));
            let texts = draw(editor, &context, Vec::new()).into_iter();
            let texts = texts.map(|(text, _)| text);
            texts.filter(|text| text.starts_with("Message ")).collect()
        };
        let all = seen(&mut editor);
        assert_eq!(all.last().unwrap(), "Message 899");
        // Those out of sight cost nothing.
        assert!(all.len() > 3 && all.len() < 60, "{}", all.len());
        editor.searches[2] = "message 12".into();
        let found = seen(&mut editor);
        assert_eq!(found.last().unwrap(), "Message 129");
        assert!(found.iter().all(|text| text.starts_with("Message 12")));
    }

    /// Clicks on a text in a window of this size, and says where it is.
    fn click_on(editor: &mut Editor, context: &egui::Context, name: &str, size: Vec2) -> Pos2 {
        let texts = draw_in(editor, context, Vec::new(), size);
        let at = texts.iter().find(|(text, _)| text == name).unwrap().1;
        for pressed in [true, false] {
            let event = egui::Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let events = vec![egui::Event::PointerMoved(at), event];
            draw_in(editor, context, events, size);
        }
        draw_in(editor, context, Vec::new(), size);
        at
    }

    /// An editor in a window of this size with the Object menu open, and where its name is.
    fn with_object_menu(size: Vec2) -> (Editor, egui::Context, Pos2) {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        let context = egui::Context::default();
        apply_style(&context);
        draw_in(&mut editor, &context, Vec::new(), size);
        let at = click_on(&mut editor, &context, "Object", size);
        (editor, context, at)
    }

    #[test]
    fn a_long_menu_can_be_scrolled_in_a_small_window() {
        let size = vec2(1040.0, 420.0);
        let (mut editor, context, at) = with_object_menu(size);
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
        let (mut editor, context, _) = with_object_menu(size);
        click_on(&mut editor, &context, "Add", size);
        let texts = draw_in(&mut editor, &context, Vec::new(), size);
        let has = |name: &str| texts.iter().any(|(text, _)| text == name);
        // egui leaves out what is scrolled out of view.
        assert!(has("Move Object to Camera"));
        assert!(has("Add Plane") && has("Add Ambient Sound"));
    }

    #[test]
    fn the_frame_rate_is_shown_when_it_is_switched_on() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        let context = egui::Context::default();
        apply_style(&context);
        for _ in 0..60 {
            editor.frame_rate.count(1.0 / 50.0, Some(0.003), 1);
        }
        let seen = |editor: &mut Editor| {
            let texts = draw(editor, &context, Vec::new());
            texts.iter().any(|(text, _)| text == "50 fps  CPU 3.0 ms")
        };
        assert!(!seen(&mut editor));
        editor.show_frame_rate = true;
        assert!(seen(&mut editor));
        editor.full_window = true;
        assert!(seen(&mut editor));
        // What a setting costs shows even if the screen limits the frame rate.
        editor.frame_rate.worked(0.004);
        editor.frame_rate.worked(0.006);
        for _ in 0..30 {
            editor.frame_rate.count(1.0 / 50.0, Some(0.003), 1);
        }
        let text = editor.frame_rate.text().unwrap();
        assert_eq!(text, "50 fps  CPU 3.0 ms  GPU 5.0 ms");
        // Three of four are made up.
        for _ in 0..40 {
            editor.frame_rate.count(1.0 / 50.0, Some(0.003), 4);
        }
        let text = editor.frame_rate.text().unwrap();
        assert!(text.starts_with("200 fps  50 drawn  CPU 3.0 ms"), "{text}");
        // A pause says nothing about the speed.
        editor.frame_rate.count(30.0, Some(0.003), 1);
        assert_eq!(editor.frame_rate.text(), None);
        // The mouse moves over a static picture.
        for _ in 0..90 {
            editor.frame_rate.rest(1.0 / 60.0);
        }
        assert!(editor.frame_rate.text().unwrap().starts_with("1 fps"));
    }

    #[test]
    fn path_tracing_shows_its_samples_instead_of_the_frame_rate() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        let context = egui::Context::default();
        apply_style(&context);
        for _ in 0..60 {
            editor.frame_rate.count(1.0 / 50.0, Some(0.003), 1);
        }
        editor.can_path_trace = true;
        let mut seen = |path_tracing, show_frame_rate, full_window| {
            editor.path_tracing = path_tracing;
            editor.path_samples = path_tracing.then_some((10, 1024));
            editor.show_frame_rate = show_frame_rate;
            editor.full_window = full_window;
            let texts = draw(&mut editor, &context, Vec::new());
            let count = |part: &str| texts.iter().filter(|(text, _)| text.contains(part)).count();
            (count(" fps"), count("10 of 1,024 samples"))
        };
        for full_window in [false, true] {
            assert_eq!(seen(false, true, full_window), (1, 0));
            assert_eq!(seen(true, true, full_window), (0, 1));
            assert_eq!(seen(true, false, full_window), (0, 1));
        }
    }

    #[test]
    fn every_technique_is_explained() {
        for (name, _) in TECHNIQUES {
            assert_eq!(technique(name).name, *name);
        }
    }

    #[test]
    fn every_technique_is_switched_by_its_row() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        (editor.can_bounce_light, editor.can_page_shadows) = (true, true);
        editor.tab = Tab::Render;
        let context = egui::Context::default();
        apply_style(&context);
        let size = vec2(1280.0, 2000.0);
        let find = |editor: &mut Editor, name: &str| {
            draw_in(editor, &context, Vec::new(), size);
            let texts = draw_in(editor, &context, Vec::new(), size);
            // The assets below have a sun and a sky too.
            let is_row = |at: Pos2| at.x > 900.0 && at.y < size.y - 260.0;
            let found = texts.iter().rfind(|(text, at)| text == name && is_row(*at));
            found
                .unwrap_or_else(|| panic!("{name} is not in the tab"))
                .1
        };
        let click = |editor: &mut Editor, at: Pos2| {
            for pressed in [true, false] {
                let event = egui::Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                let events = vec![egui::Event::PointerMoved(at), event];
                draw_in(editor, &context, events, size);
            }
        };
        for (name, _) in TECHNIQUES {
            // Those have three buttons, see `lamp_row`.
            if ["lampshadows", "manylights"].contains(name) {
                continue;
            }
            // Everything on, so that no row waits for another one.
            for (other, _) in TECHNIQUES {
                editor.settings.switch(other, true);
            }
            let before = editor.settings;
            let at = find(&mut editor, technique(name).title);
            for turn in 1..=10 {
                click(&mut editor, at);
                let mut expected = before;
                expected.switch(name, turn % 2 == 0);
                assert_eq!(editor.settings, expected, "{name}, click {turn}");
            }
        }
        for (button, one, all) in [
            ("Off", false, false),
            ("Two", true, false),
            ("All", false, true),
        ] {
            let at = find(&mut editor, button);
            click(&mut editor, at);
            let has = |name| editor.settings.has(name);
            assert_eq!(has("manylights"), all, "{button}");
            assert!(all || has("lampshadows") == one, "{button}");
        }
        // The size only counts with upscaling, and is kept while that is off.
        editor.settings = Settings::parse("high+scale60").unwrap();
        let at = find(&mut editor, "Upscaling");
        click(&mut editor, at);
        assert_eq!(
            (editor.settings.drawn_at(), editor.settings.scale),
            (100, 60)
        );
        click(&mut editor, at);
        assert_eq!(editor.settings.drawn_at(), 60);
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
            let mut output = context.run_ui(input, |ui| {
                path_value(ui, option, &mut paths, &Devices::default())
            });
            output.textures_delta.clear();
            paths.bounces
        };
        press(None);
        // To its bar.
        press(Some(egui::Key::Tab));
        press(None);
        assert_eq!(press(Some(egui::Key::ArrowRight)), 9);
        assert_eq!(press(Some(egui::Key::ArrowRight)), 10);
        assert_eq!(press(Some(egui::Key::ArrowLeft)), 9);
    }

    /// Where the value of a named row is.
    fn value_of(editor: &mut Editor, context: &egui::Context, name: &str) -> Pos2 {
        let texts = draw(editor, context, Vec::new());
        let (_, name) = texts.iter().find(|(text, _)| text == name).unwrap();
        pos2(1190.0, name.y)
    }

    fn key(key: egui::Key) -> egui::Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn new_scene(context: &egui::Context) -> Editor {
        apply_style(context);
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        editor.run_now(Command::Select(Some(1)));
        for _ in 0..3 {
            draw(&mut editor, context, Vec::new());
        }
        editor
    }

    #[test]
    fn a_value_is_typed_after_a_click_on_its_bar() {
        let context = egui::Context::default();
        let mut editor = new_scene(&context);
        let roughness = |editor: &Editor| editor.document.objects[1].roughness;
        for (typed, end, expected) in [
            ("0,25", egui::Key::Enter, 0.25),
            ("0.8", egui::Key::Escape, 0.25),
            ("7", egui::Key::Enter, 1.0),
            ("rough", egui::Key::Enter, 1.0),
        ] {
            let at = value_of(&mut editor, &context, "Roughness");
            // Pressed and let go within one frame, as when a computer is slow.
            let press = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            draw(&mut editor, &context, vec![Event::PointerMoved(at)]);
            draw(&mut editor, &context, vec![press(true), press(false)]);
            draw(&mut editor, &context, Vec::new());
            draw(&mut editor, &context, vec![Event::Text(typed.into())]);
            draw(&mut editor, &context, vec![key(end)]);
            assert_eq!(roughness(&editor), expected, "{typed}");
        }
    }

    #[test]
    fn a_value_is_dragged_by_its_bar() {
        let context = egui::Context::default();
        let mut editor = new_scene(&context);
        let roughness = |editor: &Editor| editor.document.objects[1].roughness;
        let from = value_of(&mut editor, &context, "Roughness");
        let before = roughness(&editor);
        let to = from + vec2(-60.0, 0.0);
        drag(&mut editor, &context, from, to);
        assert!(roughness(&editor) < before - 0.1, "{}", roughness(&editor));
        editor.check_editing();
        // Only looking at it changes nothing.
        let now = roughness(&editor);
        draw(&mut editor, &context, vec![Event::PointerMoved(from)]);
        assert_eq!(roughness(&editor), now);
    }

    #[test]
    fn the_inspector_shows_only_what_is_searched_for() {
        let context = egui::Context::default();
        let mut editor = new_scene(&context);
        let shows = |texts: &Texts, name: &str| texts.iter().any(|(text, _)| text == name);
        let texts = draw(&mut editor, &context, Vec::new());
        assert!(shows(&texts, "Roughness") && !shows(&texts, "Bounce"));
        editor.side_searches[0] = "bounce".into();
        let texts = draw(&mut editor, &context, Vec::new());
        // Also in a section that is folded.
        assert!(shows(&texts, "Bounce") && shows(&texts, "Physics"));
        assert!(!shows(&texts, "Roughness") && !shows(&texts, "Material "));
        // It can be changed there.
        let at = value_of(&mut editor, &context, "Bounce");
        drag(&mut editor, &context, at, at + vec2(50.0, 0.0));
        assert!(editor.document.objects[1].bounce > 0.0);
        editor.side_searches[0] = "nothing like it".into();
        let texts = draw(&mut editor, &context, Vec::new());
        assert!(shows(&texts, "Clear Search"));
    }

    #[test]
    fn the_finder_uses_what_it_finds() {
        let context = egui::Context::default();
        let mut editor = new_scene(&context);
        let find = |editor: &mut Editor, text: &str| {
            editor.run_now(Command::Find);
            draw(editor, &context, Vec::new());
            draw(editor, &context, Vec::new());
            draw(editor, &context, vec![Event::Text(text.into())]);
            draw(editor, &context, Vec::new());
            draw(editor, &context, vec![key(egui::Key::Enter)]);
            assert!(editor.finder.is_none());
            editor.run_commands();
        };
        let count = editor.document.objects.len();
        find(&mut editor, "add torus");
        assert_eq!(editor.document.objects.len(), count + 1);
        // One that has no command of its own.
        let shown = editor.show_grid;
        find(&mut editor, "grid");
        assert_ne!(editor.show_grid, shown);
        find(&mut editor, "ground");
        assert_eq!(editor.selected_object().unwrap().name, "Ground");
        find(&mut editor, "motion blur");
        assert_eq!(editor.tab, Tab::Render);
        assert!(!editor.has("motionblur"));
        find(&mut editor, "quality: low");
        assert_eq!(editor.settings.preset(), Some("low"));
    }

    #[test]
    fn the_bottom_panel_folds_to_its_tabs() {
        let context = egui::Context::default();
        let mut editor = new_scene(&context);
        let shows = |texts: &Texts, name: &str| texts.iter().any(|(text, _)| text == name);
        let settle = |editor: &mut Editor| {
            for _ in 0..40 {
                editor.run_commands();
                draw(editor, &context, Vec::new());
            }
            draw(editor, &context, Vec::new())
        };
        let texts = settle(&mut editor);
        assert!(shows(&texts, "New Material"));
        let (_, tab) = texts.iter().find(|(text, _)| text == "Assets").unwrap();
        click(&mut editor, &context, *tab, PointerButton::Primary);
        let texts = settle(&mut editor);
        assert!(editor.is_below_folded && !shows(&texts, "New Material"));
        let (_, tab) = texts.iter().find(|(text, _)| text == "Console").unwrap();
        click(&mut editor, &context, *tab, PointerButton::Primary);
        let texts = settle(&mut editor);
        assert!(!editor.is_below_folded && shows(&texts, "Clear"));
    }

    #[test]
    fn a_section_stays_open_while_its_last_value_goes_to_zero() {
        let context = egui::Context::default();
        let mut editor = new_scene(&context);
        editor.document.objects[2].turning = 90.0;
        editor.run_now(Command::Select(Some(2)));
        for _ in 0..3 {
            draw(&mut editor, &context, Vec::new());
        }
        let at = value_of(&mut editor, &context, "Turning");
        editor.document.objects[2].turning = 0.0;
        for _ in 0..3 {
            draw(&mut editor, &context, Vec::new());
        }
        assert_eq!(value_of(&mut editor, &context, "Turning"), at);
    }

    #[test]
    fn found_things_are_seen_while_a_material_is_open() {
        let context = egui::Context::default();
        let mut editor = new_scene(&context);
        editor.run_now(Command::Material(Act::New(Vec::new())));
        let id = editor.document.materials[0].id;
        editor.run_now(Command::Material(Act::Open(id)));
        assert!(editor.is_material_open());
        editor.run_now(Command::Find);
        for events in [vec![], vec![], vec![Event::Text("ground".into())], vec![]] {
            draw(&mut editor, &context, events);
        }
        draw(&mut editor, &context, vec![key(egui::Key::Enter)]);
        editor.run_commands();
        assert!(!editor.is_material_open());
        assert_eq!(editor.selected_object().unwrap().name, "Ground");
    }
}
