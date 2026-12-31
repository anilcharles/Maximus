//! The window that asks for the name of a new project and where it is stored.

use std::path::PathBuf;

use egui::{Context, Id, Key, Label, Layout, Modal, RichText, TextEdit, Ui, vec2};

use crate::{
    document::Document,
    editor::{Command, Editor, Level, with_ending},
    editor_windows::{dialog_frame, heading, short},
    file_window::Purpose,
    picture_ui::{main_button, text_field},
    pictures::{clean, full_path},
    tools,
    widgets::{HALT, font, soft},
};

const WIDTH: f32 = 440.0;
/// The room for "Name" and "Location".
const NAMES: f32 = 72.0;
const CHOOSE: f32 = 80.0;

/// What was typed so far.
pub struct NewProject {
    pub name: String,
    pub folder: String,
    /// The name should get the keyboard, with all of it selected.
    pub focus: bool,
}

impl NewProject {
    fn new(folder: String) -> Self {
        let mut project = Self {
            name: "New Project".into(),
            folder,
            focus: true,
        };
        for number in 2..1000 {
            if !project.is_taken() {
                break;
            }
            project.name = format!("New Project {number}");
        }
        project
    }

    fn is_taken(&self) -> bool {
        self.file().is_ok_and(|file| file.exists())
    }

    /// The file that the project is saved in, or what is missing for one.
    fn file(&self) -> Result<PathBuf, &'static str> {
        if self.name.trim().trim_matches('.').is_empty() {
            return Err("Give the project a name.");
        }
        let folder = full_path(&self.folder);
        if !folder.is_absolute() {
            return Err("Choose a folder, or type all of its path.");
        }
        Ok(with_ending(&folder.join(clean(&self.name))))
    }

    /// The same, but only if no other project is there.
    fn free_file(&self) -> Result<PathBuf, &'static str> {
        let file = self.file()?;
        match file.exists() {
            true => Err("There is a project with this name already."),
            false => Ok(file),
        }
    }
}

impl Editor {
    /// Asks for the name and the folder. Nothing happens to the open project until then.
    pub fn ask_for_new_project(&mut self) {
        let last = self.preferences.project_folder.clone();
        let folder = last.or_else(|| tools::folder(self).ok());
        let folder = folder.map_or_else(String::new, |folder| short(&folder));
        self.new_project = Some(NewProject::new(folder));
    }

    /// Closes the open project, and starts one that is in this file from the beginning.
    pub fn create_project(&mut self, file: PathBuf) {
        if let Err(error) = write_new(&file) {
            // What was typed stays, to try again.
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            self.new_project = Some(NewProject {
                name: name.into(),
                folder: file.parent().map(short).unwrap_or_default(),
                focus: true,
            });
            self.fail(error);
            return;
        }
        self.preferences.project_folder = file.parent().map(Into::into);
        self.show_new(Some(file.clone()));
        self.used(&file);
        self.say(Level::Info, format!("Created {}", file.display()));
    }

    pub fn new_project_dialog(&mut self, ctx: &Context) {
        // Comes back if the question about unsaved changes is cancelled.
        if self.waiting.is_some() {
            return;
        }
        let Some(project) = &mut self.new_project else {
            return;
        };
        let modal = Modal::new(Id::unique("new project"))
            .frame(dialog_frame())
            .show(ctx, |ui| {
                ui.set_width(WIDTH);
                heading(ui, "New project");
                ui.add_space(4.0);
                let mut enter = row(ui, "Name", |ui| name_field(ui, project));
                ui.add_space(4.0);
                let mut asks = false;
                enter |= row(ui, "Location", |ui| {
                    let gap = ui.spacing().item_spacing.x;
                    let width = ui.available_width() - CHOOSE - gap;
                    let field = text_field(ui, &mut project.folder, width);
                    let button = egui::Button::new("Choose…").min_size(vec2(CHOOSE, 0.0));
                    asks = ui.add(button).clicked();
                    is_entered(ui, &field)
                });
                ui.add_space(4.0);
                let file = project.free_file();
                row(ui, "", |ui| {
                    let text = match &file {
                        Ok(file) => soft(format!("Saved as {}", short(file))),
                        Err(problem) => RichText::new(*problem).color(HALT),
                    };
                    ui.add(Label::new(text).wrap());
                });
                ui.add_space(12.0);
                let size = vec2(ui.available_width(), 28.0);
                let right = Layout::right_to_left(egui::Align::Center);
                let (create, cancel) = ui
                    .allocate_ui_with_layout(size, right, |ui| {
                        ui.spacing_mut().button_padding = vec2(12.0, 5.0);
                        let create = main_button(ui, "Create", 90.0, file.is_ok());
                        (create, ui.button("Cancel").clicked())
                    })
                    .inner;
                let create = file.ok().filter(|_| create || enter);
                (create, cancel, asks)
            });
        let closes = modal.should_close();
        let (create, cancel, asks) = modal.inner;
        if let Some(file) = create {
            self.commands.push(Command::CreateProject(file));
        } else if asks {
            self.ask_for_file(Purpose::ProjectFolder);
        } else if cancel || closes {
            self.new_project = None;
        }
    }
}

