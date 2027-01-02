//! What the editor shows for cameras: menus, the piloted view, previews, and their part of the
//! inspector.

use egui::{
    Align, Align2, Color32, Id, Layout, Popup, PopupCloseBehavior, Rect, Response, SetOpenCommand,
    Stroke, StrokeKind, Ui, pos2, vec2,
};

use crate::{
    cameras::{F_STOPS, FILMBACKS, LENSES},
    document::{Object, Shape},
    editor::{Command, Editor, Mode, Play, View},
    editor_ui::{COMMAND, SHIFT, label_at},
    icons,
    walk::{
        FASTEST, LEAST_SCROLLING, MOST_SCROLLING, SCROLLING, SLOWEST, SPEEDS, USUAL_SCROLLING,
        USUAL_SPEED, scrolling_text, speed_text,
    },
    widgets::*,
    window_target::preview,
};

/// The lenses that have a button.
const USUAL_LENSES: [f32; 5] = [18.0, 24.0, 35.0, 50.0, 85.0];
/// Around a picture in the viewport.
const OUTSIDE: Color32 = Color32::from_black_alpha(120);

fn pilot_keys() -> String {
    format!("{SHIFT}{COMMAND}P")
}

/// The height of the line with the name above the picture of a camera.
pub const PREVIEW_TITLE: f32 = 24.0;

/// How many times as bright as white lamps and the sun can get on the screen. Some screens promise more
/// than they can show.
pub const HDR_LIMITS: [Option<f32>; 6] =
    [None, Some(1.5), Some(2.0), Some(3.0), Some(4.0), Some(6.0)];

pub fn hdr_limit_text(limit: Option<f32>) -> String {
    limit.map_or("Automatic".into(), |limit| format!("Up to {limit}x White"))
}

impl Editor {
    /// The menu of the viewport, which is about what it looks through.
    pub fn camera_menu(&mut self, ui: &mut Ui) {
        menu_title(ui, "View");
        self.views(ui);
        menu_title(ui, "Movement");
        self.movement(ui);
        menu_title(ui, "Create");
        let editable = self.can_edit();
        let create = Command::Add(Shape::Camera, None);
        self.item(ui, "Create Camera Here", "", editable, create);
        let cameras = self.cameras().take(20);
        let cameras: Vec<_> = cameras
            .map(|(index, camera)| (index, camera.name.clone()))
            .collect();
        if editable && !cameras.is_empty() {
            menu_title(ui, "Cameras in this scene");
            for (index, name) in cameras {
                let piloted = self.piloted() == Some(index);
                if menu_item(ui, &name, "", piloted, true) {
                    self.commands.push(Command::Pilot(Some(index)));
                }
            }
        }
        menu_title(ui, "Options");
        if menu_item(
            ui,
            "Preview Selected Cameras",
            "",
            self.preview_cameras,
            true,
        ) {
            self.commands.push(Command::PreviewCameras);
        }
        let previews = self.is_previewing_characters();
        let can = self.play == Play::Stopped;
        if menu_item(ui, "Preview Characters", "", previews, can) {
            self.commands.push(Command::PreviewCharacters);
        }
        if menu_item(ui, "Frame Rate", "", self.show_frame_rate, true) {
            self.show_frame_rate = !self.show_frame_rate;
        }
        if menu_item(ui, "VSync", "", self.vsync, true) {
            self.vsync = !self.vsync;
        }
        self.hdr_item(ui);
        self.camera_speeds(ui);
        let open = self.pictures.asks_size;
        if menu_item(ui, "High Resolution Screenshot…", "", open, true) {
            self.commands.push(Command::ShowScreenshot);
        }
    }

