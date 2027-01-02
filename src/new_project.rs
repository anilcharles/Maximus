//! The window that asks what a new project starts from, for its name and where it is stored.

use std::path::PathBuf;

use egui::{
    Align, Color32, Context, Frame, Id, Key, Label, Layout, Margin, Modal, Modifiers, Rect,
    RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, WidgetInfo, pos2, vec2,
};

use crate::{
    editor::{Command, Editor, Level},
    editor_ui::template_picture,
    editor_windows::short,
    file_window::Purpose,
    icons::{self, Icon},
    picture_ui::{main_button, text_field},
    pictures::{clean, full_path},
    project_file,
    templates::{TEMPLATES, Template},
    tools,
    widgets::{
        BAR, BRIGHT, DIM, EDGE, FIELD, FOCUS, HALT, HOVER, LINE, Look, ON_SELECTED, PANEL,
        SELECTED, SOFT, STRIP, TEXT, bold, font, icon_button, inside, show_focus, text_in,
    },
};

/// As large as there is room for, up to this.
const SIZE: egui::Vec2 = vec2(880.0, 600.0);
/// What stays free around it in a small window.
const AROUND: f32 = 48.0;
const TITLE: f32 = 30.0;
const DETAILS: f32 = 312.0;
const FOOTER: f32 = 112.0;
const MARGIN: f32 = 12.0;
const GAP: f32 = 10.0;
/// The name below the picture of a template.
const CAPTION: f32 = 42.0;
const COLUMNS: usize = 2;
/// The room for "Name" and "Location".
const NAMES: f32 = 72.0;
const CHOOSE: f32 = 80.0;

/// What was typed so far.
pub struct NewProject {
    /// Which of `TEMPLATES` it starts from.
    pub template: usize,
    pub name: String,
    pub folder: String,
    /// The name should get the keyboard, with all of it selected.
    pub focus: bool,
}

impl NewProject {
    fn new(folder: String) -> Self {
        let mut project = Self {
            template: 0,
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
        self.file().is_ok() && self.free_file().is_err()
    }

    fn template(&self) -> &'static Template {
        &TEMPLATES[self.template]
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
        Ok(project_file::in_own_folder(&folder, &clean(&self.name)))
    }

    /// The same, but only if nothing else is there.
    fn free_file(&self) -> Result<PathBuf, &'static str> {
        let file = self.file()?;
        // Earlier versions saved projects without a folder of their own.
        if project_file::existing(&full_path(&self.folder).join(clean(&self.name))).is_some() {
            return Err("There is a project with this name already.");
        }
        match file.parent().is_some_and(project_file::is_free) {
            true => Ok(file),
            false => Err("There is a folder with this name already."),
        }
    }
}

impl Editor {
    /// Asks for the name and the folder. Nothing happens to the open project until then.
    pub fn ask_for_new_project(&mut self) {
        let last = self.preferences.project_folder.clone();
        let folder = last.or_else(|| tools::location(self).ok());
        let folder = folder.map_or_else(String::new, |folder| short(&folder));
        self.new_project = Some(NewProject::new(folder));
    }

    /// Closes the open project, and starts one that is in this file from the beginning.
    pub fn create_project(&mut self, file: PathBuf, template: &'static Template) {
        if let Err(error) = template.create(&file) {
            // What was typed stays, to try again.
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            self.new_project = Some(NewProject {
                template: TEMPLATES
                    .iter()
                    .position(|one| one == template)
                    .unwrap_or(0),
                name: name.into(),
                folder: project_file::location_of(&file).map_or_else(String::new, short),
                focus: true,
            });
            self.fail(error);
            return;
        }
        self.preferences.project_folder = project_file::location_of(&file).map(Into::into);
        match self.open_file(&file) {
            Ok(missing) if missing.is_empty() => {}
            Ok(missing) => self.fail(missing.join("\n")),
            Err(error) => return self.fail(error),
        }
        if !template.has_files() {
            // The cube of the empty scene, to start with.
            self.selected = vec![1];
        }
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
        let frame = Frame::new()
            .fill(PANEL)
            .stroke(Stroke::new(1.0, EDGE))
            .corner_radius(5);
        let size = (ctx.content_rect().size() - vec2(AROUND, AROUND)).min(SIZE);
        let modal = Modal::new(Id::unique("new project"))
            .frame(frame)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let footer = rect.with_min_y(rect.bottom() - FOOTER);
                let middle = rect.with_min_y(rect.top() + TITLE).with_max_y(footer.top());
                let list = middle.with_max_x(middle.right() - DETAILS);
                let details = middle.with_min_x(list.right());
                choose_with_keys(ui, project);
                let closes = title(ui, rect.with_max_y(rect.top() + TITLE));
                // Before the tiles, so that the name has the keyboard first.
                let mut done = bottom(ui, footer, project);
                done.chosen |= tiles(ui, list, project);
                let line = Stroke::new(1.0, LINE);
                ui.painter().vline(details.left(), details.y_range(), line);
                contents(ui, details, project.template());
                done.cancel |= closes;
                done
            });
        let closes = modal.should_close();
        let done = modal.inner;
        let file = project.free_file();
        let template = project.template();
        if let Ok(file) = file
            && (done.create || done.chosen)
        {
            self.commands.push(Command::CreateProject(file, template));
        } else if done.asks {
            self.ask_for_file(Purpose::ProjectFolder);
        } else if done.cancel || closes {
            self.new_project = None;
        }
    }
}

