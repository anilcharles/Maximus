//! How updates look: the notice in the menu bar and on the start screen, the window with what is
//! new, small messages in the corner, and a page in the settings.

use std::{path::Path, process::Command as Program};

use egui::{
    Align, Align2, Area, Color32, Frame, Id, Layout, Margin, Modal, Order, Rect, Response,
    RichText, ScrollArea, Sense, Stroke, Ui, UiBuilder, Vec2, vec2,
};

use crate::{
    camera_ui::PREVIEW_TITLE,
    editor::{Command, Editor},
    editor_windows::{ago, dialog_frame, explain, group_heading, heading, setting_name},
    icons::{self, Icon},
    update::{self, Message, Problem, Release, State, VERSION, Window},
    widgets::*,
};

/// The name of the system's window with files.
const SHOW: &str = if cfg!(target_os = "macos") {
    "Show in Finder"
} else if cfg!(windows) {
    "Show in Explorer"
} else {
    "Show in Files"
};
const BUILD: &str = "git pull\ncargo run --release";
const WIDTH: f32 = 460.0;

/// What a button in the window does.
#[derive(Clone, PartialEq)]
enum Click {
    Close,
    Cancel,
    Skip,
    Load,
    Restart,
    WhenQuit,
    Check,
    GoBack,
    ShowPlace,
    Copy,
    /// From a scene that needs it to the new version.
    ToUpdate,
}

struct Notice {
    icon: Icon,
    text: String,
    /// From 0 to 1, while it loads.
    progress: Option<f32>,
    /// Nobody has looked at it yet.
    new: bool,
    warning: bool,
}

impl Editor {
    fn notice(&self) -> Option<Notice> {
        let updates = &self.updates;
        let version = updates.version();
        let notice = |icon, text: String| Notice {
            icon,
            text,
            progress: None,
            new: false,
            warning: false,
        };
        let get = |text| notice(icons::GET, text);
        if updates.problem.is_some() && updates.window != Some(Window::Asking) {
            // Only a check failed, and no update was running.
            let check_only = matches!(
                updates.problem,
                Some(Problem::Offline | Problem::UnknownList)
            );
            return (!check_only).then(|| Notice {
                warning: true,
                ..notice(icons::WARN, "Update stopped".into())
            });
        }
        match updates.state {
            State::Newest => None,
            State::Out if updates.is_skipped() => None,
            State::Out => Some(Notice {
                new: !updates.seen,
                ..get(format!("{version} is out"))
            }),
            State::Loading => Some(Notice {
                progress: Some(self.update_progress()),
                ..get(version.into())
            }),
            State::Checking => Some(get(format!("Checking {version}"))),
            State::Ready => Some(Notice {
                new: !updates.seen,
                ..get(format!("{version} is ready"))
            }),
            State::WhenQuit => Some(get(format!("{version} installs when you quit"))),
        }
    }

    fn update_progress(&self) -> f32 {
        let size = self.updates.release.as_ref().map_or(0, Release::size);
        self.updates.loaded() as f32 / size.max(1) as f32
    }

