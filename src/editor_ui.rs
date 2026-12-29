//! What the editor looks like. The layout follows Blender: menus at the top, a viewport with
//! tools, the outliner and the properties on the right, and a timeline and status bar below.

use egui::{
    Align, Align2, Area, Button, CentralPanel, Color32, ComboBox, CornerRadius, DragValue, Event,
    FontId, Frame, Grid, Id, Key, Layout, Margin, Modal, MouseWheelUnit, Panel, PointerButton,
    Pos2, Rect, Response, RichText, ScrollArea, Sense, Slider, Stroke, TextEdit, Ui, UiBuilder,
    pos2, vec2,
};
use glam::Vec3;

use crate::{
    document::{SHAPES, Shape},
    editor::{Change, Command, Editor, Request, Tab, Tool, axes_in_view},
    scenes::SCENES,
    settings::{PRESETS, SCALES, Settings, TECHNIQUES},
    window_target::VIEWPORT,
};

const HEADER: Color32 = Color32::from_rgb(29, 29, 29);
const PANEL: Color32 = Color32::from_rgb(48, 48, 48);
const FIELD: Color32 = Color32::from_rgb(84, 84, 84);
const HOVERED: Color32 = Color32::from_rgb(101, 101, 101);
const INK: Color32 = Color32::from_rgb(230, 230, 230);
const SOFT: Color32 = Color32::from_rgb(160, 160, 160);
const BLUE: Color32 = Color32::from_rgb(71, 114, 179);
const SELECTED: Color32 = Color32::from_rgb(255, 150, 40);
/// The colors of x, y and z.
const AXES: [Color32; 3] = [
    Color32::from_rgb(235, 70, 85),
    Color32::from_rgb(130, 190, 40),
    Color32::from_rgb(60, 135, 230),
];
const COMMAND: &str = if cfg!(target_os = "macos") {
    "Cmd "
} else {
    "Ctrl "
};

/// Every key and mouse button. The README and the website list the main ones.
const CONTROLS: &[(&str, &str)] = &[
    ("Middle mouse, or two fingers", "Turn around the scene"),
    ("Alt + left mouse", "The same, without a middle button"),
    ("Shift + the same", "Move the view"),
    ("Mouse wheel, pinch, or Ctrl + the same", "Zoom"),
    ("Left click", "Select"),
    ("Alt A", "Select nothing"),
    ("G / R / S", "Move / rotate / scale"),
    (
        "Drag with a tool",
        "Move, rotate or scale. An arrow: along one axis",
    ),
    ("X / Y / Z", "While moving: only along this axis"),
    (
        "Numbers",
        "While moving: an exact distance, angle or factor. - turns it around",
    ),
    ("Enter, or left click", "While moving: keep it"),
    ("Esc, or right click", "While moving: put it back"),
    ("Shift A", "Add an object"),
    ("Shift D", "Duplicate"),
    ("X / Delete", "Delete"),
    ("H / Alt H", "Hide / show everything"),
    (
        "Alt G / Alt R / Alt S",
        "Clear the location / rotation / scale",
    ),
    ("1 / 3 / 7", "Look from the front / right / top"),
    (
        "Period / Home",
        "Look at the selected object / at everything",
    ),
    ("T / N", "Show the toolbar / the sidebar"),
    ("Space", "Play or pause"),
    ("F5", "Play the game"),
    ("Shift F", "Walk through the scene"),
    ("W A S D", "While walking: move"),
    ("Q / E", "While walking: down / up"),
    ("Shift", "While walking: faster"),
    ("P", "While walking: next preset"),
    ("1 to 9", "While walking: switch a technique on or off"),
    ("Esc", "Stop walking, or the game"),
    ("F11", "Fullscreen"),
    ("Cmd or Ctrl + Z / Shift Z", "Undo / redo"),
    (
        "Cmd or Ctrl + N / O / S / Shift S",
        "New / open / save / save as",
    ),
    ("Cmd or Ctrl + Q", "Quit"),
    (
        "Cmd or Ctrl + plus / minus / 0",
        "Larger / smaller / normal text",
    ),
];