/// What was pressed.
#[derive(Default)]
struct Done {
    create: bool,
    /// A template was clicked twice, which creates too.
    chosen: bool,
    cancel: bool,
    asks: bool,
}

/// Up and down go through the templates also while the name is typed, where they do nothing else.
fn choose_with_keys(ui: &Ui, project: &mut NewProject) {
    let pressed = |key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
    let in_list = ui.memory(|memory| {
        let focus = memory.focused();
        (0..TEMPLATES.len()).any(|index| focus == Some(tile_id(index)))
    });
    let before = project.template;
    let last = TEMPLATES.len() - 1;
    if pressed(Key::ArrowUp) && before >= COLUMNS {
        project.template -= COLUMNS;
    } else if pressed(Key::ArrowDown) && before + COLUMNS <= last {
        project.template += COLUMNS;
    } else if in_list && pressed(Key::ArrowLeft) {
        project.template = before.saturating_sub(1);
    } else if in_list && pressed(Key::ArrowRight) {
        project.template = (before + 1).min(last);
    }
    if in_list && project.template != before {
        ui.memory_mut(|memory| {
            memory.request_focus(tile_id(project.template));
            // Else egui would move on from there by itself.
            memory.move_focus(egui::FocusDirection::None);
        });
    }
}

fn tile_id(index: usize) -> Id {
    Id::unique(("template", index))
}

/// Returns if the window should close.
fn title(ui: &mut Ui, rect: Rect) -> bool {
    let round = egui::CornerRadius {
        nw: 5,
        ne: 5,
        ..Default::default()
    };
    ui.painter().rect_filled(rect, round, STRIP);
    let text = rect.shrink2(vec2(MARGIN, 0.0));
    text_in(ui, text, Align::Min, "New Project", bold(13.0), BRIGHT);
    let place = Rect::from_min_size(
        pos2(rect.right() - 32.0, rect.top() + 3.0),
        vec2(27.0, 24.0),
    );
    inside(ui, place, |ui| {
        icon_button(ui, icons::CLOSE, "Close", Look::Plain, true).clicked()
    })
}

/// The templates with their pictures. True if one was clicked twice.
fn tiles(ui: &mut Ui, rect: Rect, project: &mut NewProject) -> bool {
    inside(ui, rect, |ui| {
        let list = ScrollArea::vertical().id_salt("templates");
        list.show(ui, |ui| {
            let wide = (rect.width() - 2.0 * MARGIN - GAP * (COLUMNS - 1) as f32) / COLUMNS as f32;
            let size = vec2(wide, (wide / 1.6).round() + CAPTION);
            let rows = TEMPLATES.len().div_ceil(COLUMNS) as f32;
            let whole = vec2(
                rect.width(),
                2.0 * MARGIN + rows * size.y + (rows - 1.0) * GAP,
            );
            let (all, _) = ui.allocate_exact_size(whole, Sense::hover());
            let mut twice = false;
            for (index, template) in TEMPLATES.iter().enumerate() {
                let (column, row) = ((index % COLUMNS) as f32, (index / COLUMNS) as f32);
                let at =
                    all.min + vec2(MARGIN, MARGIN) + vec2(column, row) * (size + vec2(GAP, GAP));
                let place = Rect::from_min_size(at, size);
                let chosen = project.template == index;
                let response = tile(ui, index, place, template, chosen);
                if response.clicked() {
                    project.template = index;
                    response.request_focus();
                }
                twice |= response.double_clicked();
            }
            twice
        })
        .inner
    })
}