    /// At the right end of the menu bar.
    pub fn update_notice(&mut self, ui: &mut Ui) {
        let Some(notice) = self.notice() else { return };
        let color = notice_color(&notice);
        let text = match notice.progress {
            Some(part) => format!("{}   {:.0}%", notice.text, part * 100.0),
            None => notice.text.clone(),
        };
        let galley = ui.painter().layout_no_wrap(text, font(13.0), color);
        let size = vec2(galley.size().x + 38.0, 22.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let fill = match (notice.new, response.hovered()) {
            (true, _) => SELECTED,
            (false, true) => HOVER,
            (false, false) => Color32::TRANSPARENT,
        };
        ui.painter().rect_filled(rect, 3.0, fill);
        let square = rect.with_max_x(rect.left() + 28.0);
        let square = Rect::from_center_size(square.center(), Vec2::splat(14.0));
        notice.icon.paint(ui.painter(), square, color);
        let place = rect.min + vec2(29.0, (rect.height() - galley.size().y) / 2.0);
        ui.painter().galley(place, galley, color);
        if let Some(part) = notice.progress {
            progress_line(ui, rect.with_min_y(rect.bottom() - 2.0), part);
        }
        self.open_from(ui, &response, &notice.text);
    }

    /// On the start screen, above the settings.
    pub fn update_row(&mut self, ui: &mut Ui) {
        let Some(notice) = self.notice() else { return };
        let right = notice
            .progress
            .map(|part| format!("{:.0}%", part * 100.0))
            .unwrap_or_default();
        let row = Row {
            icon: Some(notice.icon),
            text: match self.updates.state {
                State::WhenQuit => "Installs when you quit",
                _ => &notice.text,
            },
            right: &right,
            selected: notice.new,
            dim: false,
            indent: 0.0,
        };
        let response = row.show(ui, 26.0, 8.0);
        self.open_from(ui, &response, &notice.text);
    }

    fn open_from(&mut self, ui: &Ui, response: &Response, text: &str) {
        show_focus(ui, response);
        let label = || egui::WidgetInfo::labeled(egui::Role::Button, true, text);
        response.widget_info(label);
        if response.clicked() {
            self.updates.window = Some(Window::Update);
            self.updates.seen = true;
        }
    }

    pub fn update_window(&mut self, ctx: &egui::Context) {
        let Some(window) = self.updates.window.clone() else {
            return;
        };
        let (click, close) = match &window {
            Window::NewerScene(name) => self.newer_scene_window(ctx, name),
            Window::GoBack(version) => go_back_window(ctx, version),
            _ => self.main_update_window(ctx, &window),
        };
        // The question about unsaved changes, and errors, are in front.
        let is_front = self.waiting.is_none() && self.alert.is_none();
        let click = click.or((close && is_front).then_some(Click::Close));
        if let Some(click) = click {
            self.do_update_click(ctx, click);
        }
    }

    fn do_update_click(&mut self, ctx: &egui::Context, click: Click) {
        let updates = &mut self.updates;
        match click {
            Click::Close => updates.close(),
            Click::Cancel => updates.cancel(),
            Click::Skip => updates.skip(),
            Click::Load => updates.load(),
            Click::Restart => {
                updates.close();
                self.commands.push(Command::InstallUpdate);
            }
            Click::WhenQuit => {
                updates.state = State::WhenQuit;
                updates.close();
            }
            Click::Check => {
                updates.problem = None;
                updates.check(false);
            }
            Click::GoBack => {
                updates.close();
                self.commands.push(Command::GoBack);
            }
            Click::ShowPlace => {
                if let Some(place) = updates.place() {
                    show_file(place);
                }
            }
            Click::Copy => ctx.copy_text(BUILD.into()),
            Click::ToUpdate => match updates.release {
                Some(_) => updates.window = Some(Window::Update),
                None => updates.check(false),
            },
        }
    }

    fn main_update_window(&self, ctx: &egui::Context, window: &Window) -> (Option<Click>, bool) {
        let updates = &self.updates;
        let version = updates.version();
        let release = updates.release.as_ref();
        match window {
            Window::Asking => update_modal(
                ctx,
                |ui| {
                    title(ui, "Looking for a new version", "Asking GitHub…");
                    waiting_bar(ui);
                },
                &[("Cancel", Click::Close, Side::Right)],
            ),
            Window::Newest => update_modal(
                ctx,
                |ui| {
                    let text = format!("You have {VERSION}, the newest version.");
                    title(ui, "Maximus is up to date", &text);
                },
                &[("Close", Click::Close, Side::Main)],
            ),
            Window::News => update_modal(
                ctx,
                |ui| {
                    let text = format!("You have {VERSION}.");
                    title(ui, &format!("What's new in {VERSION}"), &text);
                    if let Some(release) = &updates.news {
                        news(ui, release);
                    }
                },
                &[("Close", Click::Close, Side::Main)],
            ),
            Window::DidNotStart(failed) => {
                let text = format!(
                    "So {VERSION} is back, and you can go on working. Skip this version, and the \
                     next one is offered when it is out."
                );
                update_modal(
                    ctx,
                    |ui| {
                        problem(ui, &format!("{failed} did not start"), &text);
                        fact(ui, icons::TICK, GO, "Your scenes are untouched.");
                    },
                    &[
                        ("Close", Click::Close, Side::Right),
                        ("Skip This Version", Click::Skip, Side::Main),
                    ],
                )
            }
            _ if updates.problem.is_some() => self.problem_window(ctx),
            _ => match (updates.state, release) {
                (State::Loading, Some(release)) => update_modal(
                    ctx,
                    |ui| {
                        let text = "You can close this window and keep working.";
                        title(ui, &format!("Downloading {version}"), text);
                        let part = self.update_progress();
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
                        progress_line(ui, rect, part);
                        ui.horizontal(|ui| {
                            let (loaded, size) = (updates.loaded(), release.size());
                            let text = format!("{} of {} MB", megabytes(loaded), megabytes(size));
                            ui.label(soft(text));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(soft(format!("{:.0}%", part * 100.0)));
                            });
                        });
                    },
                    &[
                        ("Cancel Download", Click::Cancel, Side::Left),
                        ("Close", Click::Close, Side::Main),
                    ],
                ),
                (State::Checking, _) => update_modal(
                    ctx,
                    |ui| {
                        title(
                            ui,
                            "Checking that it is genuine",
                            "Every release is signed by Maximus. Nothing is started or replaced \
                             before this check has passed.",
                        );
                        waiting_bar(ui);
                    },
                    &[
                        ("Cancel", Click::Cancel, Side::Left),
                        ("Close", Click::Close, Side::Main),
                    ],
                ),
                (State::Ready, _) => update_modal(
                    ctx,
                    |ui| {
                        let opens = match self.path().is_some() || self.example.is_some() {
                            true if !self.show_start => self.name(),
                            _ => "the start screen".into(),
                        };
                        let text = format!(
                            "It is genuine. The restart takes a few seconds, and {opens} opens \
                             again."
                        );
                        title(ui, &format!("{version} is ready"), &text);
                        if self.is_unsaved() {
                            ui.add_space(6.0);
                            ui.label(format!(
                                "{} has changes that are not saved. You are asked about them first.",
                                self.name()
                            ));
                        }
                    },
                    &[
                        ("Cancel Update", Click::Cancel, Side::Left),
                        ("When I Quit", Click::WhenQuit, Side::Right),
                        ("Restart and Update", Click::Restart, Side::Main),
                    ],
                ),
                (State::WhenQuit, _) => update_modal(
                    ctx,
                    |ui| {
                        let text = format!(
                            "Keep working. The next time you open Maximus, it is {version}."
                        );
                        title(ui, &format!("{version} installs when you quit"), &text);
                    },
                    &[
                        ("Cancel Update", Click::Cancel, Side::Left),
                        ("Close", Click::Close, Side::Right),
                        ("Restart and Update", Click::Restart, Side::Main),
                    ],
                ),
                (_, Some(release)) => self.offer(ctx, release),
                _ => (Some(Click::Close), false),
            },
        }
    }

    /// The new version, before anything was downloaded.
    fn offer(&self, ctx: &egui::Context, release: &Release) -> (Option<Click>, bool) {
        let can_install = update::is_release();
        let body = |ui: &mut Ui| {
            let mut text = format!("You have {VERSION}. Released {}.", release.date);
            if can_install {
                text += &format!(" {} MB to download.", megabytes(release.size()));
            }
            title(ui, &format!("Maximus {} is out", release.version), &text);
            if !can_install {
                ui.add_space(6.0);
                heading(ui, "How to get it");
                ui.label(
                    "This Maximus was built from its source code, so it can't replace itself. Run \
                     this in the Maximus folder:",
                );
                let frame = Frame::new()
                    .fill(FIELD)
                    .stroke(Stroke::new(1.0, LINE))
                    .corner_radius(3);
                frame.inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(BUILD).monospace());
                });
            }
            news(ui, release);
            if release.scenes > crate::document::VERSION {
                let text = "This version can save scenes in a new format. When it does that to a \
                            scene from before, it keeps the original beside it.";
                fact(ui, icons::INFO, FOCUS, text);
            }
        };
        let skip = ("Skip This Version", Click::Skip, Side::Left);
        if can_install {
            let later = ("Later", Click::Close, Side::Right);
            update_modal(
                ctx,
                body,
                &[skip, later, ("Update", Click::Load, Side::Main)],
            )
        } else {
            let copy = ("Copy Commands", Click::Copy, Side::Right);
            update_modal(
                ctx,
                body,
                &[skip, copy, ("Close", Click::Close, Side::Main)],
            )
        }
    }

    fn problem_window(&self, ctx: &egui::Context) -> (Option<Click>, bool) {
        let updates = &self.updates;
        let version = updates.version();
        let size = updates.release.as_ref().map_or(0, Release::size);
        // Without a new version, there is only the check to try again.
        let (again, cancel) = match updates.release {
            Some(_) => (Click::Load, ("Cancel Update", Click::Cancel, Side::Left)),
            None => (Click::Check, ("Close", Click::Close, Side::Right)),
        };
        let again = ("Try Again", again, Side::Main);
        let loaded = || {
            let (loaded, size) = (megabytes(updates.loaded()), megabytes(size));
            format!("{loaded} of {size} MB are here. Try Again continues from there.")
        };
        let (name, text, buttons) = match updates.problem.as_ref() {
            None | Some(Problem::Offline) => (
                "GitHub can't be reached".into(),
                "Check your internet connection, then try again.".into(),
                vec![
                    ("Close", Click::Close, Side::Right),
                    ("Try Again", Click::Check, Side::Main),
                ],
            ),
            Some(Problem::Stopped) => ("The download stopped".into(), loaded(), vec![cancel, again]),
            Some(Problem::UnknownList) => (
                "The list of versions is not genuine".into(),
                "It is not signed by Maximus, so it was not used. Try again later.".into(),
                vec![("Close", Click::Close, Side::Main)],
            ),
            Some(Problem::NotGenuine) => (
                "This download is not genuine".into(),
                "It is not what Maximus signed, so it was deleted. Nothing in it was started. \
                 Download it again to get a clean one."
                    .into(),
                vec![cancel, ("Download Again", Click::Load, Side::Main)],
            ),
            Some(Problem::NotAllowed(folder)) => (
                "Maximus can't replace itself here".into(),
                format!(
                    "Files in {} can't be changed. Move Maximus to a folder where you can change \
                     files, such as {}, and open it from there.",
                    folder.display(),
                    if cfg!(target_os = "macos") {
                        "Applications"
                    } else {
                        "one of your own"
                    }
                ),
                vec![cancel, (SHOW, Click::ShowPlace, Side::Right), again],
            ),
            Some(Problem::NoSpace) => (
                "There is not enough space".into(),
                format!(
                    "The update needs about {} MB for a moment. Free some space, then try again.",
                    // The download, and both versions unpacked.
                    megabytes(size * 5)
                ),
                vec![cancel, again],
            ),
            Some(Problem::DoesNotRun) => (
                format!("{version} does not run on this computer"),
                "It was tried before anything was replaced. Skip this version, and the next one is \
                 offered when it is out."
                    .into(),
                vec![cancel, ("Skip This Version", Click::Skip, Side::Main)],
            ),
            Some(Problem::Other(error)) => (
                "The update stopped".into(),
                format!("The system says: {error}"),
                vec![cancel, again],
            ),
        };
        update_modal(
            ctx,
            |ui| {
                problem(ui, &name, &text);
                let text = format!("Maximus {VERSION} and your scenes are untouched.");
                fact(ui, icons::TICK, GO, &text);
            },
            &buttons,
        )
    }

    fn newer_scene_window(&self, ctx: &egui::Context, name: &str) -> (Option<Click>, bool) {
        let version = self.updates.version();
        let (next, button) = match version {
            "" => ("Look for an update to open it.".into(), "Check for Updates"),
            _ => (format!("Update to {version} to open it."), "Update…"),
        };
        let modal = Modal::new(Id::unique("newer scene"))
            .frame(dialog_frame())
            .show(ctx, |ui| {
                ui.set_width(380.0);
                heading(ui, &format!("{name} needs a newer Maximus"));
                ui.label(format!(
                    "It was saved by a newer version of Maximus. You have {VERSION}."
                ));
                ui.label(soft(format!("{next} The file was not changed.")));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let update = text_button(ui, button, true).clicked();
                    let cancel = text_button(ui, "Cancel", false).clicked();
                    let update = update.then_some(Click::ToUpdate);
                    update.or(cancel.then_some(Click::Close))
                })
                .inner
            });
        (modal.inner.clone(), modal.should_close())
    }

    /// Something that happened, in the corner until it is closed.
    pub fn update_message(&mut self, ctx: &egui::Context) {
        let Some(message) = self.updates.message.clone() else {
            return;
        };
        let place = match self.show_start {
            true => ctx.content_rect(),
            false => self.viewport.rect,
        };
        let name = match self.show_start || !self.has_name() {
            true => "Your scenes are as you left them.".into(),
            false => format!("{} is open again.", self.name()),
        };
        let (icon, color, title, text, button) = match &message {
            Message::Updated => (
                icons::TICK,
                GO,
                format!("Updated to {VERSION}"),
                name,
                self.updates.news.as_ref().map(|_| "What's New"),
            ),
            Message::WentBack => (icons::TICK, GO, format!("Back to {VERSION}"), name, None),
            Message::Kept { scene, copy } => {
                let copy = copy.file_name().unwrap_or_default().to_string_lossy();
                (
                    icons::INFO,
                    FOCUS,
                    format!("{scene} is saved in the new format"),
                    format!("The original is kept as \u{201c}{copy}\u{201d}."),
                    Some(SHOW),
                )
            }
        };
        // Above the pictures of cameras, which are in the same corner.
        let mut corner = place.right_bottom();
        if !self.show_start {
            for (_, picture) in &self.previews {
                corner.y = corner.y.min(picture.top() - PREVIEW_TITLE);
            }
        }
        let area = Area::new(Id::unique("update message"))
            .order(Order::Middle)
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(corner - vec2(12.0, 12.0));
        let shown = area.show(ctx, |ui| {
            let frame = Frame::new()
                .fill(MENU)
                .stroke(Stroke::new(1.0, EDGE))
                .corner_radius(4);
            frame.inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.set_width(330.0);
                let mut close = false;
                let mut open = false;
                ui.horizontal(|ui| {
                    picture(ui, icon, color);
                    ui.label(RichText::new(title).font(bold(13.0)).color(BRIGHT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = icon_button(ui, icons::CLOSE, "Close", Look::Plain, true).clicked();
                    });
                });
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    ui.vertical(|ui| {
                        ui.label(soft(text));
                        if let Some(button) = button {
                            ui.add_space(4.0);
                            open = text_button(ui, button, false).clicked();
                        }
                    });
                });
                (close, open)
            })
        });
        let (close, open) = shown.inner.inner;
        if close || open {
            self.updates.message = None;
        }
        match message {
            Message::Updated if open => self.updates.window = Some(Window::News),
            Message::Kept { copy, .. } if open => show_file(&copy),
            _ => {}
        }
    }

    pub fn updates_page(&mut self, ui: &mut Ui, rect: Rect) {
        let about = rect.with_min_y(rect.bottom() - 58.0);
        let list = rect.with_max_y(about.top()).shrink2(vec2(20.0, 12.0));
        inside(ui, list, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                setting_name(ui, "Installed version");
                ui.label(match update::is_release() {
                    true => VERSION.into(),
                    false => format!("{VERSION}, built from source"),
                });
            });
            let updates = &self.updates;
            let version = updates.version().to_string();
            let known = match (updates.asking, updates.result) {
                (true, _) => "Asking GitHub…".into(),
                (_, Some(result)) => result.into(),
                _ if version.is_empty() && updates.last_check.is_none() => "Not known yet".into(),
                _ if version.is_empty() => "Maximus is up to date.".into(),
                _ if updates.is_skipped() => format!("{version} is out. You skipped it."),
                _ => self
                    .notice()
                    .map_or_else(|| format!("{version} is out."), |notice| notice.text + "."),
            };
            ui.horizontal(|ui| {
                setting_name(ui, "Newest version");
                ui.label(known);
                ui.add_space(6.0);
                if !version.is_empty() && ui.button("Show…").clicked() {
                    self.updates.window = Some(Window::Update);
                    self.updates.seen = true;
                }
            });
            ui.horizontal(|ui| {
                setting_name(ui, "Check by itself");
                check(ui, &mut self.updates.automatic, "Once a day");
            });
            ui.horizontal(|ui| {
                setting_name(ui, "Last checked");
                let time = self
                    .updates
                    .last_check
                    .map(|seconds| std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds));
                ui.label(time.map_or_else(|| "Never".into(), ago));
                ui.add_space(6.0);
                let asking = self.updates.asking;
                if ui
                    .add_enabled(!asking, egui::Button::new("Check Now"))
                    .clicked()
                {
                    self.updates.check(true);
                }
            });
            ui.add_space(10.0);
            group_heading(ui, "Previous version");
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                match self.updates.before.clone() {
                    Some(before) => {
                        ui.label(format!("{before} is kept."));
                        ui.add_space(6.0);
                        if ui.button(format!("Go Back to {before}…")).clicked() {
                            self.updates.window = Some(Window::GoBack(before));
                        }
                    }
                    None if update::is_release() => {
                        ui.label(soft("After an update, the version before it is kept here."));
                    }
                    None => {
                        ui.label(soft("Not for a copy that was built from source."));
                    }
                }
            });
        });
        explain(
            ui,
            about,
            "Privacy",
            "Maximus only asks GitHub for the newest version.",
            "It sends nothing about you or your scenes.",
        );
    }
}

