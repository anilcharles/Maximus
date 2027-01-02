//! The start screen, the settings window, and questions to the user.

use std::{path::Path, time::SystemTime};

use egui::{
    Align, Color32, Frame, Id, Layout, Margin, Modal, Rect, ScrollArea, Sense, Stroke, Ui, Vec2,
    pos2, vec2,
};

use crate::{
    demo_ui::{demo_about, demo_command, demo_hint, demo_state},
    demos::V8,
    dlss,
    editor::{Command, Editor, Mode, Page, Request},
    editor_ui::{
        COMMAND, DRAWN_AT, DRAWN_AT_NEEDS, EXPLAINED, SHIFT, capitalized, example_picture,
        path_value, why_not,
    },
    icons, mcp,
    path_settings::{GROUPS, NEEDED, OPTIONS, PathSettings},
    pictures::home,
    scenes::{self, SCENES},
    settings::{PRESETS, Settings},
    technique_ui::{GROUPS as TECHNIQUE_GROUPS, NOT_TRACED},
    widgets::*,
};

/// Every key and mouse button. A name starting with ⌘ is shown as Ctrl where there is no such key.
/// The website's docs page is made from this list.
const CONTROLS: &[(&str, &[(&str, &str)])] = &[
    (
        "Editing",
        &[
            ("Q / W / E / R", "Select / move / rotate / scale"),
            (
                "T",
                "Measure: click two points, or drag from one to the other",
            ),
            ("Click", "Select"),
            (
                "Drag while sculpting terrain",
                "Shape it. Shift smooths, and ⌘ raises instead of lowering or the other way around",
            ),
            (
                "⌘ + click while flattening",
                "Take the height of that place",
            ),
            ("Alt + drag while sculpting", "Turn around the scene"),
            ("[ / ] while sculpting terrain", "Smaller or larger brush"),
            ("Shift or ⌘ + click", "Add to what is selected, or take out"),
            ("Shift + drag", "Select what has its middle in a box"),
            (
                "⌘ or Shift + click in the hierarchy",
                "Add one, or all up to there",
            ),
            ("⌘ A", "Select all"),
            (
                "Drag an arrow, a ring or a box",
                "Move, rotate or scale along one axis",
            ),
            ("Drag the middle", "Move freely, or scale all sides"),
            (
                "⌘ while dragging",
                "Snap to steps, or not if snapping is on",
            ),
            (
                "Esc",
                "Put back what is dragged or shaped, stop sculpting, clear what is measured, end a box, stop piloting, or select nothing",
            ),
            (
                "Click the right mouse button",
                "Open the menu of what is under it",
            ),
            ("⌘ D", "Duplicate"),
            ("Delete", "Delete"),
            ("F2, or double click in the hierarchy", "Rename"),
            ("Double click the tab of a scene", "Rename it"),
            ("⇧ ⌘ N", "Add a scene to the project"),
            ("Drag onto a folder", "Move into it"),
            ("H", "Hide or show"),
            (
                "Drop a file on the window",
                "Import a 3D model, an HDRI, an image, a sound or a script, or open a project",
            ),
            ("⌘ Z / ⇧ ⌘ Z", "Undo / redo"),
            ("Drag a value, or click it", "Change it, or type a number"),
            ("Shift while dragging a value", "Small steps"),
            ("↑ / ↓ in a value", "A step more / less"),
        ],
    ),
    (
        "Editing a mesh",
        &[
            ("Tab", "Start and stop"),
            ("Double click an object", "Start"),
            ("1 / 2 / 3", "Points / edges / faces"),
            ("⇧ click", "Select more, or less"),
            ("Double click an edge", "Select the whole line of edges"),
            ("⌘ A", "Select everything"),
            ("Drag with Q, or ⇧ and drag", "Select with a box"),
            ("Alt and drag with Q", "Turn around the scene"),
            ("⇧ and drag an arrow", "Pull new faces out"),
            ("⇧ E", "Extrude, then move and click"),
            ("I", "Inset, then move and click"),
            ("B", "Bevel, then move and click"),
            ("C", "Cut around the mesh, at the edge you click"),
            ("Click, or Enter", "Keep what a tool is doing"),
            ("Right click, or Esc", "Take it back"),
            ("J / M", "Connect / merge points"),
            (
                "Delete",
                "Delete the selected faces, or those at the selected points and edges",
            ),
            ("F", "Focus on what is selected"),
            ("Esc", "Select nothing, then stop"),
        ],
    ),
    (
        "Looking around",
        &[
            (
                "Hold the right mouse button",
                "Fly with the mouse and W A S D",
            ),
            (
                "Hold W A S D",
                "Move without the mouse, except while editing a mesh",
            ),
            ("Mouse wheel while flying", "Faster or slower from now on"),
            ("Q / E while flying", "Down / up"),
            ("Shift while flying", "Faster"),
            ("Drag, or two fingers", "Turn around the scene"),
            ("Middle mouse, or Shift + two fingers", "Move the view"),
            ("Mouse wheel, or pinch", "Closer or further away"),
            (
                "The speed above the viewport",
                "How fast W A S D and scrolling move the view",
            ),
            ("F", "Focus on what is selected, or on everything"),
        ],
    ),
    (
        "Cameras and pictures",
        &[
            ("⇧ ⌘ P", "Pilot the selected camera, or stop"),
            ("Esc", "Stop piloting"),
            ("F9", "Take a screenshot of the viewport"),
        ],
    ),
    (
        "Playing",
        &[
            ("F5", "Play"),
            ("⇧ F5", "Play in the full window"),
            (
                "Click the viewport",
                "Play with the mouse, if the scripts use it",
            ),
            (
                "Esc",
                "Give the mouse back, then stop. In the full window, stop at once. With a pause menu, open that first",
            ),
            (
                "Other keys",
                "For the scripts of the scene, if it has any. Without any:",
            ),
            ("P in the full window", "Next quality"),
            (
                "1 to 9 and 0 in the full window",
                "Switch a technique on or off",
            ),
            (
                "M in the full window",
                "Next of Realtime, Path Traced and Static",
            ),
        ],
    ),
    (
        "Player",
        &[
            ("W A S D, or the arrow keys", "Walk"),
            ("Shift", "Run"),
            ("Space", "Jump"),
            ("Mouse", "Look around"),
        ],
    ),
    (
        "Player with a controller",
        &[
            ("Left stick / right stick", "Walk / look around"),
            (
                "Press the left stick",
                "Run, until it is let go to the middle",
            ),
            ("A, or the cross", "Jump"),
            (
                "Start, in an exported game",
                "Open the menu. The stick, A and B work in it",
            ),
        ],
    ),
    (
        "Code",
        &[
            ("Double click a file in Assets", "Open it"),
            ("⌘ Z / ⇧ ⌘ Z", "Undo / redo what was typed"),
            ("Tab", "Move to the right"),
        ],
    ),
    (
        "Screens",
        &[
            ("Double click a screen in Assets", "Open it"),
            ("Alt + click a part", "Select the panel around it"),
            ("Esc", "The same, and then nothing"),
            ("Arrow keys / with Shift", "Move the part by 1 / by 10"),
            ("Alt while resizing", "Change both sides"),
            (
                "⌘ C / ⌘ X / ⌘ V / ⌘ D",
                "Copy / cut / paste / duplicate a part",
            ),
            ("Arrow keys and Enter, in Try", "Choose and press buttons"),
        ],
    ),
    (
        "Menus in a game",
        &[
            (
                "Arrow keys or W A S D",
                "Choose a button, or change a slider",
            ),
            ("Enter or Space", "Press it"),
            ("Esc", "Open the pause menu, or close a screen"),
        ],
    ),
    (
        "Animation",
        &[
            ("K", "Add a key for the selected object"),
            ("Space", "Preview the clip, or stop there"),
            ("← / →", "A step back / forward"),
            (", / .", "Previous / next key"),
            ("Drag a key, or a box around several", "Move / select keys"),
            ("⌘ while dragging a key", "Place it between steps"),
            ("⇧ click", "Select more keys"),
            ("⌘ D / Delete", "Duplicate / delete the selected keys"),
            ("Pinch, or ⌘ mouse wheel", "Show more or less of the time"),
        ],
    ),
    (
        "Material Editor",
        &[
            ("Right click", "Search for a node to add, or change one"),
            (
                "Hold the key of a node and click",
                "Add the node with that key",
            ),
            ("Drag from a pin", "Connect, or add a node that fits"),
            ("⌘ + drag from an input", "Move the end of a wire"),
            ("Alt + click a pin or a wire", "Disconnect"),
            ("Drag a node, or a box", "Move / select nodes"),
            ("Drag / click a value in a node", "Change it / type it"),
            ("Shift or ⌘ + click", "Select more nodes"),
            ("⌘ C / ⌘ X / ⌘ V", "Copy / cut / paste nodes"),
            ("C", "Put a comment around the selected nodes"),
            ("F2, or double click a node", "Give it a name"),
            ("Double click a wire", "Add a point to bend it"),
            (
                "Drag with the right or middle mouse button",
                "Move the view",
            ),
            ("Mouse wheel, or pinch", "Closer or further away"),
            ("F", "Show what is selected, or everything"),
            ("Enter", "Apply"),
            ("⇧ ⌘ I", "Import an image"),
        ],
    ),
    (
        "Sound Cue and synth",
        &[
            ("Enter", "Play it, or stop it"),
            ("Right click", "Search for a node to add, or change one"),
            ("Drag from a pin", "Connect, or add a node that fits"),
            ("Drop a wire on a node", "Add an input to it"),
            ("⌘ + drag from an input", "Move the end of a wire"),
            ("Alt + click a pin or a wire", "Disconnect"),
            ("Drag / click a value in a node", "Change it / type it"),
            ("⌘ C / ⌘ X / ⌘ V", "Copy / cut / paste nodes"),
            ("C", "Put a comment around the selected nodes"),
            ("F2, or double click a node", "Give it a name"),
            ("Double click a cue in a node", "Open it"),
            ("F", "Show what is selected, or everything"),
        ],
    ),
    (
        "Music",
        &[
            ("Enter", "Play it, or stop it"),
            ("Click the play button of a section", "Go there on the beat"),
            (
                "Click a loop, a layer or a section",
                "Change it in the details",
            ),
            ("Drop a sound on a place", "Play it there"),
            ("F2", "Give what is selected another name"),
            ("Delete", "Take away what is selected"),
            ("Esc", "Select nothing"),
        ],
    ),
    (
        "Files and windows",
        &[
            ("⌘ N / ⌘ O", "New / open"),
            ("⌘ S / ⇧ ⌘ S", "Save / save as"),
            ("⌘ ,", "Settings"),
            ("⌘ K", "Find an object, a command or a technique"),
            ("⌘ B", "Fold the panel at the bottom, or open it"),
            ("⇧ ⌘ B", "Open or close the panel where AI agents run"),
            ("F11", "Fullscreen"),
            ("⌘ + / ⌘ - / ⌘ 0", "Larger / smaller / normal text"),
            ("⌘ Q", "Quit"),
        ],
    ),
];