/// Never replaces a file.
fn write_new(file: &std::path::Path) -> Result<(), String> {
    if file.exists() {
        return Err(format!("{} exists already.", file.display()));
    }
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("Could not make {}: {error}", folder.display()))?;
    }
    Document::default().save(file).map(|_| ())
}

fn row<R>(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(NAMES, 22.0), egui::Sense::hover());
        let color = crate::widgets::TEXT;
        crate::widgets::text_in(ui, rect, egui::Align::Min, name, font(13.0), color);
        content(ui)
    })
    .inner
}

/// True once Enter ended typing in it.
fn is_entered(ui: &Ui, field: &egui::Response) -> bool {
    field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter))
}

fn name_field(ui: &mut Ui, project: &mut NewProject) -> bool {
    let id = Id::unique("name of the new project");
    let output = TextEdit::singleline(&mut project.name)
        .id(id)
        .margin(egui::Margin::symmetric(6, 3))
        .desired_width(ui.available_width())
        .show(ui);
    if std::mem::take(&mut project.focus) {
        output.response.request_focus();
        let mut state = output.state;
        let all = egui::text::CCursorRange::select_all(&output.galley);
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), id);
    }
    is_entered(ui, &output.response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{document::Shape, preferences::Preferences};
    use egui::{Event, Modifiers};

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("maximus-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&folder).ok();
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn run(editor: &mut Editor, command: Command) {
        editor.commands.push(command);
        editor.run_commands();
    }

    fn draw(editor: &mut Editor, context: &Context, events: Vec<Event>) {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut output = context.run_ui(input, |ui| {
            editor.dialogs(ui.ctx());
        });
        output.textures_delta.clear();
        editor.run_commands();
    }

    fn key(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn a_new_project_asks_for_its_name_and_is_saved_there() {
        let context = Context::default();
        crate::widgets::apply_style(&context);
        let folder = folder("new-project");
        let mut editor = Editor::new(None, Some(folder.join("preferences.json")));
        editor.show_start = true;
        editor.preferences.project_folder = Some(folder.join("games"));
        run(&mut editor, Command::NewProject);
        assert!(editor.show_start && editor.is_asking());
        for _ in 0..2 {
            draw(&mut editor, &context, Vec::new());
        }
        // Typing replaces the name that is there.
        draw(&mut editor, &context, vec![Event::Text("Moon Base".into())]);
        assert_eq!(editor.new_project.as_ref().unwrap().name, "Moon Base");
        draw(&mut editor, &context, vec![key(Key::Enter)]);
        let file = folder.join("games").join("Moon Base.json");
        assert!(file.exists() && !editor.show_start && !editor.is_asking());
        assert_eq!(editor.path(), Some(file.as_path()));
        assert!(editor.name() == "Moon Base" && !editor.is_unsaved());
        assert_eq!(editor.preferences.recent, [file]);
        let known = Preferences::open(&folder.join("preferences.json"));
        assert_eq!(known.project_folder, Some(folder.join("games")));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn esc_keeps_the_open_project() {
        let context = Context::default();
        crate::widgets::apply_style(&context);
        let mut editor = Editor::new(None, None);
        run(&mut editor, Command::Add(Shape::Cube, None));
        editor.finish_frame(false);
        let before = editor.document.clone();
        run(&mut editor, Command::NewProject);
        for _ in 0..2 {
            draw(&mut editor, &context, Vec::new());
        }
        for _ in 0..2 {
            draw(&mut editor, &context, vec![key(Key::Escape)]);
        }
        assert!(editor.new_project.is_none() && editor.waiting.is_none());
        assert!(editor.document == before && editor.is_unsaved());
    }

    #[test]
    fn unsaved_changes_are_asked_about_before_they_are_left() {
        let folder = folder("new-unsaved");
        let file = folder.join("Next.json");
        let mut editor = Editor::new(None, None);
        run(&mut editor, Command::Add(Shape::Cube, None));
        editor.finish_frame(false);
        run(&mut editor, Command::NewProject);
        run(&mut editor, Command::CreateProject(file.clone()));
        assert!(editor.waiting.is_some() && !file.exists());
        editor.answer(false);
        assert!(editor.new_project.is_none());
        assert!(file.exists() && editor.path() == Some(file.as_path()));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_project_never_replaces_another_file() {
        let folder = folder("new-taken");
        let taken = folder.join("New Project.json");
        std::fs::write(&taken, "mine").unwrap();
        let mut project = NewProject::new(folder.display().to_string());
        assert_eq!(project.name, "New Project 2");
        project.name = "New Project".into();
        assert!(project.free_file().is_err());
        for name in ["", "  ", "..."] {
            project.name = name.into();
            assert!(project.file().is_err(), "{name}");
        }
        project.name = "../a/b".into();
        assert_eq!(project.file().unwrap().parent(), Some(folder.as_path()));
        project.folder = "games".into();
        assert!(project.file().is_err());
        // It can also appear after it was typed. Then the open project stays.
        let mut editor = Editor::new(None, None);
        run(&mut editor, Command::CreateProject(taken.clone()));
        assert!(editor.alert.is_some() && editor.path().is_none());
        assert_eq!(editor.new_project.as_ref().unwrap().name, "New Project");
        assert_eq!(std::fs::read(&taken).unwrap(), b"mine");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