pub fn apply_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.interaction.selectable_labels = false;
        style.spacing.item_spacing = vec2(6.0, 4.0);
        style.spacing.button_padding = vec2(8.0, 3.0);
        style.spacing.interact_size.y = 21.0;
        let visuals = &mut style.visuals;
        visuals.panel_fill = PANEL;
        visuals.window_fill = Color32::from_rgb(24, 24, 24);
        visuals.window_stroke = Stroke::new(1.0, Color32::from_rgb(60, 60, 60));
        visuals.extreme_bg_color = Color32::from_rgb(29, 29, 29);
        visuals.selection.bg_fill = BLUE;
        visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        visuals.slider_trailing_fill = true;
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.fg_stroke.color = INK;
        widgets.noninteractive.bg_stroke.color = Color32::from_rgb(29, 29, 29);
        for (widget, fill) in [
            (&mut widgets.inactive, FIELD),
            (&mut widgets.hovered, HOVERED),
            (&mut widgets.active, BLUE),
            (&mut widgets.open, BLUE),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.fg_stroke.color = INK;
            widget.bg_stroke = Stroke::NONE;
            widget.corner_radius = CornerRadius::same(4);
            widget.expansion = 0.0;
        }
    });
}

impl Editor {
    /// Draws everything. Returns what the window has to do.
    pub fn show(&mut self, ui: &mut Ui, can_upscale: bool) -> Option<Request> {
        if self.in_game {
            CentralPanel::no_frame().show(ui, |ui| {
                let rect = ui.max_rect();
                self.set_viewport(rect);
                paint_scene(ui, rect);
                let hint = "Esc to stop";
                let place = rect.left_top() + vec2(12.0, 10.0);
                label_at(ui, place, Align2::LEFT_TOP, hint, 13.0, SOFT);
            });
            return None;
        }
        let frame = |fill| {
            Frame::new()
                .fill(fill)
                .inner_margin(Margin::symmetric(8, 4))
        };
        Panel::top("menus")
            .frame(frame(HEADER))
            .show(ui, |ui| self.menus(ui));
        Panel::bottom("status")
            .frame(frame(HEADER))
            .show(ui, |ui| self.status(ui));
        if self.show_timeline {
            Panel::bottom("timeline")
                .frame(frame(PANEL))
                .show(ui, |ui| self.timeline(ui));
        }
        if self.show_sidebar {
            Panel::right("sidebar")
                .default_size(290.0)
                .size_range(230.0..=480.0)
                .frame(Frame::new().fill(PANEL))
                .show(ui, |ui| {
                    Panel::top("outliner")
                        .resizable(true)
                        .default_size(190.0)
                        .size_range(80.0..=600.0)
                        .frame(frame(Color32::from_rgb(40, 40, 40)))
                        .show(ui, |ui| self.outliner(ui));
                    CentralPanel::no_frame()
                        .frame(frame(PANEL))
                        .show(ui, |ui| self.properties(ui, can_upscale));
                });
        }
        CentralPanel::no_frame().show(ui, |ui| {
            Panel::top("viewport header")
                .exact_size(30.0)
                .frame(frame(PANEL))
                .show(ui, |ui| self.viewport_header(ui));
            CentralPanel::no_frame().show(ui, |ui| self.viewport_area(ui));
        });
        self.add_popup(ui.ctx());
        self.dialogs(ui.ctx())
    }

    fn item(&mut self, ui: &mut Ui, name: &str, keys: &str, enabled: bool, command: Command) {
        let button = Button::new(name).shortcut_text(RichText::new(keys).color(SOFT));
        if ui.add_enabled(enabled, button).clicked() {
            self.commands.push(command);
            ui.close();
        }
    }