fn go_back_window(ctx: &egui::Context, version: &str) -> (Option<Click>, bool) {
    let modal = Modal::new(Id::unique("go back"))
        .frame(dialog_frame())
        .show(ctx, |ui| {
            ui.set_width(400.0);
            heading(ui, &format!("Go back to {version}?"));
            ui.label(format!(
                "Maximus restarts. {version} may not open scenes that were saved with {VERSION}. If \
                 the format of a scene changed, its original is kept beside it and still opens."
            ));
            ui.label(soft("No scene is changed."));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let back = text_button(ui, &format!("Restart with {version}"), true).clicked();
                let cancel = text_button(ui, "Cancel", false).clicked();
                let back = back.then_some(Click::GoBack);
                back.or(cancel.then_some(Click::Close))
            })
            .inner
        });
    (modal.inner.clone(), modal.should_close())
}

/// Where a button is below the window. The main one is at the right end.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
    Main,
}

/// The window about an update, with buttons below. Returns what was clicked, and whether a click
/// beside the window or Esc closes it.
fn update_modal(
    ctx: &egui::Context,
    body: impl FnOnce(&mut Ui),
    buttons: &[(&str, Click, Side)],
) -> (Option<Click>, bool) {
    let frame = Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0, EDGE))
        .corner_radius(5);
    let modal = Modal::new(Id::unique("update"))
        .backdrop_color(Color32::from_black_alpha(150))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut click = None;
            let (top, _) = ui.allocate_exact_size(vec2(WIDTH, 30.0), Sense::hover());
            ui.painter().rect_filled(top, 5.0, STRIP);
            let name = top.shrink2(vec2(12.0, 0.0));
            text_in(ui, name, Align::Min, "Update Maximus", bold(13.0), BRIGHT);
            let corner = Rect::from_min_size(top.right_top() - vec2(31.0, -3.0), vec2(27.0, 24.0));
            let close = inside(ui, corner, |ui| {
                icon_button(ui, icons::CLOSE, "Close  Esc", Look::Plain, true)
            });
            if close.clicked() {
                click = Some(Click::Close);
            }
            Frame::new()
                .inner_margin(Margin::symmetric(16, 14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 4.0;
                    body(ui);
                });
            let (foot, _) = ui.allocate_exact_size(vec2(WIDTH, 46.0), Sense::hover());
            ui.painter().rect_filled(foot, 5.0, STRIP);
            let line = Stroke::new(1.0, LINE);
            ui.painter().hline(foot.x_range(), foot.top(), line);
            let foot = foot.shrink2(vec2(12.0, 9.0));
            for (layout, right) in [
                (Layout::left_to_right(Align::Center), false),
                (Layout::right_to_left(Align::Center), true),
            ] {
                let mut ui = ui.new_child(UiBuilder::new().max_rect(foot).layout(layout));
                ui.spacing_mut().item_spacing.x = 6.0;
                // From the right end, the last one comes first.
                for (name, does, side) in buttons.iter().rev() {
                    let is_right = *side != Side::Left;
                    if is_right == right
                        && text_button(&mut ui, name, *side == Side::Main).clicked()
                    {
                        click = Some(does.clone());
                    }
                }
            }
            click
        });
    (modal.inner.clone(), modal.should_close())
}