impl Editor {
    pub fn start_screen(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 0.0, PANEL);
        let side = rect.with_max_x(rect.left() + 232.0);
        ui.painter().rect_filled(side, 0.0, STRIP);
        let line = Stroke::new(1.0, LINE);
        ui.painter().vline(side.right(), side.y_range(), line);
        inside(ui, side.shrink2(vec2(16.0, 24.0)), |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let width = ui.available_width();
            let (name, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
            logo(ui, Rect::from_min_size(name.min, Vec2::splat(30.0)));
            let place = name.with_min_x(name.left() + 40.0);
            text_in(ui, place, Align::Min, "Maximus", name_font(20.0), BRIGHT);
            ui.add_space(10.0);
            if wide_button(ui, icons::PLUS, "New Project…", true, width).clicked() {
                self.commands.push(Command::NewProject);
            }
            if wide_button(ui, icons::FOLDER, "Open Project…", false, width).clicked() {
                self.commands.push(Command::Open);
            }
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                for (icon, name, command) in [
                    (icons::CLOSE, "Quit", Command::Quit),
                    (icons::GEAR, "Settings", Command::ShowSettings(Page::Render)),
                ] {
                    let row = Row {
                        icon: Some(icon),
                        text: name,
                        ..Row::default()
                    };
                    if row.show(ui, 26.0, 0.0).clicked() {
                        self.commands.push(command);
                    }
                }
                self.update_row(ui);
            });
        });
        let pane = rect
            .with_min_x(side.right() + 1.0)
            .shrink2(vec2(32.0, 26.0));
        let pane = pane.with_max_x(pane.right().min(pane.left() + 1240.0));
        inside(ui, pane, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                self.unsaved_work(ui);
                self.recent_scenes(ui);
                ui.add_space(28.0);
                heading(ui, "Examples");
                self.examples(ui);
            });
        });
    }

    /// What was not saved when an earlier Maximus stopped.
    fn unsaved_work(&mut self, ui: &mut Ui) {
        if self.recovery.found.is_empty() {
            return;
        }
        heading(ui, "Unsaved work");
        ui.label(soft("Maximus stopped before this was saved."));
        ui.add_space(6.0);
        for found in &self.recovery.found {
            let width = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
            let (line, inner) = (Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
            ui.painter().rect(rect, 3.0, STRIP, line, inner);
            let rect = rect.shrink2(vec2(10.0, 6.0));
            let buttons = rect.with_min_x((rect.right() - 210.0).max(rect.left()));
            let text = rect.with_max_x(buttons.left() - 10.0);
            let square = pos2(text.left() + 8.0, text.center().y);
            let square = Rect::from_center_size(square, Vec2::splat(16.0));
            icons::FILE.paint(ui.painter(), square, BRIGHT);
            let middle = text.left() + text.width() * 0.55;
            let name = text
                .with_min_x(text.left() + 24.0)
                .with_max_x(middle - 10.0);
            text_in(ui, name, Align::Min, &found.name(), font(13.0), BRIGHT);
            let time = text.with_min_x(middle);
            text_in(ui, time, Align::Min, &ago(found.changed), font(13.0), SOFT);
            inside(ui, buttons, |ui| {
                ui.horizontal(|ui| {
                    if wide_button(ui, icons::FOLDER, "Recover", true, 96.0).clicked() {
                        self.commands.push(Command::Recover(found.scene.clone()));
                    }
                    // It can't be undone, so it takes two clicks.
                    let asked = Id::unique(("drop", &found.scene));
                    let is_asked = ui.data(|data| data.get_temp(asked).unwrap_or(false));
                    let text = if is_asked { "Really delete" } else { "Delete" };
                    let button = ui.button(text);
                    if button.clicked() && is_asked {
                        self.commands
                            .push(Command::DropRecovered(found.scene.clone()));
                    } else if button.clicked() || is_asked && button.clicked_elsewhere() {
                        ui.data_mut(|data| data.insert_temp(asked, !is_asked));
                    }
                });
            });
            ui.add_space(6.0);
        }
        ui.add_space(22.0);
    }

    fn recent_scenes(&mut self, ui: &mut Ui) {
        heading(ui, "Recent projects");
        ui.spacing_mut().item_spacing.y = 0.0;
        let columns = |rect: Rect| {
            let rect = rect.shrink2(vec2(10.0, 0.0));
            let [first, second] = [0.35, 0.86].map(|part| rect.left() + rect.width() * part);
            [
                rect.with_max_x(first - 10.0),
                rect.with_min_x(first).with_max_x(second - 10.0),
                rect.with_min_x(second),
            ]
        };
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
        for (place, name) in columns(rect).into_iter().zip(["Name", "Place", "Changed"]) {
            text_in(ui, place, Align::Min, name, font(SMALL), SOFT);
        }
        let line = Stroke::new(1.0, LINE);
        ui.painter().hline(rect.x_range(), rect.bottom(), line);
        let mut any = false;
        for path in &self.preferences.recent {
            // One that was moved or deleted can't be opened.
            let Ok(changed) = path.metadata().and_then(|file| file.modified()) else {
                continue;
            };
            any = true;
            let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
            let lit = response.hovered() || response.has_focus();
            let (text, small) = if lit {
                (Color32::WHITE, ON_SELECTED)
            } else {
                (BRIGHT, SOFT)
            };
            if lit {
                ui.painter().rect_filled(rect, 0.0, SELECTED);
            }
            let [name, place, time] = columns(rect);
            let middle = pos2(name.left() + 8.0, name.center().y);
            let square = Rect::from_center_size(middle, Vec2::splat(16.0));
            icons::FILE.paint(ui.painter(), square, text);
            let title = path.file_stem().unwrap_or_default().to_string_lossy();
            let name = name.with_min_x(name.left() + 24.0);
            text_in(ui, name, Align::Min, &title, font(13.0), text);
            text_in(ui, place, Align::Min, &short(path), font(13.0), small);
            text_in(ui, time, Align::Min, &ago(changed), font(13.0), small);
            if response.clicked() {
                self.commands.push(Command::OpenFile(path.clone()));
            }
        }
        if !any {
            ui.add_space(10.0);
            ui.label(soft("Projects that you save or open are listed here."));
        }
    }

    fn examples(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.x = 10.0;
        // Three side by side, or fewer in a small window.
        let room = ui.available_width();
        let columns = ((room + 10.0) / 230.0).floor().clamp(1.0, 3.0);
        let width = ((room - 10.0 * (columns - 1.0)) / columns).floor();
        let height = (width * 10.0 / 16.0).round();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            let mut card = |id, about: &str| {
                let size = vec2(width, height + 42.0);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                let picture = rect.with_max_y(rect.top() + height);
                example_picture(ui, id, picture);
                if response.hovered() || response.has_focus() {
                    let stroke = Stroke::new(1.5, FOCUS);
                    let outside = egui::StrokeKind::Outside;
                    ui.painter().rect_stroke(picture, 2.0, stroke, outside);
                }
                let line = |top: f32| {
                    Rect::from_min_size(
                        pos2(rect.left(), rect.top() + height + top),
                        vec2(width, 18.0),
                    )
                };
                let name = scenes::title(id);
                text_in(ui, line(5.0), Align::Min, &name, bold(13.0), BRIGHT);
                text_in(ui, line(23.0), Align::Min, about, font(SMALL), SOFT);
                if id == V8.id {
                    demo_state(ui, &self.demos, picture);
                }
                response
            };
            let about = demo_about(&self.demos);
            if card(V8.id, &about)
                .on_hover_text(demo_hint(&self.demos))
                .clicked()
            {
                self.commands.push(demo_command(&self.demos));
            }
            for (id, about, _) in SCENES {
                if card(id, about).on_hover_text(about).clicked() {
                    self.commands.push(Command::OpenExample(id));
                }
            }
            // In the place that is left in the last row.
            first_keys(ui, vec2(width, height + 42.0));
        });
    }

    pub fn settings_window(&mut self, ctx: &egui::Context) {
        let Some(page) = self.settings_page else {
            return;
        };
        let window = ctx.content_rect().size();
        let size = vec2(880.0, 600.0).min(window - vec2(48.0, 48.0));
        let modal = Modal::new(Id::unique("settings"))
            .backdrop_color(Color32::from_black_alpha(150))
            .frame(window_frame())
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let title = rect.with_max_y(rect.top() + 30.0);
                let foot = rect.with_min_y(rect.bottom() - 46.0);
                let left = rect
                    .with_max_x(rect.left() + 168.0)
                    .with_min_y(title.bottom())
                    .with_max_y(foot.top());
                let main = left.with_min_x(left.right() + 1.0).with_max_x(rect.right());
                let painter = ui.painter();
                painter.rect_filled(title, 5.0, STRIP);
                painter.rect_filled(foot, 5.0, STRIP);
                painter.rect_filled(left, 0.0, STRIP);
                let line = Stroke::new(1.0, LINE);
                painter.vline(left.right(), left.y_range(), line);
                painter.hline(foot.x_range(), foot.top(), line);
                let name = title.shrink2(vec2(12.0, 0.0));
                text_in(ui, name, Align::Min, "Settings", bold(13.0), BRIGHT);
                let close = close_button(ui, title);
                inside(ui, left.shrink2(vec2(0.0, 6.0)), |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (name, other) in [
                        ("Render", Page::Render),
                        ("Path Tracing", Page::PathTracing),
                        ("Keys and Mouse", Page::Controls),
                        ("AI Tools", Page::AiTools),
                        ("Updates", Page::Updates),
                    ] {
                        let row = Row {
                            text: name,
                            selected: page == other,
                            ..Row::default()
                        };
                        if row.show(ui, 26.0, 4.0).clicked() {
                            self.settings_page = Some(other);
                        }
                    }
                });
                match page {
                    Page::Render => self.render_page(ui, main),
                    Page::PathTracing => self.path_page(ui, main),
                    Page::Controls => controls_page(ui, main),
                    Page::AiTools => self.ai_tools_page(ui, main),
                    Page::Updates => self.updates_page(ui, main),
                }
                close
                    | inside(ui, foot.shrink2(vec2(12.0, 9.0)), |ui| {
                        ui.spacing_mut().button_padding = vec2(12.0, 5.0);
                        ui.horizontal_centered(|ui| {
                            if page == Page::Render && ui.button("Reset to High").clicked() {
                                self.settings = Settings::default();
                                self.set_mode(Mode::Realtime);
                            }
                            if page == Page::PathTracing
                                && ui.button("Reset to usual values").clicked()
                            {
                                self.path_settings = PathSettings::default();
                            }
                            let right = Layout::right_to_left(Align::Center);
                            ui.with_layout(right, |ui| ui.button("Close").clicked())
                                .inner
                        })
                        .inner
                    })
            });
        let is_front = self.alert.is_none() && self.updates.window.is_none();
        if modal.inner || modal.should_close() && is_front {
            self.settings_page = None;
        }
    }

    fn render_page(&mut self, ui: &mut Ui, rect: Rect) {
        let about = rect.with_min_y(rect.bottom() - 76.0);
        inside(
            ui,
            rect.with_max_y(about.top()).shrink2(vec2(12.0, 10.0)),
            |ui| {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let used = !self.is_path_tracing();
                    self.option_if(ui, used, 0, |editor, ui| {
                        setting_name(ui, "Quality");
                        let names: Vec<_> =
                            PRESETS.iter().map(|(name, _)| capitalized(name)).collect();
                        let names: Vec<_> = names.iter().map(String::as_str).collect();
                        let current = editor.settings.preset();
                        let current = PRESETS.iter().position(|(name, _)| Some(*name) == current);
                        if let Some(clicked) = choices(ui, &names, current) {
                            editor.settings.choose(PRESETS[clicked].0);
                        }
                        if current.is_none() {
                            ui.add_space(8.0);
                            ui.label(soft("Custom"));
                        }
                    });
                    self.option(ui, 1, |editor, ui| {
                        setting_name(ui, "Mode");
                        editor.mode_buttons(ui);
                    });
                    let is_free = used && !self.uses_dlss();
                    self.option_if(ui, is_free, 2, |editor, ui| {
                        setting_name(ui, "Resolution");
                        ui.allocate_ui(vec2(330.0, 22.0), |ui| editor.scale(ui));
                    });
                    for (title, names) in TECHNIQUE_GROUPS {
                        ui.add_space(12.0);
                        group_heading(ui, title);
                        for (index, technique) in EXPLAINED.iter().enumerate() {
                            if !names.contains(&technique.name) {
                                continue;
                            }
                            let used = self.is_used(technique.name);
                            self.option_if(ui, used, index + 3, |editor, ui| {
                                let mut on = editor.has(technique.name);
                                let start = ui.cursor().left();
                                let can = editor.can(technique.name);
                                let shown = ui
                                    .add_enabled_ui(can, |ui| check(ui, &mut on, technique.title));
                                let why = if can {
                                    NOT_TRACED
                                } else {
                                    why_not(technique.name)
                                };
                                let response = shown.inner.on_disabled_hover_text(why);
                                if response.changed() {
                                    editor.settings.switch(technique.name, on);
                                }
                                ui.add_space(start + 176.0 - ui.cursor().left());
                                ui.label(soft(technique.about));
                            });
                            if technique.name == "upscaling" {
                                let used = used && self.settings.has("upscaling");
                                self.option_if(ui, used, 2, |editor, ui| {
                                    ui.add_space(20.0);
                                    setting_name(ui, "Drawn at");
                                    ui.allocate_ui(vec2(330.0, 22.0), |ui| editor.scale(ui));
                                });
                            }
                        }
                    }
                });
            },
        );
        let (title, first, more) = explanation(self.explained);
        explain(ui, about, title, first, &more);
    }

    fn path_page(&mut self, ui: &mut Ui, rect: Rect) {
        let about = rect.with_min_y(rect.bottom() - 76.0);
        let list = rect.with_max_y(about.top()).shrink2(vec2(12.0, 10.0));
        // The rows of the other page have numbers too.
        self.explained = self.explained.min(OPTIONS.len() - 1);
        inside(ui, list, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (place, group) in GROUPS.into_iter().enumerate() {
                    if place > 0 {
                        ui.add_space(12.0);
                    }
                    group_heading(ui, group);
                    for (index, option) in OPTIONS.iter().enumerate() {
                        if option.group != group {
                            continue;
                        }
                        let used = (option.used)(self.path_settings);
                        self.option_if(ui, used, index, |editor, ui| {
                            setting_name(ui, option.name);
                            ui.allocate_ui(vec2(330.0, 22.0), |ui| {
                                path_value(ui, option, &mut editor.path_settings, &editor.devices);
                            });
                            if option.is_changed(editor.path_settings)
                                && icon_button(
                                    ui,
                                    icons::BACK,
                                    "Back to the usual value",
                                    Look::Plain,
                                    true,
                                )
                                .clicked()
                            {
                                option.put_back(&mut editor.path_settings);
                            }
                        });
                        self.path_help(ui, option);
                    }
                }
                ui.add_space(12.0);
                ui.label(soft(match self.can_path_trace {
                    true => "These change the picture while Mode is set to Path Traced.",
                    false => NEEDED,
                }));
            });
        });
        let option = &OPTIONS[self.explained];
        explain(ui, about, option.name, option.about, option.more);
    }

    fn ai_tools_page(&mut self, ui: &mut Ui, rect: Rect) {
        let settings = &mut self.ai_tools;
        inside(ui, rect.shrink2(vec2(20.0, 12.0)), |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.spacing_mut().button_padding = vec2(12.0, 5.0);
            check(ui, &mut settings.on, "Let AI tools use the editor");
            ui.label(soft(
                "For AI tools outside of Maximus: those in the Agents panel connect by themselves. An AI tool such as Claude Code can then look at the open scene, change it, model \
                 objects, make materials, write and run its code, play it, import models, images, HDRIs and sounds, take pictures, render from \
                 cameras, change how the scene is drawn, and open and save scenes. You see what it \
                 changes, and can undo its changes to the objects, materials, sounds and code of a scene. Only programs on this computer that \
                 have the key can connect.",
            ));
            ui.add_space(14.0);
            let (address, key) = match &settings.state {
                mcp::State::Off => return,
                mcp::State::Failed(error) => {
                    ui.label(egui::RichText::new(error).color(HALT));
                    ui.add_space(6.0);
                    port(ui, &mut settings.port);
                    if ui.button("Try Again").clicked() {
                        settings.attempt += 1;
                    }
                    return;
                }
                mcp::State::On { address, key } => (address, key),
            };
            heading(ui, "Claude Code");
            ui.label(soft(
                "Paste this command in a terminal once. It has the key in it.",
            ));
            if ui.button("Copy Command").clicked() {
                ui.copy_text(mcp::claude_command(address, key));
            }
            ui.add_space(14.0);
            heading(ui, "Other tools");
            ui.label(soft(
                "Any tool that speaks MCP over HTTP works. Most read these settings from a file.",
            ));
            if ui.button("Copy Settings").clicked() {
                ui.copy_text(mcp::settings_text(address, key));
            }
            ui.add_space(14.0);
            heading(ui, "Connection");
            ui.horizontal(|ui| {
                setting_name(ui, "Address");
                ui.label(address);
            });
            ui.spacing_mut().button_padding.y = 2.0;
            port(ui, &mut settings.port);
            ui.horizontal(|ui| {
                setting_name(ui, "Key");
                if ui.button("Make a New Key").clicked() {
                    settings.new_key = true;
                    settings.attempt += 1;
                }
                ui.label(soft("Connected tools need the new one."));
            });
        });
    }

    /// A row of the settings, which is explained below them while the mouse is on it.
    fn option(&mut self, ui: &mut Ui, index: usize, content: impl FnOnce(&mut Self, &mut Ui)) {
        let size = vec2(ui.available_width(), 26.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        if response.contains_pointer() {
            self.explained = index;
        }
        if self.explained == index {
            ui.painter()
                .rect_filled(rect, 3.0, Color32::from_rgb(42, 44, 47));
        }
        inside(ui, rect.shrink2(vec2(8.0, 0.0)), |ui| {
            ui.horizontal_centered(|ui| content(self, ui));
        });
    }

    /// The same, but grayed out if it does nothing in this mode.
    fn option_if(
        &mut self,
        ui: &mut Ui,
        used: bool,
        index: usize,
        content: impl FnOnce(&mut Self, &mut Ui),
    ) {
        self.option(ui, index, |editor, ui| {
            if !used {
                ui.disable();
            }
            content(editor, ui);
        });
    }

    pub fn dialogs(&mut self, ctx: &egui::Context) -> Option<Request> {
        if self.show_about {
            let modal = Modal::new(Id::unique("about"))
                .frame(dialog_frame())
                .show(ctx, |ui| {
                    ui.set_width(300.0);
                    let (rect, _) = ui.allocate_exact_size(vec2(300.0, 44.0), Sense::hover());
                    logo(ui, Rect::from_min_size(rect.min, Vec2::splat(44.0)));
                    let text = rect.with_min_x(rect.left() + 56.0);
                    let (top, bottom) = text.split_top_bottom_at_fraction(0.55);
                    text_in(ui, top, Align::Min, "Maximus", name_font(18.0), BRIGHT);
                    let version = concat!("Version ", env!("CARGO_PKG_VERSION"));
                    text_in(ui, bottom, Align::Min, version, font(SMALL), SOFT);
                    ui.add_space(8.0);
                    ui.label("An open-source game engine, written in Rust.");
                    ui.label(soft("Maximus is under the MIT License."));
                    ui.label(soft(
                        "The fonts Lato and Poppins are under the SIL Open Font License, Hack and \
                         DejaVu Sans Mono under the Bitstream Vera and MIT Licenses.",
                    ));
                    if dlss::IS_BUILT_IN {
                        ui.label(soft(
                            "This program contains NVIDIA DLSS. NVIDIA, GeForce RTX and NVIDIA DLSS are \
                             trademarks and/or registered trademarks of NVIDIA Corporation in the \
                             U.S. and other countries. © NVIDIA Corporation. All rights reserved.",
                        ));
                    }
                    ui.add_space(8.0);
                    ui.button("Close").clicked()
                });
            self.show_about = !(modal.inner || modal.should_close());
        }
        if let Some(text) = &self.alert {
            let modal = Modal::new(Id::unique("alert"))
                .frame(dialog_frame())
                .show(ctx, |ui| {
                    ui.set_max_width(380.0);
                    ui.label(text);
                    ui.add_space(10.0);
                    ui.button("OK").clicked()
                });
            if modal.inner || modal.should_close() {
                self.alert = None;
            }
            return None;
        }
        if let Some(window) = &self.file_window {
            let what = window.title();
            let modal = Modal::new(Id::unique("file"))
                .frame(dialog_frame())
                .show(ctx, |ui| {
                    ui.set_width(300.0);
                    heading(ui, what);
                    ui.label(soft("The editor waits for the window that asks for it."));
                    ui.add_space(10.0);
                    ui.button("Cancel").clicked()
                });
            if modal.inner {
                // The window may stay open, but what is chosen there does nothing any more.
                self.file_window = None;
            }
            return self.check_file_window();
        }
        self.new_project_dialog(ctx);
        self.export_dialog(ctx);
        self.closing_dialog(ctx);
        self.shader_window(ctx);
        self.delete_scene_dialog(ctx);
        self.end_agent_dialog(ctx);
        self.waiting.as_ref()?;
        let question = format!("Save the changes to {}?", self.name());
        let modal = Modal::new(Id::unique("unsaved"))
            .frame(dialog_frame())
            .show(ctx, |ui| {
                ui.set_width(340.0);
                heading(ui, &question);
                ui.label(soft("Without saving, they are lost."));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let save = wide_button(ui, icons::SAVE, "Save", true, 90.0);
                    let save = save.clicked().then_some(Some(true));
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

    /// True while keys belong to a window in front of the editor.
    pub fn is_asking(&self) -> bool {
        self.waiting.is_some()
            || self.new_project.is_some()
            || self.export_window.is_some()
            || self.file_window.is_some()
            || self.alert.is_some()
            || self.show_about
            || self.settings_page.is_some()
            || self.updates.window.is_some()
            || self.materials.closing.is_some()
            || self.agents.closing.is_some()
            || self.agents.leaving.is_some()
            || self.scenes.deleting.is_some()
            || self.pictures.screen.is_some()
            || self.finder.is_some()
    }
}

/// The keys and mouse buttons to start with, on the start screen.
fn first_keys(ui: &mut Ui, size: Vec2) {
    let find = format!("{COMMAND}K");
    let keys = [
        ("Move around", "W A S D, right mouse"),
        ("Move, rotate, scale", "W  E  R"),
        ("Focus on selected", "F"),
        ("Find anything", &find),
        ("Play and stop", "F5, Esc"),
    ];
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    // As high as the pictures next to it, if it all fits.
    let rect = rect.with_max_y(rect.bottom() - 42.0);
    let rect = rect.with_max_y(rect.bottom().max(rect.top() + 150.0));
    let (line, inside) = (Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
    ui.painter().rect(rect, 3.0, STRIP, line, inside);
    let inner = rect.shrink2(vec2(14.0, 8.0));
    let height = (inner.height() / 6.0).min(26.0);
    let row = |number: usize| {
        let top = inner.top() + height * number as f32;
        Rect::from_min_size(pos2(inner.left(), top), vec2(inner.width(), height))
    };
    let title = "Keys in the editor";
    text_in(ui, row(0), Align::Min, title, bold(NORMAL), BRIGHT);
    for (number, (about, keys)) in keys.into_iter().enumerate() {
        let row = row(number + 1);
        text_in(ui, row, Align::Max, keys, font(SMALL), TEXT);
        let room = ui.painter().layout_no_wrap(keys.into(), font(SMALL), TEXT);
        let row = row.with_max_x(row.right() - room.size().x - 8.0);
        text_in(ui, row, Align::Min, about, font(SMALL), SOFT);
    }
}

pub fn dialog_frame() -> Frame {
    window_frame().inner_margin(Margin::same(16))
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(bold(14.0)).color(BRIGHT));
    ui.add_space(4.0);
}

pub fn setting_name(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(174.0, 22.0), Sense::hover());
    text_in(ui, rect, Align::Min, text, font(13.0), TEXT);
}

fn port(ui: &mut Ui, port: &mut u16) {
    ui.horizontal(|ui| {
        setting_name(ui, "Port");
        // Only typed, because every number on the way would start the server again.
        let field = egui::DragValue::new(port)
            .speed(0.0)
            .range(1024..=65535)
            .update_while_editing(false);
        ui.add(field).on_hover_text("Click and type");
    });
}

pub fn group_heading(ui: &mut Ui, title: &str) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
    let rect = rect.shrink2(vec2(8.0, 0.0));
    text_in(ui, rect, Align::Min, title, bold(13.0), BRIGHT);
    let line = Stroke::new(1.0, LINE);
    ui.painter().hline(rect.x_range(), rect.bottom(), line);
    ui.add_space(3.0);
}

/// The text below the settings.
pub fn explain(ui: &mut Ui, rect: Rect, title: &str, first: &str, more: &str) {
    ui.painter()
        .rect_filled(rect, 0.0, Color32::from_rgb(31, 33, 35));
    let line = Stroke::new(1.0, LINE);
    ui.painter().hline(rect.x_range(), rect.top(), line);
    inside(ui, rect.shrink2(vec2(20.0, 9.0)), |ui| {
        let mut job = egui::text::LayoutJob::default();
        for (text, font, color) in [
            (format!("{title}.  "), bold(13.0), BRIGHT),
            (format!("{first} "), font(13.0), TEXT),
            (more.into(), font(13.0), SOFT),
        ] {
            job.append(&text, 0.0, egui::TextFormat::simple(font, color));
        }
        ui.label(job);
    });
}

fn controls_page(ui: &mut Ui, rect: Rect) {
    inside(ui, rect.shrink2(vec2(20.0, 12.0)), |ui| {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (title, controls) in CONTROLS {
                heading(ui, title);
                for (keys, what) in *controls {
                    let size = vec2(ui.available_width(), 24.0);
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    let (left, right) = rect.split_left_right_at_x(rect.left() + 260.0);
                    let keys = keys.replace("⌘ ", COMMAND).replace("⇧ ", SHIFT);
                    text_in(ui, left, Align::Min, &keys, font(13.0), BRIGHT);
                    text_in(ui, right, Align::Min, what, font(13.0), SOFT);
                }
                ui.add_space(14.0);
            }
        });
    });
}

