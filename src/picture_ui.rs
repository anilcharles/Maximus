//! The windows for saving pictures: a screenshot of the viewport, and the render queue.

use std::{
    path::{Path, PathBuf},
    process::{Command as Program, Stdio},
    thread,
    time::Duration,
};

use egui::{
    Align, Area, Color32, DragValue, Frame, Id, Layout, Margin, Modal, Order, Popup, Rect,
    ScrollArea, Sense, Stroke, TextEdit, TextureId, TextureOptions, Ui, Vec2, pos2, vec2,
};

use crate::{
    camera_ui::later,
    document::Shape,
    editor::{Command, Editor, Level},
    editor_ui::grouped,
    editor_windows::short,
    icons,
    pictures::{MOST_TIMES, Screen, Shot, WIDTHS, free_file},
    widgets::*,
    window_target::{MOST_PIXELS, STILL, preview},
};

const USUAL_WIDTHS: [(&str, u32); 4] =
    [("HD", 1280), ("Full HD", 1920), ("QHD", 2560), ("4K", 3840)];
const SAMPLES: [u32; 4] = [64, 256, 1024, 4096];
/// How long a new screenshot is shown.
const SHOWN: Duration = Duration::from_secs(9);
/// The room for names in the render queue.
const NAMES: f32 = 122.0;