fn text_button(ui: &mut Ui, text: &str, main: bool) -> Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(12.0, 5.0);
        if !main {
            return ui.button(text);
        }
        let widgets = &mut ui.visuals_mut().widgets;
        for (widget, fill) in [
            (&mut widgets.inactive, ACCENT),
            (&mut widgets.hovered, Color32::from_rgb(47, 103, 159)),
        ] {
            widget.weak_bg_fill = fill;
            widget.bg_stroke = Stroke::new(1.0, ACCENT);
        }
        ui.button(RichText::new(text).font(bold(13.0)).color(Color32::WHITE))
    })
    .inner
}

fn notice_color(notice: &Notice) -> Color32 {
    match notice {
        Notice { warning: true, .. } => WARNING,
        Notice { new: true, .. } => Color32::WHITE,
        _ => SOFT,
    }
}

fn picture(ui: &mut Ui, icon: Icon, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(20.0, 18.0), Sense::hover());
    let square = Rect::from_center_size(rect.center() - vec2(2.0, 0.0), Vec2::splat(16.0));
    icon.paint(ui.painter(), square, color);
}

fn title(ui: &mut Ui, title: &str, text: &str) {
    ui.label(RichText::new(title).font(bold(17.0)).color(BRIGHT));
    ui.label(soft(text));
    ui.add_space(6.0);
}