fn tile(ui: &Ui, index: usize, rect: Rect, template: &Template, chosen: bool) -> egui::Response {
    let response = ui.interact(rect, tile_id(index), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, chosen, template.name));
    let (fill, name, short) = match chosen {
        true => (SELECTED, Color32::WHITE, ON_SELECTED),
        false if response.hovered() => (HOVER, BRIGHT, SOFT),
        false => (BAR, TEXT, DIM),
    };
    ui.painter().rect_filled(rect, 3.0, fill);
    let picture = rect.with_max_y(rect.bottom() - CAPTION);
    ui.painter().rect_filled(picture, 3.0, FIELD);
    template_picture(ui, template, picture);
    let caption = rect.with_min_y(picture.bottom()).shrink2(vec2(9.0, 4.0));
    let (above, below) = caption.split_top_bottom_at_fraction(0.52);
    text_in(ui, above, Align::Min, template.name, bold(13.0), name);
    text_in(ui, below, Align::Min, template.short, font(12.0), short);
    if chosen {
        let line = Stroke::new(2.0, FOCUS);
        let painter = ui.painter();
        painter.rect_stroke(rect, 3.0, line, StrokeKind::Outside);
    } else {
        show_focus(ui, &response);
    }
    response
}

/// What is in a template.
fn contents(ui: &mut Ui, rect: Rect, template: &Template) {
    inside(ui, rect.shrink2(vec2(1.0, 0.0)), |ui| {
        let list = ScrollArea::vertical().id_salt(("template", template.name));
        list.auto_shrink(false).show(ui, |ui| {
            Frame::new().inner_margin(Margin::same(14)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let name = RichText::new(template.name).font(bold(14.0));
                ui.label(name.color(BRIGHT));
                ui.add_space(6.0);
                ui.add(Label::new(template.about).wrap());
                let document = template.document();
                part(ui, "Scene");
                let count = document.objects.len();
                line(ui, icons::CUBE, &document.name, &format!("{count} objects"));
                let cameras: Vec<_> = template.cameras().collect();
                if !cameras.is_empty() {
                    part(ui, "Cameras");
                }
                for camera in cameras {
                    let lens = format!("{} mm", camera.focal_length);
                    line(ui, icons::CAMERA, &camera.name, &lens);
                }
                let scripts: Vec<_> = template.scripts().collect();
                if !scripts.is_empty() {
                    part(ui, "Scripts");
                }
                for (name, about) in scripts {
                    line(ui, icons::CODE, &format!("{name}.rs"), &about);
                }
            });
        });
    });
}

fn part(ui: &mut Ui, name: &str) {
    ui.add_space(12.0);
    ui.label(RichText::new(name).font(bold(12.0)).color(SOFT));
    ui.add_space(3.0);
}

fn line(ui: &mut Ui, icon: Icon, name: &str, about: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let square = Rect::from_center_size(pos2(rect.left() + 7.0, rect.center().y), vec2(13.0, 13.0));
    icon.paint(ui.painter(), square, SOFT);
    let name_at = Rect::from_min_max(
        pos2(rect.left() + 21.0, rect.top()),
        pos2(rect.left() + 122.0, rect.bottom()),
    );
    text_in(ui, name_at, Align::Min, name, font(12.5), TEXT);
    let about_at = rect.with_min_x(name_at.right() + 6.0);
    text_in(ui, about_at, Align::Min, about, font(12.0), DIM);
    response.on_hover_text(about);
}

/// The name, the folder and the buttons.
fn bottom(ui: &mut Ui, rect: Rect, project: &mut NewProject) -> Done {
    let round = egui::CornerRadius {
        sw: 5,
        se: 5,
        ..Default::default()
    };
    ui.painter().rect_filled(rect, round, STRIP);
    let line = Stroke::new(1.0, LINE);
    ui.painter().hline(rect.x_range(), rect.top(), line);
    inside(ui, rect.shrink2(vec2(MARGIN, 10.0)), |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        let mut done = Done {
            create: row(ui, "Name", |ui| name_field(ui, project)),
            ..Default::default()
        };
        done.create |= row(ui, "Location", |ui| {
            let gap = ui.spacing().item_spacing.x;
            let width = ui.available_width() - CHOOSE - gap;
            let field = text_field(ui, &mut project.folder, width);
            let button = egui::Button::new("Choose…").min_size(vec2(CHOOSE, 0.0));
            done.asks = ui.add(button).clicked();
            is_entered(ui, &field)
        });
        let file = project.free_file();
        let size = vec2(ui.available_width(), 28.0);
        let right = Layout::right_to_left(Align::Center);
        ui.allocate_ui_with_layout(size, right, |ui| {
            ui.spacing_mut().button_padding = vec2(12.0, 5.0);
            done.create |= main_button(ui, "Create", 90.0, file.is_ok());
            done.cancel = ui.button("Cancel").clicked();
            let room = ui.available_rect_before_wrap();
            let (text, color) = match &file {
                Ok(file) => (format!("Saved as {}", short(file)), SOFT),
                Err(problem) => ((*problem).into(), HALT),
            };
            let place = room.with_min_x(room.left() + NAMES + ui.spacing().item_spacing.x);
            text_in(ui, place, Align::Min, &text, font(12.5), color);
        });
        done
    })
}