impl Editor {
    /// Asks how large a screenshot should be. The scene can still be changed meanwhile.
    pub fn screenshot_window(&mut self, ui: &mut Ui, viewport: Rect) {
        if !self.pictures.asks_size {
            return;
        }
        let size = vec2(300.0, 184.0);
        let start = pos2(viewport.right() - size.x - 92.0, viewport.top() + 10.0);
        let rect = Rect::from_min_size(start.max(viewport.min + vec2(8.0, 44.0)), size);
        let edge = Stroke::new(1.0, EDGE);
        ui.painter()
            .rect(rect, 5.0, PANEL, edge, egui::StrokeKind::Outside);
        // Clicks between the controls don't reach the scene.
        ui.interact(rect, Id::unique("screenshot"), Sense::click_and_drag());
        let title = rect.with_max_y(rect.top() + 28.0);
        ui.painter().rect_filled(title, 5.0, STRIP);
        let name = title.shrink2(vec2(10.0, 0.0));
        let text = "High Resolution Screenshot";
        text_in(ui, name, Align::Min, text, bold(13.0), BRIGHT);
        let corner = Rect::from_min_size(title.right_top() - vec2(30.0, -2.0), vec2(27.0, 24.0));
        let close = |ui: &mut Ui| icon_button(ui, icons::CLOSE, "Close", Look::Plain, true);
        if inside(ui, corner, close).clicked() {
            self.pictures.asks_size = false;
        }
        inside(ui, rect.with_min_y(title.bottom()).shrink(10.0), |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            property(ui, "Multiplier", false, |ui| {
                let mut times = self.pictures.output.times as f32;
                slider(ui, &mut times, 1.0..=MOST_TIMES as f32, false, "");
                self.pictures.output.times = (times.round() as u32).clamp(1, MOST_TIMES);
            });
            let times = self.pictures.output.times;
            let (size, _) = self.screenshot_frame(times);
            let fits = u64::from(size.x) * u64::from(size.y) <= MOST_PIXELS
                && size.max_element() <= self.pictures.largest;
            property(ui, "Size", false, |ui| {
                let note = if fits { "" } else { ", too large" };
                let text = format!("{} x {} pixels{note}", size.x, size.y);
                ui.label(soft(text))
                    .on_hover_text("The size of the viewport, multiplied");
            });
            property(ui, "Name", false, |ui| {
                check(ui, &mut self.pictures.output.dated, "Date and time");
            });
            property(ui, "Region", false, |ui| {
                ui.label(soft("Specify Region"));
                ui.add_space(6.0);
                later(ui);
            });
            let width = ui.available_width();
            if main_button(ui, "Capture", width, fits && !self.pictures.is_drawing()) {
                self.commands.push(Command::Screenshot(times));
            }
        });
    }

    /// Shows the last screenshot for a while. A click opens its folder.
    pub fn saved_screenshot(&mut self, ctx: &egui::Context) {
        let Some((shot, since)) = &mut self.pictures.screenshot else {
            return;
        };
        if since.elapsed() > SHOWN {
            self.pictures.screenshot = None;
            return;
        }
        let texture = texture(ctx, shot);
        let screen = ctx.content_rect();
        let size = vec2(330.0, 74.0);
        let place = screen.right_bottom() - size - vec2(14.0, 38.0);
        let area = Area::new(Id::unique("saved screenshot"))
            .order(Order::Foreground)
            .fixed_pos(place);
        let clicked = area.show(ctx, |ui| {
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            let edge = if response.hovered() { SOFT } else { EDGE };
            let edge = Stroke::new(1.0, edge);
            ui.painter()
                .rect(rect, 5.0, MENU, edge, egui::StrokeKind::Inside);
            let picture = rect.shrink(8.0).with_max_x(rect.left() + 104.0);
            paint_picture(ui, texture, shot.size.as_vec2().into(), picture);
            let text = rect
                .with_min_x(picture.right() + 10.0)
                .shrink2(vec2(6.0, 9.0));
            let line = |number: f32| {
                let top = text.top() + number * 19.0;
                text.with_min_y(top).with_max_y(top + 18.0)
            };
            let name = shot.path.file_name().unwrap_or_default().to_string_lossy();
            text_in(
                ui,
                line(0.0),
                Align::Min,
                "Screenshot saved",
                bold(13.0),
                BRIGHT,
            );
            text_in(ui, line(1.0), Align::Min, &name, font(SMALL), TEXT);
            let size = format!(
                "{} x {}. Click to open its folder.",
                shot.size.x, shot.size.y
            );
            text_in(ui, line(2.0), Align::Min, &size, font(SMALL), SOFT);
            response.clicked()
        });
        if clicked.inner {
            let path = shot.path.clone();
            self.pictures.screenshot = None;
            self.show_in_folder(&path);
        }
    }

    /// The render queue, or what it is doing, or what it made.
    pub fn queue_window(&mut self, ctx: &egui::Context) {
        let Some(screen) = self.pictures.screen else {
            return;
        };
        // The viewport is hidden behind it.
        self.previews.clear();
        let window = ctx.content_rect().size();
        let size = vec2(900.0, 580.0).min(window - vec2(48.0, 48.0));
        let frame = Frame::new()
            .fill(PANEL)
            .stroke(Stroke::new(1.0, EDGE))
            .corner_radius(5);
        let modal = Modal::new(Id::unique("render queue"))
            .backdrop_color(Color32::from_black_alpha(150))
            .frame(frame)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let title = rect.with_max_y(rect.top() + 30.0);
                let foot = rect.with_min_y(rect.bottom() - 46.0);
                let main = rect.with_min_y(title.bottom()).with_max_y(foot.top());
                ui.painter().rect_filled(title, 5.0, STRIP);
                ui.painter().rect_filled(foot, 5.0, STRIP);
                let line = Stroke::new(1.0, LINE);
                ui.painter().hline(foot.x_range(), foot.top(), line);
                let name = match (screen, self.pictures.shots.get(self.pictures.shown)) {
                    (Screen::Rendering, _) => "Rendering".into(),
                    (Screen::Finished, Some(shot)) => {
                        let name = shot.path.file_name().unwrap_or_default();
                        name.to_string_lossy().into_owned()
                    }
                    _ => "Render Queue".into(),
                };
                let place = title
                    .shrink2(vec2(12.0, 0.0))
                    .with_max_x(title.right() - 40.0);
                text_in(ui, place, Align::Min, &name, bold(13.0), BRIGHT);
                let mut close = false;
                if screen != Screen::Rendering {
                    let corner =
                        Rect::from_min_size(title.right_top() - vec2(31.0, -3.0), vec2(27.0, 24.0));
                    close = inside(ui, corner, |ui| {
                        icon_button(ui, icons::CLOSE, "Close  Esc", Look::Plain, true).clicked()
                    });
                }
                let foot = foot.shrink2(vec2(12.0, 9.0));
                close
                    | match screen {
                        Screen::Queue => self.queue(ui, main, foot),
                        Screen::Rendering => self.rendering(ui, main, foot),
                        Screen::Finished => self.finished(ui, main, foot),
                    }
            });
        // A click next to the window must not stop what may have taken long already.
        let escaped = ctx.input(|input| input.key_pressed(egui::Key::Escape));
        let leaves = modal.should_close() && self.alert.is_none() && !Popup::is_any_open(ctx);
        if screen == Screen::Rendering {
            if escaped && self.alert.is_none() {
                self.commands.push(Command::StopRendering);
            }
        } else if modal.inner || leaves {
            self.pictures.screen = None;
        }
    }

    /// Returns true if the window should close, like the next two.
    fn queue(&mut self, ui: &mut Ui, rect: Rect, foot: Rect) -> bool {
        let left = rect.with_max_x(rect.left() + (rect.width() * 0.44).round());
        let right = rect.with_min_x(left.right() + 1.0);
        ui.painter().rect_filled(left, 0.0, STRIP);
        let line = Stroke::new(1.0, LINE);
        ui.painter().vline(left.right(), left.y_range(), line);
        let picture = left.with_min_y(left.bottom() - (left.height() * 0.45).round());
        self.job_list(ui, left.with_max_y(picture.top()));
        self.job_picture(ui, picture);
        inside(ui, right, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                self.output_settings(ui);
            });
        });

        let jobs = self.pictures.jobs.iter();
        let ticked: Vec<_> = jobs
            .filter(|job| job.ticked)
            .map(|job| job.camera)
            .collect();
        let text = format!(
            "{} of {} ticked. The settings are for all of them.",
            ticked.len(),
            self.pictures.jobs.len()
        );
        inside(ui, foot, |ui| {
            ui.spacing_mut().button_padding = vec2(12.0, 5.0);
            ui.horizontal_centered(|ui| {
                ui.label(soft(text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if main_button(ui, "Render (Local)", 130.0, !ticked.is_empty()) {
                        self.commands.push(Command::Render(ticked));
                    }
                    ui.button("Close").clicked()
                })
                .inner
            })
            .inner
        })
    }

    fn job_list(&mut self, ui: &mut Ui, rect: Rect) {
        let top = rect.with_max_y(rect.top() + 36.0);
        let cameras: Vec<_> = self.cameras().map(|(index, _)| index).collect();
        let known = |index: &usize| self.pictures.jobs.iter().any(|job| job.camera == *index);
        let missing: Vec<_> = cameras
            .iter()
            .copied()
            .filter(|index| !known(index))
            .collect();
        let selected = self.selected.iter().copied();
        let selected: Vec<_> = selected.filter(|index| missing.contains(index)).collect();
        let mut added = Vec::new();
        inside(ui, top.shrink2(vec2(8.0, 6.0)), |ui| {
            ui.horizontal_centered(|ui| {
                for (name, cameras) in [("Add All Cameras", missing), ("Add Selected", selected)] {
                    let button = ui.add_enabled(!cameras.is_empty(), egui::Button::new(name));
                    if button.clicked() {
                        added = cameras;
                    }
                }
            });
        });
        for camera in added {
            let job = crate::pictures::Job {
                camera,
                ticked: true,
            };
            self.pictures.jobs.push(job);
            self.pictures.chosen = Some(camera);
        }
        let mut removed = None;
        inside(ui, rect.with_min_y(top.bottom()), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if self.pictures.jobs.is_empty() {
                let text = match cameras.is_empty() {
                    true => "There is no camera in this scene yet.",
                    false => "The queue is empty.",
                };
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.label(soft(text));
                });
                return;
            }
            let count = self.pictures.jobs.len();
            let list = ScrollArea::vertical().auto_shrink(false);
            list.show_rows(ui, 26.0, count, |ui, rows| {
                for place in rows {
                    ui.push_id(place, |ui| {
                        if self.job_row(ui, place) {
                            removed = Some(place);
                        }
                    });
                }
            });
        });
        if let Some(place) = removed {
            let gone = self.pictures.jobs.remove(place);
            if self.pictures.chosen == Some(gone.camera) {
                let next = self.pictures.jobs.first();
                self.pictures.chosen = next.map(|job| job.camera);
            }
        }
    }

    /// Returns true if it should be removed.
    fn job_row(&mut self, ui: &mut Ui, place: usize) -> bool {
        let job = self.pictures.jobs[place];
        let Some(camera) = self.document.objects.get(job.camera) else {
            return true;
        };
        let width = self.pictures.output.width;
        let selected = self.pictures.chosen == Some(job.camera);
        let size = vec2(ui.available_width(), 26.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let (fill, color, small) = match (selected, response.hovered()) {
            (true, _) => (SELECTED, Color32::WHITE, ON_SELECTED),
            (false, true) => (HOVER, TEXT, SOFT),
            (false, false) => (Color32::TRANSPARENT, TEXT, SOFT),
        };
        ui.painter().rect_filled(rect, 0.0, fill);
        let icon = Rect::from_center_size(rect.left_center() + vec2(44.0, 0.0), Vec2::splat(16.0));
        icons::CAMERA.paint(ui.painter(), icon, color);
        let text = rect
            .with_min_x(icon.right() + 8.0)
            .with_max_x(rect.right() - 36.0);
        let height = camera.picture_height(width);
        let pixels = format!("{width} x {height}");
        text_in(ui, text, Align::Max, &pixels, font(SMALL), small);
        let text = text.with_max_x(text.right() - 86.0);
        text_in(ui, text, Align::Min, &camera.name, font(13.0), color);
        if response.clicked() {
            self.pictures.chosen = Some(job.camera);
        }
        let tick = Rect::from_min_size(rect.min + vec2(12.0, 2.0), vec2(20.0, 22.0));
        inside(ui, tick, |ui| {
            check(ui, &mut self.pictures.jobs[place].ticked, "");
        });
        let cross = Rect::from_min_size(rect.right_top() + vec2(-31.0, 1.0), vec2(27.0, 24.0));
        inside(ui, cross, |ui| {
            let hint = "Remove from the queue";
            icon_button(ui, icons::CLOSE, hint, Look::Plain, true).clicked()
        })
    }

    /// What the chosen camera sees.
    fn job_picture(&mut self, ui: &mut Ui, rect: Rect) {
        ui.painter().rect_filled(rect, 0.0, GAP);
        let chosen = self.pictures.chosen;
        if let Some((index, camera)) =
            chosen.and_then(|index| Some((index, self.camera_at(index)?)))
        {
            let place = fitted(vec2(camera.aspect(), 1.0), rect.shrink(8.0));
            self.previews.push((index, place));
            ui.painter().image(preview(0), place, WHOLE, Color32::WHITE);
        } else if self.cameras().next().is_none() {
            let place = Rect::from_center_size(rect.center(), vec2(170.0, 28.0));
            let create = |ui: &mut Ui| {
                wide_button(ui, icons::CAMERA, "Create Camera Here", false, 170.0).clicked()
            };
            if inside(ui, place, create) {
                self.commands.push(Command::Add(Shape::Camera, None));
                self.commands.push(Command::ShowQueue(None));
            }
        }
    }

    fn output_settings(&mut self, ui: &mut Ui) {
        let usual = crate::pictures::Output::default();
        let chosen = self.pictures.chosen.and_then(|index| self.camera_at(index));
        section(ui, "Output", |ui| {
            let changed = self.pictures.output.folder != usual.folder;
            let mut asks = false;
            let reset = wide_property(ui, "Output Directory", NAMES, changed, |ui| {
                let width = ui.available_width() - 84.0;
                text_field(ui, &mut self.pictures.output.folder, width);
                ui.add_space(4.0);
                asks = ui.button("Choose…").clicked();
            });
            if reset {
                self.pictures.output.folder.clone_from(&usual.folder);
            }
            if asks {
                self.choose_folder();
            }
            let changed = self.pictures.output.format != usual.format;
            let reset = wide_property(ui, "File Name Format", NAMES, changed, |ui| {
                let width = ui.available_width();
                text_field(ui, &mut self.pictures.output.format, width)
                    .on_hover_text("You can use {scene}, {camera}, {width} and {height}");
            });
            if reset {
                self.pictures.output.format.clone_from(&usual.format);
            }
            if let Some(camera) = &chosen {
                let output = &self.pictures.output;
                let name = output.name_for(&self.name(), camera);
                let is_free = |path: &Path| (!path.exists()).then_some(());
                let (path, ()) = free_file(&output.folder(), &name, is_free);
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                wide_property(ui, "", NAMES, false, |ui| {
                    let label = egui::Label::new(soft(name)).truncate();
                    ui.add(label)
                        .on_hover_text("Files that are already there are kept.");
                });
            }
            wide_property(ui, "Output Resolution", NAMES, false, |ui| {
                let width = &mut self.pictures.output.width;
                let field = DragValue::new(width).speed(4.0).range(WIDTHS);
                ui.add_sized(vec2(58.0, 22.0), field).on_hover_text(
                    "The width. The height follows from the filmback of each camera.",
                );
                let height = chosen.map(|camera| camera.picture_height(*width).to_string());
                let height = height.unwrap_or("-".into());
                ui.label(soft(format!(" x {height}")));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    Popup::menu(&drop_button(ui, "Width")).show(|ui| {
                        for (name, usual) in USUAL_WIDTHS {
                            if menu_item(ui, name, &usual.to_string(), *width == usual, true) {
                                *width = usual;
                            }
                        }
                    });
                });
            });
            wide_property(ui, "Movie", NAMES, false, later);
        });
        section(ui, "Rendering", |ui| {
            wide_property(ui, "Mode", NAMES, false, |ui| {
                let chosen = usize::from(self.renders_path_traced());
                if let Some(clicked) = choices(ui, &["Realtime", "Path Traced"], Some(chosen)) {
                    self.pictures.output.path_traced = clicked == 1;
                    if clicked == 1 && !self.can_path_trace {
                        let text =
                            "Path tracing needs a graphics card with ray queries and timers.";
                        self.alert = Some(text.into());
                    }
                }
            });
        });
        section(ui, "Anti-aliasing", |ui| {
            let traced = self.renders_path_traced();
            wide_property(ui, "Samples", NAMES, false, |ui| {
                if !traced {
                    ui.label(soft("Only for Path Traced"));
                    return;
                }
                let samples = &mut self.pictures.output.samples;
                let chosen = SAMPLES.iter().position(|known| known == samples);
                let names = SAMPLES.map(grouped);
                let names = names.each_ref().map(String::as_str);
                if let Some(clicked) = choices(ui, &names, chosen) {
                    *samples = SAMPLES[clicked];
                }
            });
            if traced {
                ui.add_space(3.0);
                ui.label(soft(
                    "More samples take longer and leave less noise. After 1,024 the picture \
                     hardly changes.",
                ));
            }
        });
    }

    fn choose_folder(&mut self) {
        let start = self.pictures.output.folder();
        let chosen = self.ask_for_file(&("Folder", &[]), |dialog| {
            let dialog = match start.is_dir() {
                true => dialog.set_directory(start),
                false => dialog,
            };
            dialog.pick_folder()
        });
        if let Some(folder) = chosen {
            self.pictures.output.folder = short(&folder);
        }
    }

    fn rendering(&mut self, ui: &mut Ui, rect: Rect, foot: Rect) -> bool {
        let names = self.pictures.names.clone();
        let height = (names.len() as f32 * 26.0 + 10.0).min(150.0);
        let picture = rect.with_max_y(rect.bottom() - height);
        ui.painter().rect_filled(picture, 0.0, GAP);
        if let Some(still) = self.pictures.current() {
            let size = vec2(still.size.x as f32, still.size.y as f32);
            let place = fitted(size, picture.shrink(8.0));
            ui.painter().image(STILL, place, WHOLE, Color32::WHITE);
        }
        let list = rect.with_min_y(picture.bottom()).shrink2(vec2(0.0, 5.0));
        let done = self.pictures.shots.len();
        let (samples, enough) = self.pictures.progress;
        inside(ui, list, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for (index, name) in names.iter().enumerate() {
                    let size = vec2(ui.available_width(), 26.0);
                    let (row, response) = ui.allocate_exact_size(size, Sense::hover());
                    let (part, text) = match index.cmp(&done) {
                        std::cmp::Ordering::Less => (1.0, "Saved".into()),
                        std::cmp::Ordering::Greater => (0.0, "Waiting".into()),
                        std::cmp::Ordering::Equal if enough == 0 => (1.0, "Saving".into()),
                        std::cmp::Ordering::Equal => {
                            response.scroll_to_me(None);
                            let part = samples as f32 / enough as f32;
                            let samples = format!("{} of {}", grouped(samples), grouped(enough));
                            (part, samples + " samples")
                        }
                    };
                    let icon = row.left_center() + vec2(20.0, 0.0);
                    let icon = Rect::from_center_size(icon, Vec2::splat(16.0));
                    icons::CAMERA.paint(ui.painter(), icon, TEXT);
                    let left = row.with_min_x(icon.right() + 8.0);
                    let left = left.with_max_x(left.left() + 200.0);
                    text_in(ui, left, Align::Min, name, font(13.0), TEXT);
                    let right = row.with_max_x(row.right() - 12.0);
                    text_in(ui, right, Align::Max, &text, font(SMALL), SOFT);
                    let line = Rect::from_x_y_ranges(
                        left.right() + 10.0..=right.right() - 160.0,
                        row.center().y - 2.5..=row.center().y + 2.5,
                    );
                    ui.painter().rect_filled(line, 2.5, FIELD);
                    let line = line.with_max_x(line.left() + line.width() * part);
                    ui.painter().rect_filled(line, 2.5, FOCUS);
                }
            });
        });
        inside(ui, foot, |ui| {
            ui.spacing_mut().button_padding = vec2(12.0, 5.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Cancel").clicked() {
                    self.commands.push(Command::StopRendering);
                }
            });
        });
        false
    }

    fn finished(&mut self, ui: &mut Ui, rect: Rect, foot: Rect) -> bool {
        let count = self.pictures.shots.len();
        let shown = self.pictures.shown.min(count.saturating_sub(1));
        let thumbs = if count > 1 { 84.0 } else { 0.0 };
        let text = rect.with_min_y(rect.bottom() - 30.0);
        let row = text.with_max_y(text.top()).with_min_y(text.top() - thumbs);
        let picture = rect.with_max_y(row.top());
        ui.painter().rect_filled(picture, 0.0, GAP);
        let Some(shot) = self.pictures.shots.get_mut(shown) else {
            return true;
        };
        let texture_id = texture(ui.ctx(), shot);
        let size = shot.size.as_vec2();
        paint_picture(ui, texture_id, size.into(), picture.shrink(8.0));
        let path = shot.path.clone();
        let folder = path.parent().map(short).unwrap_or_default();
        let pictures = if count == 1 { "picture" } else { "pictures" };
        let saved = format!("{count} {pictures} saved in {folder}");
        let (left, right) = text
            .shrink2(vec2(12.0, 0.0))
            .split_left_right_at_fraction(0.55);
        text_in(ui, left, Align::Min, &saved, font(13.0), TEXT);
        text_in(ui, right, Align::Max, &shot.about, font(SMALL), SOFT);
        if count > 1 {
            inside(ui, row.shrink2(vec2(8.0, 4.0)), |ui| {
                ScrollArea::horizontal().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for index in 0..count {
                            let shot = &mut self.pictures.shots[index];
                            let size = vec2(100.0, 74.0);
                            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                            let texture = texture(ui.ctx(), shot);
                            let picture = rect.with_max_y(rect.bottom() - 18.0).shrink(2.0);
                            paint_picture(ui, texture, shot.size.as_vec2().into(), picture);
                            let name = rect.with_min_y(picture.bottom());
                            text_in(ui, name, Align::Center, &shot.camera, font(SMALL), TEXT);
                            if index == shown || response.hovered() {
                                let color = if index == shown { FOCUS } else { EDGE };
                                let line = Stroke::new(1.5, color);
                                let inside = egui::StrokeKind::Inside;
                                ui.painter().rect_stroke(rect, 3.0, line, inside);
                            }
                            if response.clicked() {
                                self.pictures.shown = index;
                            }
                        }
                    });
                });
            });
        }
        inside(ui, foot, |ui| {
            ui.spacing_mut().button_padding = vec2(12.0, 5.0);
            ui.horizontal_centered(|ui| {
                if ui.button("Back to Queue").clicked() {
                    self.pictures.screen = Some(Screen::Queue);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let close = main_button(ui, "Close", 80.0, true);
                    if ui.button("Show in Folder").clicked() {
                        self.show_in_folder(&path);
                    }
                    if ui.button("Save As…").clicked() {
                        self.save_copy(&path);
                    }
                    close
                })
                .inner
            })
            .inner
        })
    }

    fn save_copy(&mut self, picture: &Path) {
        let name = picture.file_name().unwrap_or_default().to_string_lossy();
        let chosen = self.ask_for_file(&("PNG picture", &["png"]), |dialog| {
            dialog.set_file_name(name).save_file()
        });
        let Some(to) = chosen else { return };
        if to == picture {
            return;
        }
        match std::fs::copy(picture, &to) {
            Ok(_) => self.say(Level::Info, format!("Saved {}", to.display())),
            Err(error) => self.fail(format!("Could not save {}: {error}", to.display())),
        }
    }

    /// Lets the system show a file next to the others.
    fn show_in_folder(&mut self, path: &Path) {
        // Without this, the system may look for it from another folder.
        let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
        let folder: PathBuf = path.parent().map_or_else(PathBuf::new, PathBuf::from);
        let mut program = if cfg!(target_os = "macos") {
            let mut program = Program::new("open");
            program.arg("-R").arg(&path);
            program
        } else if cfg!(windows) {
            let mut program = Program::new("explorer");
            program.arg(&folder);
            program
        } else {
            let mut program = Program::new("xdg-open");
            program.arg(&folder);
            program
        };
        program.stdout(Stdio::null()).stderr(Stdio::null());
        match program.spawn() {
            // Somebody has to wait for it, or it is never cleaned up.
            Ok(mut started) => drop(thread::spawn(move || started.wait())),
            Err(_) => {
                let text = format!(
                    "The folder could not be opened. The picture is {}",
                    path.display()
                );
                self.say(Level::Warning, text);
            }
        }
    }
}