fn problem(ui: &mut Ui, title: &str, text: &str) {
    ui.horizontal(|ui| {
        picture(ui, icons::WARN, WARNING);
        ui.label(RichText::new(title).font(bold(17.0)).color(BRIGHT));
    });
    ui.label(text);
    ui.add_space(6.0);
}

/// A line that people should not miss.
fn fact(ui: &mut Ui, icon: Icon, color: Color32, text: &str) {
    ui.add_space(4.0);
    let frame = Frame::new()
        .fill(Color32::from_rgb(31, 33, 35))
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(3);
    frame.inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            picture(ui, icon, color);
            ui.vertical(|ui| ui.label(text));
        });
    });
}

fn news(ui: &mut Ui, release: &Release) {
    ScrollArea::vertical()
        .max_height((ui.ctx().content_rect().height() - 330.0).clamp(120.0, 340.0))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for notes in &release.notes {
                ui.add_space(4.0);
                heading(ui, &notes.title);
                for item in &notes.items {
                    ui.horizontal_top(|ui| {
                        ui.label(soft("•"));
                        ui.vertical(|ui| ui.label(item));
                    });
                }
            }
        });
    ui.add_space(4.0);
    let text = RichText::new("Full notes on GitHub").color(FOCUS);
    if ui.link(text).clicked() {
        open_outside(release.page().as_ref());
    }
}