fn row<R>(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(NAMES, 22.0), Sense::hover());
        text_in(ui, rect, Align::Min, name, font(13.0), TEXT);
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
        .margin(Margin::symmetric(6, 3))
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
        let file = folder.join("games/Moon Base/Moon Base.maximus");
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
        let file = folder.join("Next.maximus");
        let mut editor = Editor::new(None, None);
        run(&mut editor, Command::Add(Shape::Cube, None));
        editor.finish_frame(false);
        run(&mut editor, Command::NewProject);
        run(
            &mut editor,
            Command::CreateProject(file.clone(), &TEMPLATES[0]),
        );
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
        let file = project.file().unwrap();
        assert_eq!(project_file::location_of(&file), Some(folder.as_path()));
        assert!(file != folder.join(file.file_name().unwrap()));
        project.folder = "games".into();
        assert!(project.file().is_err());
        // It can also appear after it was typed. Then the open project stays.
        let mut editor = Editor::new(None, None);
        run(
            &mut editor,
            Command::CreateProject(taken.clone(), &TEMPLATES[0]),
        );
        assert!(editor.alert.is_some() && editor.path().is_none());
        assert_eq!(editor.new_project.as_ref().unwrap().name, "New Project");
        assert_eq!(std::fs::read(&taken).unwrap(), b"mine");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_arrow_keys_choose_a_template_while_the_name_is_typed() {
        let context = Context::default();
        crate::widgets::apply_style(&context);
        let folder = folder("new-template");
        let mut editor = Editor::new(None, None);
        editor.preferences.project_folder = Some(folder.clone());
        run(&mut editor, Command::NewProject);
        for _ in 0..2 {
            draw(&mut editor, &context, Vec::new());
        }
        let chosen = |editor: &Editor| editor.new_project.as_ref().unwrap().template;
        for (pressed, then) in [(Key::ArrowUp, 0), (Key::ArrowDown, 2), (Key::ArrowDown, 2)] {
            draw(&mut editor, &context, vec![key(pressed)]);
            assert_eq!(chosen(&editor), then, "{pressed:?}");
        }
        draw(&mut editor, &context, vec![Event::Text("Harbor".into())]);
        // Left and right move in the name.
        draw(&mut editor, &context, vec![key(Key::ArrowRight)]);
        assert_eq!(chosen(&editor), 2);
        draw(&mut editor, &context, vec![key(Key::Enter)]);
        assert!(editor.new_project.is_none());
        assert!(folder.join("Harbor/Harbor Files/soldier.glb").exists());
        assert!(editor.document.scripts.len() > 8 && !editor.is_unsaved());
        // It starts with the view that the template was made for.
        assert!(editor.camera.position.z > 6.0);

        // Its folder has to be new or empty.
        let mut project = NewProject::new(folder.display().to_string());
        std::fs::create_dir(folder.join("Mine")).unwrap();
        project.name = "Mine".into();
        assert!(project.free_file().is_ok());
        std::fs::write(folder.join("Mine").join("letter.txt"), "mine").unwrap();
        assert!(project.free_file().is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_arrow_keys_stay_in_the_templates() {
        let context = Context::default();
        crate::widgets::apply_style(&context);
        let mut editor = Editor::new(None, None);
        run(&mut editor, Command::NewProject);
        for _ in 0..2 {
            draw(&mut editor, &context, Vec::new());
        }
        context.memory_mut(|memory| memory.request_focus(tile_id(0)));
        draw(&mut editor, &context, Vec::new());
        for (pressed, then) in [
            (Key::ArrowRight, 1),
            (Key::ArrowDown, 3),
            (Key::ArrowLeft, 2),
            (Key::ArrowUp, 0),
        ] {
            draw(&mut editor, &context, vec![key(pressed)]);
            draw(&mut editor, &context, Vec::new());
            assert_eq!(editor.new_project.as_ref().unwrap().template, then);
            let focus = context.memory(|memory| memory.focused());
            assert_eq!(focus, Some(tile_id(then)), "{pressed:?}");
        }
    }
}