    /// In several menus.
    pub fn hdr_item(&mut self, ui: &mut Ui) {
        let makes_up = self.most_frames > 1 && self.settings.frames > 1;
        let hint = match self.can_hdr {
            false => "Not on this screen",
            true if makes_up && self.mode() == Mode::Realtime => "Not with Frame Generation",
            true => "",
        };
        if menu_item(ui, "HDR", hint, self.hdr && self.can_hdr, self.can_hdr) {
            self.hdr = !self.hdr;
        }
        if self.hdr && self.can_hdr {
            sub_menu(ui, "HDR Highlights", |ui| {
                for limit in HDR_LIMITS {
                    if menu_item(
                        ui,
                        &hdr_limit_text(limit),
                        "",
                        self.hdr_limit == limit,
                        true,
                    ) {
                        self.hdr_limit = limit;
                    }
                }
            });
        }
    }

    /// How fast W A S D and scrolling move the view, in several menus.
    pub fn camera_speeds(&mut self, ui: &mut Ui) {
        let now = self.walk.speed;
        sub_menu(ui, "Camera Speed", |ui| {
            let now = speed_text(now);
            if !SPEEDS.iter().any(|&speed| speed_text(speed) == now) {
                menu_item(ui, &now, "", true, true);
            }
            for speed in SPEEDS {
                if menu_item(ui, &speed_text(speed), "", now == speed_text(speed), true) {
                    self.walk.set_speed(speed);
                }
            }
        });
        let now = self.walk.scrolling;
        sub_menu(ui, "Scroll Speed", |ui| {
            if !SCROLLING.contains(&now) {
                menu_item(ui, &scrolling_text(now), "", true, true);
            }
            for speed in SCROLLING {
                if menu_item(ui, &scrolling_text(speed), "", now == speed, true) {
                    self.walk.set_scrolling(speed);
                }
            }
        });
    }

    /// Always the same, so that what is open below the button stays where it is.
    pub fn speed_button_width(&self, ui: &Ui) -> f32 {
        drop_button_width(ui, &speed_text(FASTEST)) + 20.0
    }