fn progress_line(ui: &Ui, rect: Rect, part: f32) {
    ui.painter().rect_filled(rect, 3.0, FIELD);
    let part = rect.with_max_x(rect.left() + rect.width() * part.clamp(0.0, 1.0));
    ui.painter().rect_filled(part, 3.0, FOCUS);
}

/// For something that takes a moment, but nobody knows how long.
fn waiting_bar(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    ui.painter().rect_filled(rect, 3.0, FIELD);
    let time = ui.input(|input| input.time) as f32;
    let left = rect.left() + rect.width() * 0.7 * (0.5 - 0.5 * (time * 2.5).cos());
    let part = Rect::from_min_size(
        egui::pos2(left, rect.top()),
        vec2(rect.width() * 0.3, rect.height()),
    );
    ui.painter().rect_filled(part, 3.0, FOCUS);
}

pub fn megabytes(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1e6;
    if megabytes < 10.0 {
        format!("{megabytes:.1}")
    } else {
        format!("{megabytes:.0}")
    }
}

/// Opens a page in the browser, or a folder.
pub fn open_outside(what: &std::ffi::OsStr) {
    let mut program = if cfg!(target_os = "macos") {
        Program::new("open")
    } else if cfg!(windows) {
        Program::new("explorer")
    } else {
        Program::new("xdg-open")
    };
    run(program.arg(what));
}

/// Shows a file in its folder.
fn show_file(path: &Path) {
    if cfg!(target_os = "macos") {
        run(Program::new("open").arg("-R").arg(path));
    } else if cfg!(windows) {
        let mut select = std::ffi::OsString::from("/select,");
        select.push(path);
        run(Program::new("explorer").arg(select));
    } else if let Some(folder) = path.parent() {
        open_outside(folder.as_os_str());
    }
}

fn run(program: &mut Program) {
    match program.spawn() {
        // On Linux, one that nobody waits for would stay in the list of programs.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(error) => log::warn!("could not open it: {error}"),
    }
}
