//! The window that makes a game of its own from the project: see export.rs.

use std::path::PathBuf;

use egui::{
    Align, Context, CornerRadius, Id, Layout, Modal, Popup, PopupCloseBehavior, Rect, RichText,
    Sense, Stroke, TextEdit, Ui, vec2,
};

use crate::{
    document::Document,
    editor::{Editor, Level},
    editor_ui::capitalized,
    editor_windows::short,
    export::{FIRST_VERSION, check_place, place_of, program_in},
    file_window::Purpose,
    icons,
    picture_ui::{main_button, text_field},
    pictures::full_path,
    scripts::Outcome,
    settings::{PRESETS, Settings, TECHNIQUES},
    update_ui::{progress_line, run, show_file},
    widgets::{
        BRIGHT, HALT, LINE, Look, SOFT, STRIP, TEXT, bold, check, close_button, drop_button, font,
        icon_button, inside, menu_item, text_in, window_frame,
    },
};

const WIDTH: f32 = 560.0;
const TITLE: f32 = 30.0;
const FOOTER: f32 = 48.0;
const MARGIN: f32 = 14.0;
/// The room for the names at the left.
const NAMES: f32 = 84.0;
const CHOOSE: f32 = 80.0;

/// What the window knows that isn't part of the project.
pub struct ExportWindow {
    /// Where the game goes.
    pub folder: String,
    /// The game from the last time that Export was pressed.
    done: Option<PathBuf>,
}

/// What was pressed.
#[derive(Default)]
struct Done {
    export: bool,
    close: bool,
    cancel: bool,
    asks: Option<Purpose>,
    play: bool,
    show: bool,
}

/// Exported games run where they were made.
const SYSTEM: &str = if cfg!(target_os = "macos") {
    "Macs with Apple chips"
} else if cfg!(windows) {
    "Windows"
} else {
    "Linux"
};

/// What people who get the game should know, as nobody at Apple or Microsoft has looked at it.
const WARNING: &str = if cfg!(target_os = "macos") {
    "On other Macs, the first start has to be allowed in System Settings > Privacy & Security, \
     because the game isn't signed with an Apple Developer ID."
} else if cfg!(windows) {
    "On other computers, Windows warns about a game that it doesn't know before the first start."
} else {
    "Pack the folder as .tar.gz to give it away, so that the program stays one that can be started."
};

impl Editor {
    pub fn ask_for_export(&mut self) {
        let last = self.preferences.export_folder.clone();
        let folder = last.or_else(|| Some(crate::tools::folder(self).ok()?.join("Exported Games")));
        self.export_window = Some(ExportWindow {
            folder: folder.map_or_else(String::new, |folder| short(&folder)),
            done: None,
        });
    }

    /// Why the project can't be exported now. Nothing if it can.
    fn export_problem(&self, folder: &str) -> Option<String> {
        if let Some(problem) = self.document.export.problem(&self.game_name()) {
            return Some(problem.into());
        }
        let folder = full_path(folder);
        if !folder.is_absolute() {
            return Some("Choose a folder, or type all of its path.".into());
        }
        if let Err(problem) = check_place(&place_of(&folder, &self.game_name())) {
            return Some(problem);
        }
        let mut scenes = std::iter::once(&self.document).chain(self.scenes.others());
        if !scenes.any(Document::has_running_scripts) {
            return None;
        }
        match self.builds.outcome(&self.document.scripts) {
            Some(Outcome::Ready(_)) => None,
            Some(_) => Some("The code has problems. The Console says which.".into()),
            None => Some("Compiling the code…".into()),
        }
    }