    /// The button above the viewport with the speed of the camera. Returns if its bars are open.
    pub fn speed_button(&mut self, ui: &mut Ui) -> bool {
        let width = self.speed_button_width(ui);
        let text = speed_text(self.walk.speed);
        let button = drop_button_with(ui, Some(icons::CAMERA), &text, width);
        let open = Popup::menu(&button)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(270.0);
                let walk = &mut self.walk;
                let changed = walk.speed != USUAL_SPEED;
                let reset = wide_property(ui, "Camera Speed", 90.0, changed, |ui| {
                    let (limits, usual) = (SLOWEST..=FASTEST, Some(USUAL_SPEED));
                    value_bar(ui, &mut walk.speed, limits, true, " m/s", usual)
                        .on_hover_text(format!("How fast W A S D move the view. {BAR_HINT}"));
                });
                if reset {
                    walk.speed = USUAL_SPEED;
                }
                let changed = walk.scrolling != USUAL_SCROLLING;
                let reset = wide_property(ui, "Scroll Speed", 90.0, changed, |ui| {
                    let (limits, usual) = (LEAST_SCROLLING..=MOST_SCROLLING, USUAL_SCROLLING);
                    value_bar(ui, &mut walk.scrolling, limits, true, "×", Some(usual))
                        .on_hover_text(format!(
                            "How much the mouse wheel, two fingers and pinching move the view. {BAR_HINT}"
                        ));
                });
                if reset {
                    walk.scrolling = USUAL_SCROLLING;
                }
            });
        button.on_hover_text("How fast the camera moves and scrolls");
        open.is_some()
    }

    /// Going to a camera and back, in several menus.
    pub fn movement(&mut self, ui: &mut Ui) {
        let camera = self.selected_camera().filter(|_| self.can_edit());
        let name = camera.map(|index| self.document.objects[index].name.clone());
        let name = format!("Pilot {}", name.as_deref().unwrap_or("Selected Camera"));
        let piloted = self.piloted();
        let keys = pilot_keys();
        let can_start = camera.is_some() && camera != piloted;
        self.item(ui, &name, &keys, can_start, Command::Pilot(camera));
        let stops = piloted.is_some();
        let keys = if stops { &keys } else { "" };
        self.item(ui, "Stop Piloting", keys, stops, Command::Pilot(None));
        if menu_item(ui, "Exact Camera View", "", !self.pilot.is_wide, stops) {
            self.commands.push(Command::ExactView);
        }
        self.placing(ui);
    }

    fn placing(&mut self, ui: &mut Ui) {
        let selected = self.selected.last().filter(|_| self.can_edit());
        let other = selected.is_some_and(|index| self.piloted() != Some(*index));
        self.item(
            ui,
            "Move Camera to Object",
            "",
            other,
            Command::CameraToObject,
        );
        self.item(
            ui,
            "Move Object to Camera",
            "",
            other,
            Command::ObjectToCamera,
        );
    }

    /// What can be done with the selected object. A right click shows it.
    pub fn object_menu(&mut self, ui: &mut Ui, editable: bool) {
        if let Some(index) = self.selected_camera().filter(|_| editable) {
            let keys = pilot_keys();
            if self.piloted() == Some(index) {
                self.item(ui, "Stop Piloting", &keys, true, Command::Pilot(None));
            } else {
                let name = format!("Pilot {}", self.document.objects[index].name);
                self.item(ui, &name, &keys, true, Command::Pilot(Some(index)));
            }
            self.placing(ui);
            self.item(ui, "Render…", "", true, Command::ShowQueue(Some(index)));
            menu_line(ui);
        }
        self.item(ui, "Focus on Selected", "F", true, Command::Focus);
        menu_line(ui);
        self.item(ui, "Rename", "F2", editable, Command::Rename);
        let keys = format!("{COMMAND}D");
        self.item(ui, "Duplicate", &keys, editable, Command::Duplicate);
        self.item(ui, "Hide or Show", "H", editable, Command::HideSelected);
        menu_line(ui);
        self.object_folder_menu(ui, editable);
        menu_line(ui);
        self.reuse_menu(ui, editable);
        menu_line(ui);
        self.item(ui, "Delete", "Delete", editable, Command::Delete);
    }

    /// A quick right click in the viewport opens a menu. Holding the button flies.
    pub fn viewport_menu(&mut self, ui: &Ui, response: &Response) {
        let mut opens = None;
        let is_free = self.play == Play::Stopped && self.editing.is_none();
        if response.secondary_clicked() && !self.flew && is_free {
            opens = Some(SetOpenCommand::Bool(true));
            let point = ui.input(|input| input.pointer.latest_pos());
            let found = point.and_then(|point| self.pick(point));
            match found {
                Some(index) if self.selected.contains(&index) => {
                    // The menu is for everything that is selected.
                    self.commands.push(Command::AddSelected(vec![index]));
                }
                found => {
                    let found = found.or(self.piloted());
                    self.commands.push(Command::Select(found));
                }
            }
        }
        // A click elsewhere closes it.
        let opens = opens.or(response.clicked().then_some(SetOpenCommand::Bool(false)));
        Popup::menu(response)
            .open_memory(opens)
            .at_pointer_fixed()
            .show(|ui| {
                tall_menu(ui, |ui| match self.selected_object() {
                    Some(_) => self.object_menu(ui, self.can_edit()),
                    None => self.camera_menu(ui),
                })
            });
    }

    /// What is around the picture of the piloted camera.
    pub fn paint_pilot(&self, ui: &Ui) {
        let rect = self.viewport.rect;
        let (Some(frame), Some(camera)) = (
            self.picture_frame(),
            self.piloted().and_then(|index| self.camera_at(index)),
        ) else {
            return;
        };
        let painter = ui.painter_at(rect);
        for part in [
            rect.with_max_y(frame.top()),
            rect.with_min_y(frame.bottom()),
            Rect::from_min_max(pos2(rect.left(), frame.top()), frame.left_bottom()),
            Rect::from_min_max(frame.right_top(), pos2(rect.right(), frame.bottom())),
        ] {
            painter.rect_filled(part, 0.0, OUTSIDE);
        }
        if self.pilot.thirds {
            let line = Stroke::new(1.0, Color32::from_white_alpha(90));
            for part in [1.0 / 3.0, 2.0 / 3.0] {
                let at = frame.lerp_inside(vec2(part, part));
                painter.vline(at.x, frame.y_range(), line);
                painter.hline(frame.x_range(), at.y, line);
            }
        }
        let stroke = Stroke::new(2.0, OUTLINE);
        painter.rect_stroke(frame, 0.0, stroke, StrokeKind::Outside);
        let lens = short_number(camera.focal_length.into());
        let text = format!("{}, {lens} mm", camera.filmback.name());
        let place = pos2(
            frame.right(),
            (frame.bottom() + 6.0).min(rect.bottom() - 18.0),
        );
        painter.text(place, Align2::RIGHT_TOP, text, font(SMALL), TEXT);
    }

    /// Tells what is piloted, with buttons to stop and to change how it is shown.
    pub fn pilot_bar(&mut self, ui: &mut Ui) {
        let Some(camera) = self.piloted().and_then(|index| self.camera_at(index)) else {
            return;
        };
        let exact = !self.pilot.is_wide;
        let text = format!("Pilot active: {}", camera.name);
        let galley = ui
            .painter()
            .layout_no_wrap(text.clone(), bold(13.0), BRIGHT);
        let buttons = if exact { 3.0 } else { 2.0 } * 29.0;
        let room = self.viewport.rect.width() - 100.0;
        let width = (galley.size().x + 22.0 + buttons).min(room.max(140.0));
        let start = self.viewport.rect.min + vec2(8.0, 8.0);
        let rect = Rect::from_min_size(start, vec2(width, 30.0));
        let fill = FIELD.gamma_multiply(0.93);
        let line = Stroke::new(1.0, LINE);
        ui.painter().rect(rect, 4.0, fill, line, StrokeKind::Inside);
        // Clicks between the buttons don't reach the scene.
        ui.interact(rect, Id::unique("pilot bar"), egui::Sense::click_and_drag());
        let place = rect
            .with_max_x(rect.right() - buttons - 4.0)
            .with_min_x(rect.left() + 10.0);
        text_in(ui, place, Align::Min, &text, bold(13.0), BRIGHT);
        let place = rect
            .with_min_x(rect.right() - buttons - 1.0)
            .shrink2(vec2(0.0, 3.0));
        inside(ui, place, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let look = |on| if on { Look::Selected } else { Look::Plain };
                let stop = format!("Stop Piloting  {}", pilot_keys());
                let mut button = |icon, hint: &str, look, command| {
                    if icon_button(ui, icon, hint, look, true).clicked() {
                        self.commands.push(command);
                    }
                };
                button(icons::LEAVE, &stop, Look::Plain, Command::Pilot(None));
                let hint = "Exact Camera View: show what will be in the picture";
                button(icons::FRAME, hint, look(exact), Command::ExactView);
                if exact {
                    let on = look(self.pilot.thirds);
                    button(icons::THIRDS, "Thirds", on, Command::Thirds);
                }
            });
        });
    }

    /// The pictures of the selected and the pinned cameras.
    pub fn show_previews(&mut self, ui: &mut Ui) {
        self.previews = self.preview_places();
        for (index, place) in self.previews.clone().into_iter().enumerate() {
            let (camera, picture) = place;
            let whole = picture.with_min_y(picture.top() - PREVIEW_TITLE);
            let id = Id::unique(("preview", camera));
            let response = ui.interact(whole, id, egui::Sense::click());
            let painter = ui.painter();
            painter.rect_filled(whole, 3.0, STRIP);
            painter.image(preview(index), picture, WHOLE, Color32::WHITE);
            let line = Stroke::new(1.0, EDGE);
            painter.rect_stroke(whole, 3.0, line, StrokeKind::Outside);
            let title = whole.with_max_y(picture.top());
            let icon =
                Rect::from_center_size(title.left_center() + vec2(14.0, 0.0), vec2(14.0, 14.0));
            icons::CAMERA.paint(painter, icon, TEXT);
            let name = &self.document.objects[camera].name;
            let place = title
                .with_min_x(title.left() + 27.0)
                .with_max_x(title.right() - 6.0);
            text_in(ui, place, Align::Min, name, font(SMALL), BRIGHT);
            if response.double_clicked() {
                self.commands.push(Command::Pilot(Some(camera)));
            } else if response.clicked() {
                self.commands.push(Command::Select(Some(camera)));
            }
            response.on_hover_text("Click to select, double click to pilot");
            let pinned = self.pinned.contains(&camera);
            let corner =
                Rect::from_min_size(picture.left_bottom() + vec2(4.0, -28.0), vec2(27.0, 24.0));
            ui.painter()
                .rect_filled(corner, 3.0, FIELD.gamma_multiply(0.8));
            inside(ui, corner, |ui| {
                let (look, hint) = match pinned {
                    true => (Look::Selected, "Unpin"),
                    false => (
                        Look::Plain,
                        "Pin: keep this picture when something else is selected",
                    ),
                };
                if icon_button(ui, icons::PIN, hint, look, true).clicked() {
                    self.commands.push(Command::Pin(camera));
                }
            });
        }
    }

    /// What the bottom of the viewport says about piloting.
    pub fn pilot_note(&self) -> Option<&'static str> {
        let text = "Drag, use W A S D, or hold the right mouse button and fly. The camera follows.";
        self.piloted().map(|_| text)
    }

    /// The part of the inspector with a camera's lens.
    pub fn camera_section(&mut self, ui: &mut Ui, index: usize, camera: &mut Object) {
        const NAMES: f32 = 128.0;
        section(ui, "Camera", |ui| {
            let usual = Object::new(Shape::Camera);
            let reset = wide_property(ui, "Picture", NAMES, camera.panorama, |ui| {
                let chosen = Some(usize::from(camera.panorama));
                if let Some(clicked) = choices(ui, &["Frame", "360°"], chosen) {
                    camera.panorama = clicked == 1;
                }
            });
            if reset {
                camera.panorama = false;
            }
            if camera.panorama {
                ui.label(soft(
                    "The Render Queue saves everything around the camera, to look around in on the web, \
                     on a phone or with a headset. It is always path traced. The horizon is in its \
                     middle, in the direction where the camera looks.",
                ));
                return self.camera_buttons(ui, index);
            }
            let changed = camera.filmback != usual.filmback;
            let reset = wide_property(ui, "Filmback", NAMES, changed, |ui| {
                let button = drop_button(ui, camera.filmback.name());
                Popup::menu(&button).show(|ui| {
                    for (filmback, name, [width, height]) in FILMBACKS {
                        let size = format!("{width} x {height}");
                        if menu_item(ui, name, &size, camera.filmback == filmback, true) {
                            camera.filmback = filmback;
                        }
                    }
                });
                button.on_hover_text("The size of the sensor. It sets the shape of the picture.");
            });
            if reset {
                camera.filmback = usual.filmback;
            }
            let [width, height] = camera.filmback.size();
            wide_property(ui, "Sensor", NAMES, false, |ui| {
                ui.label(soft(format!("{width} x {height} mm")));
            });
            let changed = camera.focal_length != usual.focal_length;
            let lens = &mut camera.focal_length;
            let reset = wide_property(ui, "Current Focal Length", NAMES, changed, |ui| {
                value_bar(ui, lens, LENSES, true, " mm", Some(usual.focal_length))
                    .on_hover_text("Small numbers are wide, large numbers zoom in.");
            });
            if reset {
                *lens = usual.focal_length;
            }
            wide_property(ui, "", NAMES, false, |ui| {
                let names = USUAL_LENSES.map(|lens| lens.to_string());
                let names = names.each_ref().map(String::as_str);
                let chosen = USUAL_LENSES.iter().position(|known| known == lens);
                if let Some(clicked) = tight_choices(ui, &names, chosen) {
                    *lens = USUAL_LENSES[clicked];
                }
            });
            wide_property(ui, "Field of View", NAMES, false, |ui| {
                let text = format!("{:.1}°, calculated", camera.field_of_view());
                let about = "From left to right. It follows from the sensor and the focal length.";
                ui.label(soft(text)).on_hover_text(about);
            });
            let changed = camera.straight;
            let reset = wide_property(ui, "Straight Verticals", NAMES, changed, |ui| {
                check(ui, &mut camera.straight, "").on_hover_text(
                    "Keeps the edges of buildings upright when the camera looks up or down, as in \
                     architectural photos. Up to 45°.",
                );
            });
            if reset {
                camera.straight = false;
            }
            let changed = camera.f_stop != usual.f_stop;
            let reset = wide_property(ui, "Aperture", NAMES, changed, |ui| {
                value_bar(
                    ui,
                    &mut camera.f_stop,
                    F_STOPS,
                    true,
                    "",
                    Some(usual.f_stop),
                )
                .on_hover_text(
                    "The f-stop. Small numbers blur more of what is out of focus. Needs Depth of \
                     field in the Render tab.",
                );
            });
            if reset {
                camera.f_stop = usual.f_stop;
            }
            let changed = camera.focus != usual.focus;
            let reset = wide_property(ui, "Focus Distance", NAMES, changed, |ui| {
                value_bar(
                    ui,
                    &mut camera.focus,
                    0.0..=100.0,
                    true,
                    " m",
                    Some(usual.focus),
                )
                .on_hover_text(
                    "How far away the picture is sharp. 0 is as far as what is in its middle.",
                );
            });
            if reset {
                camera.focus = usual.focus;
            }
            self.camera_buttons(ui, index);
        });
    }

    fn camera_buttons(&mut self, ui: &mut Ui, index: usize) {
        ui.add_space(4.0);
        let width = (ui.available_width() - 20.0 - 6.0) / 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let piloted = self.piloted() == Some(index);
            let (icon, name) = match piloted {
                true => (icons::LEAVE, "Stop Piloting"),
                false => (icons::PILOT, "Pilot"),
            };
            let pilot = wide_button(ui, icon, name, false, width);
            if pilot.on_hover_text(pilot_keys()).clicked() {
                let command = Command::Pilot((!piloted).then_some(index));
                self.commands.push(command);
            }
            let render = wide_button(ui, icons::PICTURE, "Render…", false, width);
            let about = "Opens the Render Queue with only this camera ticked";
            if render.on_hover_text(about).clicked() {
                self.commands.push(Command::ShowQueue(Some(index)));
            }
        });
    }

    fn view_button_text(&self) -> String {
        let name = match self.piloted() {
            Some(index) => &self.document.objects[index].name,
            None => self.view.name(),
        };
        shortened(name, 24)
    }

    pub fn view_button_width(&self, ui: &Ui) -> f32 {
        drop_button_width(ui, &self.view_button_text())
    }

    /// The button above the viewport that opens its menu.
    pub fn view_button(&mut self, ui: &mut Ui) {
        let button = drop_button(ui, &self.view_button_text());
        Popup::menu(&button).show(|ui| tall_menu(ui, |ui| self.camera_menu(ui)));
        button.on_hover_text("Views and cameras");
    }

    /// The directions to look from, in menus.
    pub fn views(&mut self, ui: &mut Ui) {
        let free = self.piloted().is_none();
        for view in View::ALL {
            if menu_item(ui, view.name(), "", free && self.view == view, true) {
                self.commands.push(Command::Look(view));
            }
        }
    }
}

/// Marks something that is planned.
pub fn later(ui: &mut Ui) {
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        ui.label(soft("Later"));
    });
}

/// With an ellipsis instead of what is too much.
fn shortened(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.into();
    }
    let start: String = text.chars().take(most - 1).collect();
    format!("{}…", start.trim_end())
}

/// Says over the viewport that something is going on.
pub fn note_at(ui: &Ui, rect: Rect, text: &str) {
    let place = rect.left_bottom() + vec2(8.0, -8.0);
    label_at(ui, place, Align2::LEFT_BOTTOM, text);
}