    fn menus(&mut self, ui: &mut Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            let editable = self.example.is_none();
            let command = |keys: &str| format!("{COMMAND}{keys}");
            ui.label(RichText::new("Maximus").strong());
            ui.menu_button("File", |ui| {
                self.item(ui, "New", &command("N"), true, Command::New);
                self.item(ui, "Open...", &command("O"), true, Command::Open);
                ui.menu_button("Open Example", |ui| {
                    for (name, about, _) in SCENES {
                        let command = Command::OpenExample(name);
                        self.item(ui, &capitalized(name), about, true, command);
                    }
                });
                ui.separator();
                self.item(ui, "Save", &command("S"), editable, Command::Save);
                let keys = command("Shift S");
                self.item(ui, "Save As...", &keys, editable, Command::SaveAs);
                ui.separator();
                self.item(ui, "Quit", &command("Q"), true, Command::Quit);
            });
            ui.menu_button("Edit", |ui| {
                let (undo, redo) = (editable && self.can_undo(), editable && self.can_redo());
                self.item(ui, "Undo", &command("Z"), undo, Command::Undo);
                self.item(ui, "Redo", &command("Shift Z"), redo, Command::Redo);
                ui.separator();
                let selected = self.selected.is_some();
                self.item(ui, "Duplicate", "Shift D", selected, Command::Duplicate);
                self.item(ui, "Delete", "X", selected, Command::Delete);
            });
            ui.menu_button("Render", |ui| {
                self.rendering(ui);
                ui.separator();
                ui.menu_button("Preset", |ui| presets(ui, &mut self.settings));
                ui.menu_button("Techniques", |ui| techniques(ui, &mut self.settings));
            });
            ui.menu_button("Game", |ui| {
                self.item(ui, "Play Game", "F5", true, Command::PlayGame);
                self.item(ui, "Walk Through", "Shift F", true, Command::Walk);
            });
            ui.menu_button("Window", |ui| {
                ui.checkbox(&mut self.show_toolbar, "Toolbar (T)");
                ui.checkbox(&mut self.show_sidebar, "Sidebar (N)");
                ui.checkbox(&mut self.show_timeline, "Timeline");
                ui.separator();
                let command = Command::ToggleFullscreen;
                self.item(ui, "Toggle Fullscreen", "F11", true, command);
            });
            ui.menu_button("Help", |ui| {
                if ui.button("Keys and Mouse").clicked() {
                    self.show_shortcuts = true;
                }
                if ui.button("About Maximus").clicked() {
                    self.show_about = true;
                }
            });
        });
    }

    fn viewport_header(&mut self, ui: &mut Ui) {
        if let (Some(transform), Some(object)) = (&self.transform, self.selected_object()) {
            ui.label(transform.describe(object));
            return;
        }
        egui::MenuBar::new().ui(ui, |ui| {
            let editable = self.example.is_none();
            let selected = self.selected.is_some();
            ui.menu_button("View", |ui| {
                let command = Command::FrameSelected;
                self.item(ui, "Frame Selected", ".", selected, command);
                self.item(ui, "Frame All", "Home", true, Command::FrameAll);
                ui.separator();
                for (name, keys, side) in [
                    ("Front", "1", Vec3::Z),
                    ("Right", "3", Vec3::X),
                    ("Top", "7", Vec3::Y),
                ] {
                    self.item(ui, name, keys, true, Command::LookFrom(side));
                }
            });
            ui.menu_button("Select", |ui| {
                self.item(ui, "None", "Alt A", selected, Command::Select(None));
                for index in 0..self.document.objects.len() * usize::from(editable) {
                    let name = self.document.objects[index].name.clone();
                    self.item(ui, &name, "", true, Command::Select(Some(index)));
                }
            });
            ui.add_enabled_ui(editable, |ui| {
                ui.menu_button("Add", |ui| self.shapes(ui));
            });
            ui.add_enabled_ui(selected, |ui| {
                ui.menu_button("Object", |ui| {
                    for (name, keys, command) in [
                        ("Move", "G", Command::Transform(Change::Move)),
                        ("Rotate", "R", Command::Transform(Change::Rotate)),
                        ("Scale", "S", Command::Transform(Change::Scale)),
                    ] {
                        self.item(ui, name, keys, true, command);
                    }
                    ui.menu_button("Clear", |ui| {
                        self.item(ui, "Location", "Alt G", true, Command::ClearLocation);
                        self.item(ui, "Rotation", "Alt R", true, Command::ClearRotation);
                        self.item(ui, "Scale", "Alt S", true, Command::ClearScale);
                    });
                    ui.separator();
                    self.item(ui, "Duplicate", "Shift D", true, Command::Duplicate);
                    self.item(ui, "Hide", "H", true, Command::Hide);
                    self.item(ui, "Delete", "X", true, Command::Delete);
                });
            });
            self.item(ui, "Show Hidden", "", editable, Command::ShowAll);
        });
    }

    fn shapes(&mut self, ui: &mut Ui) {
        for (name, shape) in SHAPES {
            if shape == Shape::Lamp {
                ui.separator();
            }
            self.item(ui, name, "", true, Command::Add(shape));
        }
    }

    fn viewport_area(&mut self, ui: &mut Ui) {
        let rect = ui.available_rect_before_wrap();
        self.set_viewport(rect);
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        paint_scene(ui, rect);
        self.navigate(ui, &response);
        if self.transform.is_none() && self.example.is_none() {
            self.select_or_drag(ui, &response);
        }
        // The camera may have moved since.
        self.set_viewport(rect);
        self.paint_selection(ui);
        self.paint_axes(ui, rect);
        if self.show_toolbar {
            self.toolbar(ui, rect);
        }
        if let Some((samples, enough)) = self.path_samples {
            let place = rect.left_bottom() + vec2(12.0, -12.0);
            let text = match samples {
                _ if samples == enough => "Path traced".into(),
                _ => format!("Path tracing: {samples} of {enough} samples"),
            };
            label_at(ui, place, Align2::LEFT_BOTTOM, &text, 13.0, INK);
        }
        if self.walking {
            let hint = "W A S D to move, Q and E for down and up, Shift to go faster, Esc to stop";
            let place = rect.center_bottom() - vec2(0.0, 14.0);
            label_at(ui, place, Align2::CENTER_BOTTOM, hint, 13.0, INK);
        }
    }

    fn navigate(&mut self, ui: &Ui, response: &Response) {
        let (modifiers, moved) = ui.input(|input| (input.modifiers, input.pointer.delta()));
        // Without a middle button, Alt and the left one do the same.
        if response.dragged_by(PointerButton::Middle)
            || modifiers.alt && response.dragged_by(PointerButton::Primary)
        {
            match (modifiers.shift, modifiers.ctrl) {
                (true, _) => self.pan(moved),
                (_, true) => self.zoom((-moved.y * 0.01).exp()),
                _ => self.orbit(moved),
            }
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
        let pointer = &ui.input(|input| input.pointer.clone());
        if response.clicked()
            && let Some(point) = pointer.interact_pos()
        {
            self.selected = self.pick(point);
        }
        if response.drag_started_by(PointerButton::Primary)
            && !ui.input(|input| input.modifiers.alt)
            && let Some(point) = pointer.press_origin()
            && let Tool::Change(change) = self.tool
        {
            let arrow = self.arrow_at(point);
            if arrow.is_none() {
                self.selected = self.pick(point);
            }
            self.start_transform(change, arrow, true);
        }
    }

    fn paint_selection(&self, ui: &Ui) {
        let painter = ui.painter_at(self.viewport.rect);
        let Some(corners) = self.selected_box() else {
            return;
        };
        for corner in 0..8 {
            for axis in 0..3 {
                let other = corner | 1 << axis;
                if other != corner
                    && let Some(line) = self.viewport.line(corners[corner], corners[other])
                {
                    painter.line_segment(line, Stroke::new(1.5, SELECTED));
                }
            }
        }
        if let Some(axis) = self.transform.as_ref().and_then(|t| t.axis)
            && let Some(object) = self.selected_object()
        {
            let far = Vec3::AXES[axis] * 1000.0;
            for side in [-far, far] {
                let end = object.position + side;
                if let Some(line) = self.viewport.line(object.position, end) {
                    painter.line_segment(line, Stroke::new(1.0, AXES[axis]));
                }
            }
        }
        let Tool::Change(change) = self.tool else {
            return;
        };
        if self.transform.is_some() {
            return;
        }
        let hovered = ui
            .input(|input| input.pointer.hover_pos())
            .and_then(|point| self.arrow_at(point));
        let Some((center, ends)) = self.arrows() else {
            return;
        };
        for (axis, end) in ends.into_iter().enumerate() {
            let Some([from, to]) = self.viewport.line(center, end) else {
                continue;
            };
            let color = if hovered == Some(axis) {
                Color32::WHITE
            } else {
                AXES[axis]
            };
            let stroke = Stroke::new(2.5, color);
            match change {
                Change::Move => painter.arrow(from, to - from, stroke),
                Change::Rotate => {
                    painter.line_segment([from, to], stroke);
                    painter.circle_stroke(to, 5.0, stroke);
                }
                Change::Scale => {
                    painter.line_segment([from, to], stroke);
                    let end = Rect::from_center_size(to, vec2(9.0, 9.0));
                    painter.rect_filled(end, 0.0, color);
                }
            }
        }
    }

    /// Small axes that show where the camera looks. A click looks along one of them.
    fn paint_axes(&mut self, ui: &mut Ui, rect: Rect) {
        let center = rect.right_top() + vec2(-52.0, 52.0);
        let mut axes: Vec<_> = axes_in_view(&self.camera).into_iter().enumerate().collect();
        // The one that points away is behind the others.
        axes.sort_by(|(_, a), (_, b)| a.z.total_cmp(&b.z));
        for (index, axis) in axes {
            let end = center + vec2(axis.x, -axis.y) * 32.0;
            let area = Rect::from_center_size(end, vec2(18.0, 18.0));
            let response = ui.interact(area, Id::unique(("axis", index)), Sense::click());
            if response.clicked() {
                self.commands.push(Command::LookFrom(Vec3::AXES[index]));
            }
            let painter = ui.painter_at(rect);
            painter.line_segment([center, end], Stroke::new(2.0, AXES[index]));
            painter.circle_filled(end, 9.0, AXES[index]);
            let name = ["X", "Y", "Z"][index];
            let font = FontId::proportional(12.0);
            painter.text(end, Align2::CENTER_CENTER, name, font, Color32::BLACK);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, rect: Rect) {
        let place = Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(72.0, 130.0));
        ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
            for (name, tool) in [
                ("Select", Tool::Select),
                ("Move", Tool::Change(Change::Move)),
                ("Rotate", Tool::Change(Change::Rotate)),
                ("Scale", Tool::Change(Change::Scale)),
            ] {
                let button = Button::new(name).selected(self.tool == tool);
                if ui.add(button.min_size(vec2(66.0, 26.0))).clicked() {
                    self.tool = tool;
                }
            }
        });
    }

    fn outliner(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Outliner").color(SOFT));
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if let Some(name) = self.example {
                ui.label(format!("{} (example)", capitalized(name)));
                ui.label(RichText::new("Written in code, so it can't be edited.").color(SOFT));
                return;
            }
            for index in 0..self.document.objects.len() {
                let object = &mut self.document.objects[index];
                ui.horizontal(|ui| {
                    let eye = if object.hidden { "Show" } else { "Hide" };
                    let width = ui.available_width() - 52.0;
                    let mut text = RichText::new(&object.name);
                    if object.hidden {
                        text = text.color(SOFT);
                    }
                    let row = Button::selectable(self.selected == Some(index), text)
                        .truncate()
                        .right_text("")
                        .min_size(vec2(width, 0.0));
                    if ui.add(row).clicked() {
                        self.selected = Some(index);
                    }
                    let eye = Button::new(RichText::new(eye).small().color(SOFT)).frame(false);
                    if ui.add(eye).clicked() {
                        object.hidden = !object.hidden;
                    }
                });
            }
        });
    }

    fn properties(&mut self, ui: &mut Ui, can_upscale: bool) {
        ui.horizontal(|ui| {
            for (name, tab) in [
                ("Object", Tab::Object),
                ("Material", Tab::Material),
                ("World", Tab::World),
                ("Render", Tab::Render),
            ] {
                ui.selectable_value(&mut self.tab, tab, name);
            }
        });
        ui.separator();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let editable = self.example.is_none();
            match self.tab {
                Tab::Render => self.render_tab(ui, can_upscale),
                _ if !editable => {
                    ui.label(RichText::new("An example can't be edited.").color(SOFT));
                }
                Tab::World => self.world_tab(ui),
                Tab::Object => self.object_tab(ui),
                Tab::Material => self.material_tab(ui),
            }
        });
    }

    fn object_tab(&mut self, ui: &mut Ui) {
        let Some(object) = self.selected.and_then(|i| self.document.objects.get_mut(i)) else {
            ui.label(RichText::new("Nothing is selected.").color(SOFT));
            return;
        };
        ui.add(TextEdit::singleline(&mut object.name).desired_width(f32::INFINITY));
        ui.add_space(4.0);
        Grid::new("object").num_columns(2).show(ui, |ui| {
            ui.label("Shape");
            ComboBox::from_id_salt("shape")
                .selected_text(object.shape.name())
                .show_ui(ui, |ui| {
                    for (name, shape) in SHAPES {
                        ui.selectable_value(&mut object.shape, shape, name);
                    }
                });
            ui.end_row();
            vector(ui, "Location", &mut object.position, 0.02, -1e5..=1e5, " m");
            vector(
                ui,
                "Rotation",
                &mut object.rotation,
                0.5,
                -3600.0..=3600.0,
                "°",
            );
            vector(ui, "Scale", &mut object.scale, 0.01, 0.001..=1e4, "");
            ui.label("Turning");
            let turning = DragValue::new(&mut object.turning).speed(0.5);
            ui.add(turning.range(-3600.0..=3600.0).suffix("° / s"));
            ui.end_row();
        });
    }

    fn material_tab(&mut self, ui: &mut Ui) {
        let Some(object) = self.selected.and_then(|i| self.document.objects.get_mut(i)) else {
            ui.label(RichText::new("Nothing is selected.").color(SOFT));
            return;
        };
        Grid::new("material").num_columns(2).show(ui, |ui| {
            color(ui, "Color", &mut object.color);
            if object.shape == Shape::Lamp {
                number(ui, "Power", &mut object.power, 0.0..=1000.0, true);
                number(ui, "Reach", &mut object.reach, 0.1..=200.0, true);
            } else {
                number(ui, "Roughness", &mut object.roughness, 0.03..=1.0, false);
                number(ui, "Glow", &mut object.glow, 0.0..=50.0, true);
                ui.label("Metallic");
                ui.checkbox(&mut object.metallic, "");
                ui.end_row();
            }
        });
    }

    fn world_tab(&mut self, ui: &mut Ui) {
        let world = &mut self.document.world;
        Grid::new("world").num_columns(2).show(ui, |ui| {
            number(ui, "Sun height", &mut world.sun_height, -10.0..=90.0, false);
            let direction = &mut world.sun_direction;
            number(ui, "Sun direction", direction, 0.0..=360.0, false);
            number(
                ui,
                "Sun strength",
                &mut world.sun_strength,
                0.0..=20.0,
                true,
            );
            color(ui, "Sun color", &mut world.sun_color);
            color(ui, "Sky above", &mut world.zenith);
            color(ui, "Sky at horizon", &mut world.horizon);
            number(ui, "Fog", &mut world.fog, 0.0..=0.5, true);
            number(ui, "Exposure", &mut world.exposure, 0.05..=10.0, true);
        });
    }

    /// The choice between the fast picture and the path-traced one.
    fn rendering(&mut self, ui: &mut Ui) {
        for (name, on) in [("Realtime", false), ("Path Traced", true)] {
            let button = Button::selectable(self.path_tracing == on, name);
            let response = ui
                .add_enabled(!on || self.can_path_trace, button)
                .on_disabled_hover_text(
                    "Path tracing needs a graphics card with ray queries and timers.",
                );
            if response.clicked() {
                self.path_tracing = on;
            }
        }
    }

    fn render_tab(&mut self, ui: &mut Ui, can_upscale: bool) {
        ui.label("Rendering");
        ui.horizontal_wrapped(|ui| self.rendering(ui));
        if self.path_tracing {
            let text = "Shows light that bounces. The picture starts out rough, and gets better \
                        while nothing moves. Of the choices below, only Sun, Lights and Sky change it.";
            ui.label(RichText::new(text).color(SOFT));
        }
        ui.add_space(6.0);
        ui.label("Preset");
        ui.horizontal_wrapped(|ui| presets(ui, &mut self.settings));
        ui.add_space(6.0);
        ui.label("Drawn at");
        if self.settings.has("upscaling") && !can_upscale {
            let text = "100%, because upscaling needs MetalFX, which this computer doesn't have.";
            ui.label(RichText::new(text).color(SOFT));
        } else {
            // Every new size needs new textures, so it changes when the slider is let go.
            let id = Id::unique("dragged scale");
            let dragged = ui.data(|data| data.get_temp::<u32>(id));
            let mut scale = dragged.unwrap_or(self.settings.scale);
            let slider = ui.add(Slider::new(&mut scale, SCALES).suffix("%"));
            if slider.dragged() {
                ui.data_mut(|data| data.insert_temp(id, scale));
            } else {
                ui.data_mut(|data| data.remove::<u32>(id));
                self.settings.scale = scale;
            }
        }
        ui.add_space(6.0);
        ui.label("Techniques");
        techniques(ui, &mut self.settings);
    }

    fn timeline(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.button("Rewind").clicked() {
                self.commands.push(Command::Rewind);
            }
            let play = if self.playing { "Pause" } else { "Play" };
            if ui
                .add(Button::new(play).min_size(vec2(56.0, 0.0)))
                .clicked()
            {
                self.commands.push(Command::TogglePlay);
            }
            let end = (self.time / 10.0).floor() * 10.0 + 10.0;
            ui.label(format!("{:.2} s", self.time));
            ui.spacing_mut().slider_width = (ui.available_width() - 60.0).max(60.0);
            let slider = Slider::new(&mut self.time, 0.0..=end).show_value(false);
            if ui.add(slider).dragged() {
                self.playing = false;
            }
            ui.label(format!("{end:.0} s"));
        });
    }

    fn status(&mut self, ui: &mut Ui) {
        let text = |text: &str| RichText::new(text.to_owned()).size(12.0).color(SOFT);
        ui.horizontal(|ui| {
            ui.label(text(if self.transform.is_some() {
                "Click or Enter: keep    Right click or Esc: put back    X Y Z: axis    Numbers: exact"
            } else if self.walking {
                "Esc: stop"
            } else if self.example.is_some() {
                "F5: play    Shift F: walk    Middle mouse: turn    Shift + middle: move the view"
            } else if self.selected.is_some() {
                "G R S: move, rotate, scale    Shift D: duplicate    X: delete    Middle mouse: turn"
            } else {
                "Click: select    Shift A: add    Middle mouse: turn    Shift + middle: move the view"
            }));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(text(env!("CARGO_PKG_VERSION")));
                let triangles = grouped(self.triangles);
                let objects = self.document.objects.len();
                ui.label(text(&match self.example {
                    Some(_) => format!("Triangles {triangles}  |"),
                    None => format!("Objects {objects}  |  Triangles {triangles}  |"),
                }));
            });
        });
    }

    /// The menu of Shift+A, where the mouse is.
    fn add_popup(&mut self, ctx: &egui::Context) {
        let Some(place) = self.add_menu else { return };
        let before = self.commands.len();
        let area = Area::new(Id::unique("add"))
            .fixed_pos(place)
            .constrain(true)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::menu(ui.style()).show(ui, |ui| {
                    ui.set_width(130.0);
                    ui.label(RichText::new("Add").color(SOFT));
                    ui.separator();
                    ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                        egui::containers::menu::menu_style(ui.style_mut());
                        self.shapes(ui);
                    });
                });
            });
        if self.commands.len() > before
            || area.response.clicked_elsewhere()
            || ctx.input(|input| input.key_pressed(Key::Escape))
        {
            self.add_menu = None;
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) -> Option<Request> {
        if self.show_shortcuts {
            let mut open = true;
            egui::Window::new("Keys and Mouse")
                .open(&mut open)
                .default_height(420.0)
                .vscroll(true)
                .show(ctx, |ui| {
                    Grid::new("controls").striped(true).show(ui, |ui| {
                        for (keys, what) in CONTROLS {
                            ui.label(RichText::new(*keys).strong());
                            ui.label(*what);
                            ui.end_row();
                        }
                    });
                });
            self.show_shortcuts = open;
        }
        if self.show_about {
            let modal = Modal::new(Id::unique("about")).show(ctx, |ui| {
                ui.heading("Maximus");
                ui.label(concat!("Version ", env!("CARGO_PKG_VERSION")));
                ui.label("A small 3D game engine in Rust.");
                ui.add_space(8.0);
                ui.button("Close").clicked()
            });
            self.show_about = !(modal.inner || modal.should_close());
        }
        if let Some(message) = self.message.clone() {
            let modal = Modal::new(Id::unique("message")).show(ctx, |ui| {
                ui.set_max_width(380.0);
                ui.label(message);
                ui.add_space(8.0);
                ui.button("OK").clicked()
            });
            if modal.inner || modal.should_close() {
                self.message = None;
            }
            return None;
        }
        self.waiting.as_ref()?;
        let modal = Modal::new(Id::unique("unsaved")).show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.label("Save the changes to this scene first?");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let save = ui.button("Save").clicked().then_some(Some(true));
                let discard = ui.button("Don't Save").clicked().then_some(Some(false));
                let cancel = ui.button("Cancel").clicked().then_some(None);
                save.or(discard).or(cancel)
            })
            .inner
        });
        match modal.inner {
            Some(Some(save)) => self.answer(save),
            Some(None) => {
                self.waiting = None;
                None
            }
            None => {
                if modal.should_close() {
                    self.waiting = None;
                }
                None
            }
        }
    }

    /// True while keys belong to a dialog or a menu.
    pub fn is_asking(&self) -> bool {
        self.waiting.is_some() || self.message.is_some() || self.show_about
    }
}