fn texture(ctx: &egui::Context, shot: &mut Shot) -> TextureId {
    let small = &mut shot.small;
    let texture = shot.texture.get_or_insert_with(|| {
        // The graphics card has it from now on.
        ctx.load_texture("picture", std::mem::take(small), TextureOptions::LINEAR)
    });
    texture.id()
}

/// The largest place in `rect` with the shape of `size`.
fn fitted(size: Vec2, rect: Rect) -> Rect {
    let scale = (rect.width() / size.x).min(rect.height() / size.y).max(0.0);
    Rect::from_center_size(rect.center(), size * scale)
}

fn paint_picture(ui: &Ui, texture: TextureId, size: [f32; 2], rect: Rect) {
    let place = fitted(size.into(), rect);
    ui.painter().image(texture, place, WHOLE, Color32::WHITE);
}

fn text_field(ui: &mut Ui, text: &mut String, width: f32) -> egui::Response {
    let field = TextEdit::singleline(text)
        .margin(Margin::symmetric(6, 3))
        .desired_width(width);
    ui.add(field)
}

/// The button that most people want.
fn main_button(ui: &mut Ui, text: &str, width: f32, enabled: bool) -> bool {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), sense);
    let (fill, color) = match (enabled, response.hovered()) {
        (false, _) => (BAR, DIM),
        (true, true) => (Color32::from_rgb(47, 103, 159), Color32::WHITE),
        (true, false) => (ACCENT, Color32::WHITE),
    };
    ui.painter().rect_filled(rect, 3.0, fill);
    if response.has_focus() {
        let line = Stroke::new(1.0, BRIGHT);
        let inside = egui::StrokeKind::Inside;
        ui.painter().rect_stroke(rect, 3.0, line, inside);
    }
    text_in(ui, rect, Align::Center, text, bold(13.0), color);
    response.clicked()
}