/// The name of a setting, what it does, and more about it.
fn explanation(index: usize) -> (&'static str, &'static str, String) {
    let (title, first, more) = match index {
        0 => (
            "Quality",
            "Ready-made choices, from the fastest to the best looking.",
            "Changing an option below makes it Custom.",
        ),
        1 => (
            "Mode",
            "Realtime is for working and playing.",
            "Path Traced follows light, and gets better while nothing moves. It only uses Sun, Lamps, \
             Sky, Automatic Exposure and Film Look. Static looks like Realtime, but pauses the \
             game and hardly uses the graphics card until something changes.",
        ),
        2 => (
            "Resolution",
            "How large the picture is drawn before Upscaling enlarges it, in percent of the final width and height.",
            if dlss::IS_BUILT_IN {
                "Only used with Upscaling, which still gives a sharp picture at a lower size. With DLSS on in the \
                 Render tab, its mode sets the size."
            } else {
                "Only used with Upscaling, which still gives a sharp picture at a lower size."
            },
        ),
        _ => {
            let technique = &EXPLAINED[index - 3];
            let with = PRESETS.iter().filter(|(name, _)| {
                Settings::parse(name).is_ok_and(|preset| preset.has(technique.name))
            });
            let names: Vec<_> = with.map(|(name, _)| capitalized(name)).collect();
            let names = match names.len() == PRESETS.len() {
                true => "every preset".into(),
                false => names.join(", "),
            };
            let on = match names.is_empty() {
                true => "Off in every preset".into(),
                false => format!("On in {names}"),
            };
            let more = format!("{on}. On the command line: {}.", technique.name);
            return (technique.title, technique.more, more);
        }
    };
    (title, first, more.into())
}

/// A path that starts with ~ if it is in the home folder.
pub fn short(path: &Path) -> String {
    match home().and_then(|home| path.strip_prefix(home).ok().map(Path::to_owned)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

pub fn ago(time: SystemTime) -> String {
    let minutes = time.elapsed().map_or(0, |passed| passed.as_secs() / 60);
    let (number, name) = match minutes {
        0 => return "Just now".into(),
        1..60 => (minutes, "minute"),
        60..1440 => (minutes / 60, "hour"),
        1440..43200 => (minutes / 1440, "day"),
        43200..525_600 => (minutes / 43200, "month"),
        _ => (minutes / 525_600, "year"),
    };
    let end = if number == 1 { "" } else { "s" };
    format!("{number} {name}{end} ago")
}