fn paint_scene(ui: &Ui, rect: Rect) {
    let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    ui.painter().image(VIEWPORT, rect, whole, Color32::WHITE);
}

/// Text over the scene, with a dark edge so that it can be read on any color.
fn label_at(ui: &Ui, place: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
    let font = FontId::proportional(size);
    let shadow = Color32::from_black_alpha(180);
    let painter = ui.painter();
    painter.text(place + vec2(1.0, 1.0), align, text, font.clone(), shadow);
    painter.text(place, align, text, font, color);
}

fn presets(ui: &mut Ui, settings: &mut Settings) {
    let current = settings.preset();
    for (name, _) in PRESETS {
        let button = Button::selectable(current == Some(*name), capitalized(name));
        if ui.add(button).clicked() {
            *settings = Settings::parse(name).expect("presets are known");
        }
    }
}

fn techniques(ui: &mut Ui, settings: &mut Settings) {
    for (index, (name, about)) in TECHNIQUES.iter().enumerate() {
        let title = match *name {
            "lod" | "gtao" => name.to_uppercase(),
            _ => capitalized(name),
        };
        let mut on = settings.has(name);
        if ui.checkbox(&mut on, title).on_hover_text(*about).changed() {
            settings.toggle(index);
        }
    }
}

fn vector(
    ui: &mut Ui,
    name: &str,
    value: &mut Vec3,
    speed: f32,
    range: std::ops::RangeInclusive<f32>,
    unit: &str,
) {
    for (index, axis) in ["X", "Y", "Z"].iter().enumerate() {
        let title = if index == 0 { name } else { "" };
        ui.horizontal(|ui| {
            ui.set_min_width(72.0);
            ui.label(title);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(*axis).color(AXES[index]));
            });
        });
        let field = DragValue::new(&mut value[index])
            .speed(speed)
            .range(range.clone())
            .max_decimals(3)
            .suffix(unit);
        ui.add_sized(vec2(130.0, 21.0), field);
        ui.end_row();
    }
}

fn number(
    ui: &mut Ui,
    name: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    logarithmic: bool,
) {
    ui.label(name);
    ui.spacing_mut().slider_width = 90.0;
    ui.add(
        Slider::new(value, range)
            .logarithmic(logarithmic)
            .smallest_positive(0.001)
            .max_decimals(3),
    );
    ui.end_row();
}

fn color(ui: &mut Ui, name: &str, value: &mut [f32; 3]) {
    ui.label(name);
    ui.color_edit_button_rgb(value);
    ui.end_row();
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// A number with commas, such as 1,234,567.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let groups = digits.as_bytes().rchunks(3).rev();
    let groups: Vec<_> = groups.map(String::from_utf8_lossy).collect();
    groups.join(",")
}