    pub fn export_dialog(&mut self, ctx: &Context) {
        if let Some(place) = self.go_on_exporting()
            && let Some(window) = &mut self.export_window
        {
            window.done = Some(place);
        }
        let Some(mut window) = self.export_window.take() else {
            return;
        };
        let problem = self.export_problem(&window.folder);
        let modal = Modal::new(Id::unique("export"))
            .frame(window_frame())
            .show(ctx, |ui| {
                ui.set_width(WIDTH);
                ui.spacing_mut().item_spacing.y = 0.0;
                let (title, _) = ui.allocate_exact_size(vec2(WIDTH, TITLE), Sense::hover());
                let round = CornerRadius {
                    nw: 5,
                    ne: 5,
                    ..Default::default()
                };
                ui.painter().rect_filled(title, round, STRIP);
                let text = title.shrink2(vec2(MARGIN, 0.0));
                text_in(ui, text, Align::Min, "Export Game", bold(13.0), BRIGHT);
                let mut done = Done::default();
                if close_button(ui, title) {
                    done.close = true;
                }
                let margin = egui::Margin::same(MARGIN as i8);
                egui::Frame::new().inner_margin(margin).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 9.0;
                    ui.add_enabled_ui(self.exporting.is_none(), |ui| {
                        self.export_choices(ui, &mut window, &mut done);
                    });
                    ui.add_space(2.0);
                    let about = format!(
                        "This makes a game for {SYSTEM} that runs without Maximus. Models, images, sounds and \
                         code are encrypted in it. To export for another system, open the project in Maximus \
                         there. {WARNING}"
                    );
                    ui.label(RichText::new(about).font(font(12.0)).color(SOFT));
                });
                self.export_footer(ui, &window, problem.as_deref(), &mut done);
                done
            });
        let closes = modal.should_close();
        let done = modal.inner;
        if done.export && problem.is_none() {
            let folder = full_path(&window.folder);
            self.preferences.export_folder = Some(folder.clone());
            window.done = None;
            self.start_export(&folder);
        }
        if done.cancel
            && let Some(exporting) = &self.exporting
        {
            exporting.cancel();
        }
        if done.play
            && let Some(place) = &window.done
        {
            let name = place.file_stem().unwrap_or_default().to_string_lossy();
            // The ending of an app isn't part of its name, but what looks like one elsewhere is.
            let name = match cfg!(target_os = "macos") {
                true => name,
                false => place.file_name().unwrap_or_default().to_string_lossy(),
            };
            let program = program_in(place, &name);
            let mut program = std::process::Command::new(program);
            if let Err(error) = run(&mut program) {
                self.say(
                    Level::Error,
                    format!("The game could not be started: {error}"),
                );
            }
        }
        if done.show
            && let Some(place) = &window.done
        {
            show_file(place);
        }
        // What is being written goes on without the window only if it is cancelled first.
        let stays = self.exporting.is_some() || !(done.close || closes);
        if stays {
            self.export_window = Some(window);
        }
        if let Some(purpose) = done.asks {
            self.ask_for_file(purpose);
        }
    }

    /// How many techniques that are on now a preset doesn't have.
    fn left_out(&self, preset: &str) -> usize {
        let preset = Settings::parse(preset).unwrap_or_default();
        let names = TECHNIQUES.iter().map(|(name, _)| *name);
        names
            .filter(|name| self.settings.has(name) && !preset.has(name))
            .count()
    }

    fn export_choices(&mut self, ui: &mut Ui, window: &mut ExportWindow, done: &mut Done) {
        let usual = self.name();
        let mut export = (*self.document.export).clone();
        row(ui, "Name", |ui| {
            let field = TextEdit::singleline(&mut export.name)
                .hint_text(usual)
                .margin(egui::Margin::symmetric(6, 3))
                .desired_width(ui.available_width());
            ui.add(field);
        });
        row(ui, "Developer", |ui| {
            let field = TextEdit::singleline(&mut export.developer)
                .hint_text("You or your studio")
                .margin(egui::Margin::symmetric(6, 3))
                .desired_width(ui.available_width() - 150.0);
            let about = "Players' settings are kept in a folder with this name and that of the game. \
                         Change neither once people play it.";
            ui.add(field).on_hover_text(about);
            ui.label("Version");
            let field = TextEdit::singleline(&mut export.version)
                .hint_text(FIRST_VERSION)
                .margin(egui::Margin::symmetric(6, 3))
                .desired_width(ui.available_width());
            ui.add(field);
        });
        row(ui, "Icon", |ui| {
            if ui.button("Choose…").clicked() {
                done.asks = Some(Purpose::GameIcon);
            }
            let Some(icon) = &export.icon else {
                ui.label(RichText::new("The logo of Maximus").color(SOFT));
                return;
            };
            let name = icon.file_name().unwrap_or_default().to_string_lossy();
            ui.add(egui::Label::new(name).truncate())
                .on_hover_text(icon.display().to_string());
            let hint = "Use the logo of Maximus";
            if icon_button(ui, icons::CLOSE, hint, Look::Plain, true).clicked() {
                export.icon = None;
            }
        });
        row(ui, "Quality", |ui| {
            let chosen = export.preset();
            let own = "As in the Render tab";
            let button = drop_button(ui, &chosen.map_or(own.into(), capitalized));
            Popup::menu(&button)
                .close_behavior(PopupCloseBehavior::CloseOnClick)
                .show(|ui| {
                    if menu_item(ui, own, "", chosen.is_none(), true) {
                        export.quality = None;
                    }
                    for (name, _) in PRESETS {
                        if menu_item(ui, &capitalized(name), "", Some(*name) == chosen, true) {
                            export.quality = Some((*name).into());
                        }
                    }
                });
            ui.label(
                RichText::new(match chosen.map_or(0, |name| self.left_out(name)) {
                    0 => "Players can change it while they play.".into(),
                    1 => "Leaves out 1 technique that is on in the Render tab.".into(),
                    count => {
                        format!("Leaves out {count} techniques that are on in the Render tab.")
                    }
                })
                .color(SOFT),
            );
        });
        row(ui, "", |ui| {
            let mut full_screen = !export.windowed;
            if check(ui, &mut full_screen, "Start in full screen").changed() {
                export.windowed = !full_screen;
            }
        });
        row(ui, "Location", |ui| {
            let gap = ui.spacing().item_spacing.x;
            let width = ui.available_width() - CHOOSE - gap;
            text_field(ui, &mut window.folder, width);
            let button = egui::Button::new("Choose…").min_size(vec2(CHOOSE, 0.0));
            if ui.add(button).clicked() {
                done.asks = Some(Purpose::ExportFolder);
            }
        });
        if export != *self.document.export {
            self.document.export = std::sync::Arc::new(export);
        }
    }

    fn export_footer(
        &self,
        ui: &mut Ui,
        window: &ExportWindow,
        problem: Option<&str>,
        done: &mut Done,
    ) {
        let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, FOOTER), Sense::hover());
        let round = CornerRadius {
            sw: 5,
            se: 5,
            ..Default::default()
        };
        ui.painter().rect_filled(rect, round, STRIP);
        let line = Stroke::new(1.0, LINE);
        ui.painter().hline(rect.x_range(), rect.top(), line);
        inside(ui, rect.shrink2(vec2(MARGIN, 10.0)), |ui| {
            ui.spacing_mut().button_padding = vec2(12.0, 5.0);
            ui.spacing_mut().item_spacing.x = 8.0;
            let size = vec2(ui.available_width(), 28.0);
            let right = Layout::right_to_left(Align::Center);
            ui.allocate_ui_with_layout(size, right, |ui| {
                if let Some(exporting) = &self.exporting {
                    done.cancel = ui.button("Cancel").clicked();
                    let room = ui.available_rect_before_wrap();
                    let bar = Rect::from_center_size(room.center(), vec2(room.width() - 8.0, 6.0));
                    progress_line(ui, bar, exporting.progress.part().unwrap_or(0.0));
                    ui.ctx().request_repaint();
                    return;
                }
                done.export = main_button(ui, "Export", 90.0, problem.is_none());
                let (text, color) = match (&window.done, problem) {
                    (Some(place), None) => {
                        done.play = ui.button("Play").clicked();
                        done.show = ui.button("Show in Folder").clicked();
                        let name = place.file_name().unwrap_or_default().to_string_lossy();
                        (format!("Exported {name}"), TEXT)
                    }
                    (_, Some(problem)) => (problem.into(), HALT),
                    _ => {
                        done.close = ui.button("Close").clicked() || done.close;
                        let place = place_of(&full_path(&window.folder), &self.game_name());
                        (format!("Goes to {}", short(&place)), SOFT)
                    }
                };
                let room = ui.available_rect_before_wrap();
                text_in(ui, room, Align::Min, &text, font(12.5), color);
            });
        });
    }
}

fn row(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(NAMES, 22.0), Sense::hover());
        text_in(ui, rect, Align::Min, name, font(13.0), TEXT);
        content(ui);
    });
}
