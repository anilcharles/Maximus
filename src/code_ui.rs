//! How code looks in the editor: its tab with the colored text, the scripts of an object in the
//! inspector, the files in the assets, and what the game shows over the picture.

use egui::{
    Align, Align2, CentralPanel, Color32, CursorIcon, Event, FontId, Frame, Id, Key, Layout,
    Margin, Modifiers, Panel, PointerButton, Popup, Pos2, Rect, Response, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, Ui, Vec2,
    cache::{ComputerMut, FrameCache},
    pos2,
    text::{CCursor, CCursorRange, LayoutJob, TextFormat},
    text_edit::TextEditState,
    vec2,
};

use crate::{
    code_editor::CodeAct,
    document::Object,
    editor::{Command, Editor, Play},
    editor_ui::{CODE_FOLDER, COMMAND, count, label_at, tile},
    game::Button,
    icons,
    material_editor::Asset,
    material_ui::{asset_name, document_tab, text_field},
    scripts::{OWN_CODE, Outcome, Setting, Start, Value},
    widgets::*,
};

const CODE: f32 = 13.5;
/// The room for the numbers of the lines.
const NUMBERS: f32 = 52.0;
/// How far each step to the right is.
const INDENT: &str = "    ";
/// How many objects a menu lists.
const MOST_LISTED: usize = 200;
/// The room for the names of settings in the inspector.
const NAMES: f32 = 104.0;

const WORD: Color32 = Color32::from_rgb(117, 169, 245);
const TEXTS: Color32 = Color32::from_rgb(158, 196, 126);
const NUMBER: Color32 = Color32::from_rgb(222, 178, 112);
const TYPE: Color32 = Color32::from_rgb(110, 196, 190);
const CALL: Color32 = Color32::from_rgb(222, 214, 160);
const PLAIN: Color32 = Color32::from_rgb(214, 217, 221);

/// If a piece of code needs the object that its script is on.
fn is_about_me(code: &str) -> bool {
    let mut words = code.split(|sign: char| !sign.is_alphanumeric() && sign != '_');
    words.any(|word| matches!(word, "me" | "other"))
}

/// Code to click on, for those who don't know it yet: what it does, how it is shown, and what is put
/// into the text.
const PIECES: [(&str, &[(&str, &str)]); 10] = [
    (
        "Keys, mouse and controller",
        &[
            ("While a key is held", "if key(Key::W) {\n    \n}\n"),
            (
                "When a key is pressed",
                "if key_pressed(Key::Space) {\n    \n}\n",
            ),
            (
                "When the mouse is clicked",
                "if key_pressed(Key::MouseLeft) {\n    \n}\n",
            ),
            (
                "When a button of a controller is pressed",
                "if key_pressed(Key::PadA) {\n    \n}\n",
            ),
            (
                "Where the keys or the stick want to walk",
                "let (right, ahead) = walk_keys();\n",
            ),
            (
                "How far a trigger is pulled",
                "let pulled = trigger(Side::Right);\n",
            ),
        ],
    ),
    (
        "This object",
        &[
            (
                "Move it",
                "me.set_position(me.position() + vec3(1.0, 0.0, 0.0) * dt);\n",
            ),
            ("Turn it", "me.turn(vec3(0.0, 90.0 * dt, 0.0));\n"),
            (
                "Walk, and stop at walls",
                "let on_floor = me.walk(vec3(1.0, -2.0, 0.0));\n",
            ),
            (
                "Walk to a place, around walls",
                "if let Some(next) = me.way_to(vec3(5.0, 0.0, 5.0)) {\n    let way = (next - me.position()).with_y(0.0).normalize();\n    me.walk(way * 3.0 - Vec3::Y * 2.0);\n}\n",
            ),
            (
                "Push it, if physics moves it",
                "me.push(vec3(0.0, 5.0, 0.0));\n",
            ),
            ("Change its color", "me.set_color(vec3(1.0, 0.2, 0.1));\n"),
            ("Hide it", "me.hide();\n"),
            ("Let particles burst out of it", "me.burst();\n"),
            ("Let something explode", "explosion(me.position(), 4.0);\n"),
            (
                "Sparks where something hits",
                "if let Some(sparks) = Object::find(\"Sparks\") {\n    sparks.burst_at(me.position(), Vec3::Y);\n}\n",
            ),
        ],
    ),
    (
        "Other objects",
        &[
            (
                "Find one by its name",
                "if let Some(door) = Object::find(\"Door\") {\n    \n}\n",
            ),
            (
                "If the player touched it",
                "if other.name() == \"Player\" {\n    \n}\n",
            ),
            ("Take it out of the game", "other.remove();\n"),
            ("Make another one", "let copy = me.copy();\n"),
            (
                "What is in front of it",
                "if let Some(hit) = ray(me.position(), Vec3::Z, 10.0, Some(me)) {\n    \n}\n",
            ),
        ],
    ),
    (
        "Enemies",
        &[
            ("Hurt something", "other.hurt(25.0, me);\n"),
            (
                "Everyone close to this object",
                "for other in me.nearby(5.0) {\n    \n}\n",
            ),
            (
                "Bring a reusable object",
                "spawn(\"Enemy\", vec3(0.0, 1.0, -8.0));\n",
            ),
            (
                "Shoot a projectile",
                "shoot(\"Projectile\", me, me.position(), camera::forward());\n",
            ),
            (
                "Hit what the camera looks at",
                "if let Some(hit) = ray(camera::position(), camera::forward(), 60.0, Some(me)) {\n    hit.object.hurt(25.0, me);\n}\n",
            ),
        ],
    ),
    (
        "Sounds",
        &[
            ("Play a sound of the assets", "sound(\"Click\");\n"),
            (
                "Play it where this object is",
                "me.sound(\"Steps\").pitch(random(0.9, 1.1));\n",
            ),
            (
                "Play it in a place",
                "sound_at(\"Bang\", vec3(0.0, 1.0, -8.0)).volume(0.5);\n",
            ),
            (
                "Play music, and end it softly later",
                "let music = sound(\"Theme\").repeat();\nmusic.fade_out(2.0);\n",
            ),
            ("Start the sound of this object", "me.start_sound();\n"),
            (
                "Make its sound higher, as of an engine",
                "me.own_sound().pitch(1.5);\n",
            ),
            (
                "Change a parameter of a cue, a synth or music",
                "me.sound(\"Footsteps\").set(\"Ground\", \"Grass\");\n",
            ),
            (
                "Let the music of this object go to another section",
                "me.own_sound().section(\"Fight\");\n",
            ),
            (
                "Play a short hit of its music, or start a Trigger",
                "me.own_sound().hit(\"Discovery\");\n",
            ),
            (
                "Ask where its music is",
                "let music = me.own_sound();\nif music.is_in(\"Fight\") && music.beat() > 8.0 {\n    \n}\n",
            ),
            (
                "Make a group of the Mixer quieter",
                "group(\"Music\").fade(0.3, 1.0);\n",
            ),
        ],
    ),
    (
        "Levels",
        &[
            ("Go on to the next scene", "next_scene();\n"),
            ("Go to a scene", "load_scene(\"Cellar\");\n"),
            ("Count, also for later scenes", "count(\"coins\", 1);\n"),
            (
                "How much is counted",
                "if recall::<i32>(\"coins\") >= 10 {\n    \n}\n",
            ),
            ("Remember something", "remember(\"level\", 2);\n"),
        ],
    ),
    (
        "Saved games",
        &[
            ("Save the game", "save_game(\"Slot 1\");\n"),
            (
                "Go on with a saved game",
                "if !load_game(\"Slot 1\") {\n    log(\"Nothing was saved yet.\");\n}\n",
            ),
            (
                "Go on with the last one",
                "if let Some(last) = saved_games().first() {\n    load_game(&last.name);\n}\n",
            ),
            (
                "Remember where this object is",
                "remember(\"place\", me.position());\n",
            ),
            (
                "Put it back there, in start",
                "if knows(\"place\") {\n    me.set_position(recall(\"place\"));\n}\n",
            ),
            (
                "Keep a record for good",
                "keep(\"record\", kept::<i32>(\"record\").max(recall(\"coins\")));\n",
            ),
            (
                "Remember something about this object",
                "me.remember(\"open\", true);\n",
            ),
            ("Take this object away for good", "me.remove_for_good();\n"),
            ("Delete a saved game", "delete_game(\"Slot 1\");\n"),
        ],
    ),
    (
        "Camera",
        &[
            ("Follow this object", "camera::follow(me, 5.0, 0.7);\n"),
            (
                "Put it somewhere",
                "camera::place(vec3(0.0, 3.0, 8.0), me.position());\n",
            ),
            (
                "Look over its shoulder",
                "camera::follow_beside(me, 2.0, 0.6, 0.6);\n",
            ),
        ],
    ),
    (
        "Game",
        &[
            ("Show text over the game", "show(\"Hello\");\n"),
            ("Write to the Console", "log(\"Hello\");\n"),
            ("A number by chance", "let number = random(0.0, 1.0);\n"),
            ("Start again", "restart();\n"),
            ("Start from the beginning", "new_game();\n"),
            ("End the game", "quit();\n"),
        ],
    ),
    (
        "Characters",
        &[
            ("Play an animation", "me.play(\"Idle\", 0.2);\n"),
            ("Play one once", "me.play_once(\"Wave\", 0.2);\n"),
            ("Let it collapse", "me.collapse();\n"),
            ("Change its face", "me.set_face(\"jawOpen\", 0.5, 0.2);\n"),
            ("Let it say something", "me.say(\"Hello\");\n"),
            (
                "Put something in its hand",
                "if let Some(sword) = Object::find(\"Sword\") {\n    sword.attach(me, \"RightHand\");\n}\n",
            ),
            (
                "Let go of it",
                "if let Some(sword) = Object::find(\"Sword\") {\n    sword.detach();\n}\n",
            ),
        ],
    ),
];

const WORDS: [&str; 36] = [
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "static", "struct", "super", "trait", "true", "type", "use", "where",
    "while",
];

/// The parts of code with their colors. Everything that isn't known is plain, so this can't fail.
fn colored(code: &str) -> Vec<(&str, Color32)> {
    let mut parts = Vec::new();
    let mut rest = code;
    while let Some(first) = rest.chars().next() {
        let while_true =
            |test: &dyn Fn(char) -> bool| rest.find(|letter| !test(letter)).unwrap_or(rest.len());
        let is_name = |letter: char| letter.is_alphanumeric() || letter == '_';
        let (length, color) = if rest.starts_with("//") {
            (rest.find('\n').unwrap_or(rest.len()), DIM)
        } else if rest.starts_with("/*") {
            (rest.find("*/").map_or(rest.len(), |end| end + 2), DIM)
        } else if first == '"' {
            let mut is_escaped = false;
            let end = rest[1..].find(|letter| {
                let ends = letter == '"' && !is_escaped;
                is_escaped = letter == '\\' && !is_escaped;
                ends
            });
            (end.map_or(rest.len(), |end| end + 2), TEXTS)
        } else if first == '\'' {
            // One letter, or the name of a lifetime.
            let mut letters = rest.char_indices().skip(1);
            let end = match letters.next() {
                Some((_, '\\')) => rest[2..].find('\'').map(|end| end + 3),
                _ => letters
                    .next()
                    .filter(|(_, letter)| *letter == '\'')
                    .map(|(end, _)| end + 1),
            };
            (end.unwrap_or(1), TEXTS)
        } else if first.is_ascii_digit() {
            let length = while_true(&|letter| is_name(letter));
            // 1.5, but not 1..5 or 1.max(2).
            let after = rest[length..].strip_prefix('.');
            let digits = after.map_or(0, |after| {
                let end = after.find(|letter: char| !is_name(letter));
                end.unwrap_or(after.len())
            });
            let is_part =
                after.is_some_and(|after| after.starts_with(|c: char| c.is_ascii_digit()));
            (length + if is_part { digits + 1 } else { 0 }, NUMBER)
        } else if is_name(first) {
            let length = while_true(&is_name);
            let (name, after) = rest.split_at(length);
            let color = if WORDS.contains(&name) {
                WORD
            } else if first.is_uppercase() || ["f32", "i32", "u32", "bool", "str"].contains(&name) {
                TYPE
            } else if after.starts_with('(') || after.starts_with('!') && !after.starts_with("!=") {
                CALL
            } else {
                PLAIN
            };
            (length, color)
        } else {
            let length = while_true(&|letter| !is_name(letter) && !"\"'/".contains(letter));
            (length.max(first.len_utf8()), PLAIN)
        };
        let (part, after) = rest.split_at(length);
        parts.push((part, color));
        rest = after;
    }
    parts
}

/// A name that fits into a button.
fn short(name: &str) -> String {
    match name.char_indices().nth(24) {
        Some((end, _)) => format!("{}…", &name[..end]),
        None => name.into(),
    }
}

/// Colors the code again only when it changed. A file can have thousands of lines, and its tab is drawn
/// in every frame.
#[derive(Default)]
struct Colors;

impl ComputerMut<&str, LayoutJob> for Colors {
    fn compute(&mut self, code: &str) -> LayoutJob {
        code_job(code)
    }
}

fn code_job(code: &str) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    for (part, color) in colored(code) {
        let mut format = TextFormat::simple(FontId::monospace(CODE), color);
        format.line_height = Some(20.0);
        job.append(part, 0.0, format);
    }
    job
}

/// The spaces that the line with the cursor starts with, and what else is before the cursor in it.
fn line_before(code: &str, cursor: usize) -> (usize, &str) {
    let end = code
        .char_indices()
        .nth(cursor)
        .map_or(code.len(), |(end, _)| end);
    let line = &code[code[..end].rfind('\n').map_or(0, |line| line + 1)..end];
    let text = line.trim_start_matches(' ');
    (line.len() - text.len(), text)
}

/// Lets Enter keep the place of the line before, and Tab and `}` move by one step.
fn help_typing(event: &mut Event, code: &str, cursor: usize) {
    let (spaces, text) = line_before(code, cursor);
    match event {
        Event::Key {
            key: Key::Enter,
            pressed: true,
            modifiers,
            ..
        } if modifiers.is_none() => {
            let opens = text.trim_end().ends_with(['{', '(', '[']);
            let more = if opens { INDENT } else { "" };
            *event = Event::Paste(format!("\n{}{more}", " ".repeat(spaces)));
        }
        Event::Key {
            key: Key::Tab,
            pressed: true,
            modifiers,
            ..
        } if modifiers.is_none() => {
            let step = INDENT.len() - (spaces + text.chars().count()) % INDENT.len();
            *event = Event::Paste(" ".repeat(step));
        }
        _ => {}
    }
}

/// Puts a piece of code on lines of its own: below the one with the cursor. If there is no cursor,
/// it goes to the place for own code, or else where an object is updated. Also returns where the piece ends, in letters.
fn with_piece(code: &str, cursor: Option<usize>, piece: &str) -> (String, usize) {
    let own = || code.find(OWN_CODE).or_else(|| code.find("fn update("));
    let update = || Some(code[..own()?].chars().count());
    let cursor = cursor.or_else(update).unwrap_or(usize::MAX);
    let at = code.char_indices().nth(cursor);
    let at = at.map_or(code.len(), |(at, _)| at);
    let start = code[..at].rfind('\n').map_or(0, |line| line + 1);
    let end = code[at..].find('\n').map_or(code.len(), |end| at + end);
    let line = &code[start..end];
    let is_empty = line.trim().is_empty();
    let mut spaces = match is_empty {
        true => line.len(),
        false => line.len() - line.trim_start().len(),
    };
    if line.trim_end().ends_with('{') {
        spaces += INDENT.len();
    }
    let next = format!("\n{}", " ".repeat(spaces));
    let lines = piece.trim_end_matches('\n').replace('\n', &next);
    let first = if is_empty { "" } else { &next };
    let before = format!("{}{first}{lines}", &code[..end]);
    let place = before.chars().count();
    (before + &code[end..], place)
}

impl Editor {
    /// The tabs of the code files that are open.
    pub fn code_tabs(&mut self, ui: &mut Ui) {
        for id in self.codes.open.clone() {
            let Some(script) = self.document.script(id).cloned() else {
                continue;
            };
            let has_problem = self.problems().iter().any(|known| known.script == Some(id));
            let mut close = false;
            let is_shown = self.codes.shown == Some(id);
            let button = Some((icons::CODE, &mut close));
            let tab = document_tab(ui, &script.file(), is_shown, button);
            if has_problem {
                let place = tab.rect.left_top() + vec2(27.0, 8.0);
                ui.painter().circle_filled(place, 3.0, HALT);
            }
            if close || tab.middle_clicked() {
                self.code_act(CodeAct::Close(id));
            } else if tab.clicked() {
                self.code_act(CodeAct::Open(id));
            }
        }
    }

    /// Everything between the toolbar and the status bar while a code file is open.
    pub fn code_workspace(&mut self, ui: &mut Ui) {
        let panel = |margin: Margin| Frame::new().fill(PANEL).outer_margin(margin);
        let none = Margin::ZERO;
        let editable = self.can_edit();
        Panel::right("code pieces")
            .default_size(236.0)
            .size_range(170.0..=400.0)
            .show_separator_line(false)
            .frame(panel(Margin { left: 2, ..none }))
            .show(ui, |ui| {
                ui.add_enabled_ui(editable, |ui| self.code_pieces(ui))
            });
        CentralPanel::no_frame().frame(panel(none)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.document_tabs(ui);
            let Some(id) = self.codes.shown else { return };
            self.code_bar(ui, id);
            let problems = self.problems().to_vec();
            let height = problems.len().min(5) as f32 * 24.0;
            let room = (ui.available_height() - height).max(40.0);
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), room), Sense::hover());
            inside(ui, rect, |ui| self.code_text(ui, id, editable));
            let list = ScrollArea::vertical()
                .id_salt("problems")
                .max_height(height);
            list.show(ui, |ui| {
                for problem in problems {
                    let file = problem.script.and_then(|id| self.document.script(id));
                    let place = file.map_or(String::new(), |file| {
                        format!("{}:{}  ", file.file(), problem.line)
                    });
                    let text = format!("{place}{}", problem.text);
                    let size = vec2(ui.available_width(), 24.0);
                    let (row, response) = ui.allocate_exact_size(size, Sense::click());
                    let fill = if response.hovered() { HOVER } else { STRIP };
                    ui.painter().rect_filled(row, 0.0, fill);
                    let icon = row.left_center() + vec2(18.0, 0.0);
                    let icon = Rect::from_center_size(icon, Vec2::splat(14.0));
                    icons::ERROR.paint(ui.painter(), icon, HALT);
                    let room = row
                        .with_min_x(icon.right() + 8.0)
                        .with_max_x(row.right() - 8.0);
                    text_in(ui, room, Align::Min, &text, font(NORMAL), TEXT);
                    if response.on_hover_text(&problem.text).clicked()
                        && let Some(script) = problem.script
                    {
                        self.code_act(CodeAct::GoTo(script, problem.line));
                    }
                }
            });
        });
    }

    /// The name of the file, and whether its code can run.
    fn code_bar(&mut self, ui: &mut Ui, id: u32) {
        let Some(script) = self.document.script(id).cloned() else {
            return;
        };
        bar(ui, 34.0, PANEL, 10.0, |ui| {
            ui.add_enabled_ui(self.can_edit(), |ui| {
                ui.set_max_width(180.0);
                let field = Id::unique(("code name", id));
                if let Some(name) = text_field(ui, field, &script.name, false) {
                    self.code_act(CodeAct::Rename(id, name));
                }
            });
            ui.add_enabled_ui(self.can_edit(), |ui| self.code_users(ui, id));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (icon, text, hint, command) = match self.play {
                    Play::Stopped => (icons::PLAY, "Play  F5", "Starts the game", Command::Play),
                    _ => {
                        let hint = "Stops the game and puts everything back but the mix";
                        (icons::STOP, "Stop  Esc", hint, Command::Stop)
                    }
                };
                let button = wide_button(ui, icon, text, true, 112.0);
                if button.on_hover_text(hint).clicked() {
                    self.commands.push(command);
                }
                ui.add_space(8.0);
                self.build_state(ui);
            });
        });
        bar(ui, 26.0, STRIP, 12.0, |ui| {
            let (text, color) = self.next_step(id);
            ui.label(soft(text).color(color));
        });
        let line = Stroke::new(1.0, LINE);
        ui.painter()
            .hline(ui.max_rect().x_range(), ui.cursor().top(), line);
    }

    /// The objects that a file belongs to, and a menu to give it to more.
    fn code_users(&mut self, ui: &mut Ui, id: u32) {
        if self
            .document
            .script(id)
            .is_some_and(|script| script.is_game())
        {
            ui.label(soft("Rules of the game"));
            return;
        }
        let has_it = |object: &Object| object.has_script(id);
        let mut users = self.document.objects.iter().filter(|object| has_it(object));
        let text = match (users.next(), users.count()) {
            (None, _) => "Choose Object".into(),
            (Some(object), 0) => format!("On {}", short(&object.name)),
            (Some(_), more) => format!("On {}", count(more + 1, "object")),
        };
        let button = drop_button(ui, &text)
            .on_hover_text("The objects that do what this code says while the game plays");
        Popup::menu(&button).show(|ui| {
            tall_menu(ui, |ui| {
                if self.document.objects.is_empty() {
                    menu_item(ui, "The scene has no objects yet", "", false, false);
                }
                // The selected ones first, and no more than anyone would look through.
                let chosen = self.selected.iter().copied();
                let others = 0..self.document.objects.len();
                let others = others.filter(|index| !self.selected.contains(index));
                let listed: Vec<usize> = chosen.chain(others).take(MOST_LISTED).collect();
                for index in listed {
                    let Some(object) = self.document.objects.get(index) else {
                        continue;
                    };
                    let has_it = has_it(object);
                    let about = match self.selected.contains(&index) {
                        true => "Selected",
                        false => "",
                    };
                    if menu_item(ui, &short(&object.name), about, has_it, !has_it) {
                        self.code_act(CodeAct::Attach(vec![index], id));
                    }
                }
                if self.document.objects.len() > MOST_LISTED {
                    menu_line(ui);
                    menu_item(ui, "Select others in the scene first", "", false, false);
                }
            });
        });
    }

    /// What to do next, so that the code does something in the game.
    fn next_step(&self, id: u32) -> (String, Color32) {
        let uses = |object: &Object| object.has_script(id);
        if self.play != Play::Stopped {
            let text = "The game is running. Stop it to change the code.";
            return (text.into(), SOFT);
        }
        let script = self.document.script(id);
        let is_game = script.is_some_and(|script| script.is_game());
        let outcome = self.builds.outcome(&self.document.scripts);
        let text = match outcome {
            Some(Outcome::Broken(_)) => {
                "Fix the problems that are listed below the code, then play."
            }
            Some(outcome) if outcome.may_be_over() => {
                let error = outcome.error(&self.document.scripts);
                return (error.unwrap_or_default().replace('\n', " "), WARNING);
            }
            _ if !is_game && !self.document.objects.iter().any(uses) => {
                let text = "This code is on no object yet, so it does nothing. Choose one above.";
                return (text.into(), WARNING);
            }
            None => "Maximus compiles the code by itself. There is nothing to press.",
            Some(_) => {
                "The code is compiled. Press Play or F5 to start the game, and Esc to stop it."
            }
        };
        (text.into(), SOFT)
    }

    /// If the code can run, or what is missing for that. From the right to the left.
    fn build_state(&mut self, ui: &mut Ui) {
        let outcome = self.builds.outcome(&self.document.scripts).cloned();
        let (icon, color, text) = match &outcome {
            _ if self.builds.is_setting_up() => (icons::GET, SOFT, "Downloading".into()),
            None => (icons::STEP, SOFT, "Compiling".into()),
            Some(Outcome::Ready(_)) => (icons::TICK, GO, "Compiled".into()),
            Some(Outcome::Broken(problems)) => {
                (icons::ERROR, HALT, count(problems.len(), "problem"))
            }
            Some(Outcome::NoTarget(Some(_))) => {
                if ui.button("Set Up Rust").clicked() {
                    self.code_act(CodeAct::SetUp);
                }
                (icons::WARN, WARNING, "Rust needs one more part".into())
            }
            Some(_) => {
                if ui.button("Try Again").clicked() {
                    self.code_act(CodeAct::TryAgain);
                }
                (icons::WARN, WARNING, "The code can't be compiled".into())
            }
        };
        let label = ui.label(soft(text).color(color));
        let (square, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
        icon.paint(ui.painter(), square, color);
        let error = outcome.and_then(|outcome| outcome.error(&self.document.scripts));
        if let Some(error) = error {
            label.on_hover_text(error);
        }
    }

    /// Code to put into the text with a click.
    fn code_pieces(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        tabs(ui, &["What code can do"], 0);
        // The rules of the game are on no object.
        let shown = self.codes.shown.and_then(|id| self.document.script(id));
        let is_game = shown.is_some_and(|script| script.is_game());
        ScrollArea::vertical().show(ui, |ui| {
            for (group, pieces) in PIECES {
                let fits = pieces
                    .iter()
                    .filter(|(_, code)| !is_game || !is_about_me(code));
                if fits.clone().next().is_none() {
                    continue;
                }
                section(ui, group, |ui| {
                    for (about, code) in fits {
                        let size = vec2(ui.available_width(), 24.0);
                        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                        let lit = response.hovered();
                        if lit {
                            ui.painter().rect_filled(rect, 3.0, HOVER);
                        }
                        let color = if lit { BRIGHT } else { TEXT };
                        let place = rect.shrink2(vec2(6.0, 0.0));
                        text_in(ui, place, Align::Min, about, font(NORMAL), color);
                        let response = response.on_hover_ui(|ui| {
                            let galley = ui.fonts_mut(|fonts| fonts.layout_job(code_job(code)));
                            ui.label(galley);
                            ui.label(soft("Click to put it where the cursor is"));
                        });
                        if response.clicked() {
                            self.codes.insert = Some(code);
                        }
                    }
                });
            }
        });
    }

    /// The text of a file.
    fn code_text(&mut self, ui: &mut Ui, id: u32, editable: bool) {
        let Some(script) = self.document.script(id) else {
            return;
        };
        let mut code = script.code.clone();
        let field = Id::unique(("code", id));
        let has_focus = ui.memory(|memory| memory.has_focus(field));
        let state = TextEditState::load(ui.ctx(), field);
        let cursor = state.as_ref().and_then(|state| state.cursor.char_range());
        let place = cursor.map_or(0, |range| range.primary.index.0);
        let mut state = state.unwrap_or_default();
        if has_focus {
            self.code_keys(ui);
            ui.input_mut(|input| {
                for event in &mut input.events {
                    help_typing(event, &code, place);
                }
            });
        }
        // The click that chose it still takes the keys from the text in this frame.
        let is_clicking = ui.input(|input| input.pointer.any_released());
        if self.codes.insert.is_some() && is_clicking {
            ui.ctx().request_repaint();
        } else if let Some(piece) = self.codes.insert.take().filter(|_| editable) {
            let end;
            (code, end) = with_piece(&code, cursor.map(|_| place), piece);
            let place = CCursor::new(end);
            state.cursor.set_char_range(Some(CCursorRange::one(place)));
            state.store(ui.ctx(), field);
            ui.memory_mut(|memory| memory.request_focus(field));
        }
        let problems = self.problems().to_vec();
        let problems: Vec<_> = problems
            .into_iter()
            .filter(|p| p.script == Some(id))
            .collect();
        let wanted = self.codes.line.take();
        ui.painter().rect_filled(ui.max_rect(), 0.0, FIELD);
        let area = ScrollArea::both().id_salt(field).auto_shrink(false);
        area.show(ui, |ui| {
            let seen = ui.clip_rect();
            let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, _: f32| {
                let job = ui.memory_mut(|memory| {
                    let known = memory.caches.cache::<FrameCache<LayoutJob, Colors>>();
                    known.get(text.as_str()).clone()
                });
                ui.fonts_mut(|fonts| fonts.layout_job(job))
            };
            let room = ui.available_size();
            let output = TextEdit::multiline(&mut code)
                .id(field)
                .code_editor()
                .interactive(editable)
                .frame(Frame::NONE.inner_margin(Margin {
                    left: NUMBERS as i8,
                    right: 24,
                    top: 8,
                    bottom: 40,
                }))
                .desired_width(room.x.max(100.0))
                .min_size(room)
                .layouter(&mut layouter)
                .show(ui);
            let origin = output.galley_pos;
            let row = |index: usize| {
                let row = output.galley.rows.get(index)?;
                Some(row.rect().translate(origin.to_vec2()))
            };
            let line_of = |place: Pos2| pos2(seen.left(), place.y);
            for index in 0..output.galley.rows.len() {
                let Some(rect) = row(index) else {
                    continue;
                };
                if rect.bottom() < seen.top() || rect.top() > seen.bottom() {
                    continue;
                }
                let problem = problems.iter().find(|problem| problem.line == index + 1);
                let left = line_of(rect.left_top());
                let whole = Rect::from_min_max(left, pos2(seen.right(), rect.bottom()));
                let numbers = whole.with_max_x(left.x + NUMBERS - 14.0);
                let color = match problem {
                    Some(_) => HALT,
                    None => Color32::from_rgb(96, 100, 106),
                };
                if problem.is_some() {
                    let fill = HALT.gamma_multiply(0.12);
                    ui.painter().rect_filled(whole, 0.0, fill);
                }
                // The code can be moved under the numbers.
                ui.painter()
                    .rect_filled(whole.with_max_x(left.x + NUMBERS - 8.0), 0.0, FIELD);
                let number = (index + 1).to_string();
                ui.painter().text(
                    numbers.right_center(),
                    Align2::RIGHT_CENTER,
                    number,
                    FontId::monospace(12.0),
                    color,
                );
                if let Some(problem) = problem {
                    let id = field.with(("problem", index));
                    let hover = ui.interact(whole, id, Sense::hover());
                    hover.on_hover_text_at_pointer(&problem.text);
                }
            }
            if let Some(rect) = wanted.and_then(|line| row(line.saturating_sub(1))) {
                ui.scroll_to_rect(rect.expand2(vec2(0.0, 80.0)), None);
                let lines = code.split_inclusive('\n').take(wanted.unwrap_or(1) - 1);
                let place = lines.map(|line| line.chars().count()).sum::<usize>();
                let mut state = output.state.clone();
                let place = CCursorRange::one(CCursor::new(place));
                state.cursor.set_char_range(Some(place));
                state.store(ui.ctx(), field);
                ui.memory_mut(|memory| memory.request_focus(field));
            }
            if output.response.hovered() {
                ui.set_cursor_icon(CursorIcon::Text);
            }
        });
        let known = self.document.script(id).map(|script| &script.code);
        if editable && known != Some(&code) {
            // A closing bracket on a line of its own belongs one step to the left.
            let typed = ui.input(|input| {
                input
                    .events
                    .iter()
                    .any(|event| matches!(event, Event::Text(text) if text == "}"))
            });
            if typed && let Some(mut state) = TextEditState::load(ui.ctx(), field) {
                let place = state
                    .cursor
                    .char_range()
                    .map_or(0, |range| range.primary.index.0);
                let (spaces, text) = line_before(&code, place);
                if text == "}" && spaces >= INDENT.len() {
                    let mut letters: Vec<char> = code.chars().collect();
                    let end = place - 1;
                    letters.drain(end - INDENT.len()..end);
                    code = letters.into_iter().collect();
                    let place = CCursor::new(place - INDENT.len());
                    state.cursor.set_char_range(Some(CCursorRange::one(place)));
                    state.store(ui.ctx(), field);
                }
            }
            if let Ok(script) = self.document.script_mut(id) {
                script.code = code;
            }
        }
    }

    /// The keys of the editor that are needed while typing code.
    fn code_keys(&mut self, ui: &Ui) {
        let keys = [
            (
                Modifiers::COMMAND | Modifiers::SHIFT,
                Key::S,
                Command::SaveAs,
            ),
            (Modifiers::COMMAND, Key::S, Command::Save),
            (Modifiers::COMMAND, Key::K, Command::Find),
            (
                Modifiers::COMMAND | Modifiers::SHIFT,
                Key::B,
                Command::ShowAgents,
            ),
            (Modifiers::COMMAND, Key::B, Command::FoldBelow),
            (Modifiers::SHIFT, Key::F5, Command::PlayFullWindow),
            (Modifiers::NONE, Key::F5, Command::Play),
        ];
        for (modifiers, key, command) in keys {
            if ui.input_mut(|input| input.consume_key(modifiers, key)) {
                self.commands.push(command);
            }
        }
    }

    pub fn code_status(&self) -> String {
        let script = self.codes.shown.and_then(|id| self.document.script(id));
        script.map_or(String::new(), |script| {
            let lines = script.code.lines().count();
            format!("{}, {}", script.file(), count(lines, "line"))
        })
    }

    /// The scripts of an object, with what can be set for each.
    pub fn script_sections(&mut self, ui: &mut Ui, object: &mut Object) {
        let mut gone = None;
        for (place, given) in object.scripts.iter_mut().enumerate() {
            let Some(script) = self.document.script(given.script).cloned() else {
                continue;
            };
            let about = self.builds.described.get(&script.id).cloned();
            let name = script.title();
            section_named(ui, &format!("script {}", script.name), &name, |ui| {
                wide_property(ui, "File", NAMES, false, |ui| {
                    if ui
                        .button(script.file())
                        .on_hover_text("Edit the code")
                        .clicked()
                    {
                        self.code_act(CodeAct::Open(script.id));
                    }
                    let look = Look::Plain;
                    let hint = "Take the script off this object";
                    if icon_button(ui, icons::CLOSE, hint, look, true).clicked() {
                        gone = Some(place);
                    }
                });
                let settings = about.map(|about| about.settings).unwrap_or_default();
                for setting in &settings {
                    let known = given.values.get(&setting.name);
                    let known = known.and_then(|value| value.like(&setting.usual));
                    let mut value = known.unwrap_or_else(|| setting.usual.clone());
                    let row = ui.scope(|ui| setting_row(ui, script.id, setting, &mut value));
                    if !setting.about.is_empty() {
                        row.response.on_hover_text(&setting.about);
                    }
                    if value == setting.usual {
                        // It follows the code, also when that changes.
                        given.values.remove(&setting.name);
                    } else {
                        given.values.insert(setting.name.clone(), value);
                    }
                }
            });
        }
        if let Some(place) = gone {
            object.scripts.remove(place);
        }
    }

    /// Below all sections, where it doesn't push the properties down.
    pub fn add_script_button(&mut self, ui: &mut Ui, object: &Object) {
        if is_searching(ui) {
            return;
        }
        Frame::new()
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                let width = ui.available_width();
                let button = wide_button(ui, icons::CODE, "Add Script", false, width);
                let button =
                    button.on_hover_text("Code that says what this object does in the game");
                Popup::menu(&button).show(|ui| {
                    ui.set_width(width.max(180.0));
                    for script in self.document.scripts.clone() {
                        let has_it = object.has_script(script.id);
                        if script.is_game() {
                            continue;
                        }
                        if menu_item(ui, &script.title(), &script.file(), has_it, !has_it) {
                            let objects = self.selected.clone();
                            self.code_act(CodeAct::Attach(objects, script.id));
                        }
                    }
                    if !self.document.scripts.is_empty() {
                        menu_line(ui);
                    }
                    let mut new = |ui: &mut Ui, name: &str, start: Start| {
                        let before = ui.cursor();
                        if menu_item(ui, name, "", false, true) {
                            self.code_act(CodeAct::New(self.selected.clone(), start));
                        }
                        crate::reusable_ui::explain(ui, before, start.about());
                    };
                    new(ui, Start::Script.label(), Start::Script);
                    sub_menu(ui, "New Script for a Kind", |ui| {
                        for kind in Start::KINDS {
                            new(ui, &format!("New {} Script", kind.label()), kind);
                        }
                    });
                });
            });
    }

    /// A code file that was chosen in the assets.
    pub fn code_inspector(&mut self, ui: &mut Ui, id: u32, rename: bool) {
        let Some(script) = self.document.script(id).cloned() else {
            return;
        };
        let field = Id::unique(("asset code name", id));
        let name = asset_name(ui, icons::CODE, &script.name, "Script", field, rename);
        if let Some(name) = name {
            self.code_act(CodeAct::Rename(id, name));
        }
        section(ui, "Script", |ui| {
            let about = self
                .builds
                .described
                .get(&id)
                .map(|about| about.about.clone());
            if let Some(about) = about.filter(|about| !about.is_empty()) {
                ui.label(soft(about));
            }
            if ui.button("Edit").clicked() {
                self.code_act(CodeAct::Open(id));
            }
            ui.horizontal(|ui| self.build_state(ui));
        });
        if script.is_game() {
            section(ui, "Used By", |ui| {
                ui.label(soft(
                    "The whole game. It runs by itself, without an object.",
                ));
                property(ui, "This Scene", false, |ui| {
                    let mut runs = self.document.runs_rules(id);
                    let hint = "These rules run in this scene. Each scene can have its own";
                    check(ui, &mut runs, "").on_hover_text(hint);
                    if runs != self.document.runs_rules(id) {
                        self.document.set_rules(id, runs);
                    }
                });
            });
            return;
        }
        section(ui, "Used By", |ui| {
            let objects = self.document.all_objects();
            let users = objects.filter(|object| object.has_script(id)).count();
            ui.label(soft(count(users, "object")));
            if users == 0 {
                ui.label(soft(
                    "Open it and press Choose Object, or drag it from the assets onto an object.",
                ));
            }
        });
    }

    /// The code files in the assets.
    pub fn code_tiles(&mut self, ui: &mut Ui, found: &dyn Fn(&str) -> bool) {
        if self.example.is_some() {
            return;
        }
        let own = self.seen_asset_folder();
        if !matches!(self.folder, 0 | CODE_FOLDER) && own.is_none() {
            return;
        }
        let editable = self.can_edit();
        let mut scripts = self.document.scripts.clone();
        scripts.retain(|known| own.is_none() || known.folder == own);
        scripts.sort_by(|a, b| a.name.cmp(&b.name));
        for script in scripts.iter().filter(|known| found(&known.file())) {
            let asset = Asset::Code(script.id);
            let response = tile(ui, &script.file(), Some(icons::CODE), true);
            self.tile_of(ui, &response, asset);
            if response.dragged()
                && let Some(point) = ui.ctx().pointer_latest_pos()
            {
                let layer = egui::LayerId::new(egui::Order::Tooltip, response.id);
                let square = Rect::from_center_size(point, Vec2::splat(28.0));
                icons::CODE.paint(&ui.ctx().layer_painter(layer), square, Color32::WHITE);
            }
            let id = script.id;
            if response.double_clicked() {
                self.code_act(CodeAct::Open(id));
            }
            response.context_menu(|ui| {
                let open = Command::Code(CodeAct::Open(id));
                self.item(ui, "Edit", "", true, open);
                menu_line(ui);
                let copy = Command::Code(CodeAct::Duplicate(id));
                self.item(ui, "Duplicate", &format!("{COMMAND}D"), editable, copy);
                self.item(ui, "Rename", "F2", editable, Command::Rename);
                self.asset_folder_menu(ui, asset, editable);
                let delete = Command::Code(CodeAct::Delete(id));
                self.item(ui, "Delete", "Delete", editable, delete);
            });
            let hint = match script.is_game() {
                true => "Double click to edit. It runs by itself",
                false => "Double click to edit, or drag it onto an object",
            };
            response.on_hover_text(format!("{}\n{hint}", script.file()));
        }
    }

    /// Gives the game the mouse in the viewport. Returns true if the camera can be moved with it,
    /// because no script does.
    pub fn play_with_mouse(&mut self, ui: &Ui, response: &Response) -> bool {
        if self.overlay.takes_input() {
            return false;
        }
        let is_playing = self.play == Play::Playing;
        let Some(game) = self.game.as_mut().filter(|_| is_playing) else {
            return true;
        };
        let pressed = response.contains_pointer()
            && ui.input(|input| input.pointer.button_pressed(PointerButton::Primary));
        if pressed && game.wants_mouse() {
            self.grabbed = true;
        } else if pressed {
            game.input.set(Button::Mouse(0), true);
        }
        !game.moves_camera()
    }

    /// What the scripts show over the game.
    pub fn paint_game_text(&self, ui: &Ui, rect: Rect) {
        let Some(text) = self.game.as_ref().map(|game| game.shown()) else {
            return;
        };
        if text.is_empty() || self.overlay.hides_text() {
            return;
        }
        let width = rect.width() - 80.0;
        let galley = ui
            .painter()
            .layout(text.into(), bold(22.0), Color32::WHITE, width);
        let place = pos2(rect.center().x - galley.size().x / 2.0, rect.top() + 24.0);
        let back = Rect::from_min_size(place, galley.size()).expand2(vec2(16.0, 8.0));
        ui.painter()
            .rect_filled(back, 6.0, Color32::from_black_alpha(120));
        ui.painter().galley(place, galley, Color32::WHITE);
    }

    /// Below the game, what the mouse does.
    pub fn game_note(&self) -> Option<&'static str> {
        let game = self.game.as_ref().filter(|_| self.play == Play::Playing)?;
        match self.grabbed {
            _ if self.esc_closes_screen() => Some("Esc closes it"),
            _ if self.overlay.takes_input() => Some("Esc stops the game"),
            true => Some("Esc gives the mouse back"),
            false if game.wants_mouse() => Some("Click to look around with the mouse"),
            false => None,
        }
    }

    /// Lets go of a code file over the scene. Returns true if it was one.
    pub fn drop_code(&mut self, ui: &Ui, response: &Response, point: Pos2) -> bool {
        let is_code = |asset: Option<std::sync::Arc<Asset>>| match asset.as_deref() {
            Some(Asset::Code(id)) => Some(*id),
            _ => None,
        };
        if is_code(response.dnd_hover_payload::<Asset>()).is_none() {
            return false;
        }
        let target = self.pick(point);
        let text = match target.and_then(|index| self.document.objects.get(index)) {
            Some(object) => {
                if let Some(line) = self.outline(object) {
                    let painter = ui.painter_at(response.rect);
                    painter.add(egui::Shape::closed_line(line, Stroke::new(2.0, FOCUS)));
                }
                format!("Add it to {}", object.name)
            }
            None => "Drop it on an object".into(),
        };
        label_at(ui, point + vec2(28.0, 14.0), Align2::LEFT_TOP, &text);
        if let Some(id) = is_code(response.dnd_release_payload::<Asset>())
            && let Some(index) = target
        {
            self.code_act(CodeAct::Attach(vec![index], id));
            self.commands.push(Command::Select(Some(index)));
        }
        true
    }

    /// What every tile with a file of the person does: it can be chosen and dragged.
    pub fn tile_of(&mut self, ui: &Ui, response: &Response, asset: Asset) {
        if self.materials.reveal == Some(asset) {
            self.materials.reveal = None;
            response.scroll_to_me(None);
        }
        if self.materials.asset == Some(asset) {
            let stroke = Stroke::new(1.5, FOCUS);
            let inside = StrokeKind::Inside;
            ui.painter().rect_stroke(response.rect, 3.0, stroke, inside);
        }
        if response.clicked() || response.secondary_clicked() {
            self.choose(asset);
        }
        if self.can_edit() {
            response.dnd_set_drag_payload(asset);
        }
    }
}

/// `run_speed` as `Run speed`.
fn setting_name(name: &str) -> String {
    crate::editor_ui::capitalized(&name.replace('_', " "))
}

/// One value of a script. An arrow puts back what the code says.
fn setting_row(ui: &mut Ui, script: u32, setting: &Setting, value: &mut Value) {
    let changed = *value != setting.usual;
    let name = setting_name(&setting.name);
    let field = Id::unique(("setting", script, &setting.name));
    let reset = wide_property(ui, &name, NAMES, changed, |ui| match value {
        Value::Yes(yes) => {
            check(ui, yes, "");
        }
        Value::Whole(number) => {
            let drag = egui::DragValue::new(number).speed(0.1);
            number_field(ui, None, ui.available_width(), drag);
        }
        Value::Number(number) => {
            let speed = (number.abs() as f64 * 0.01).clamp(0.01, 1e4);
            let drag = egui::DragValue::new(number)
                .speed(speed)
                .range(-1e6..=1e6)
                .clamp_existing_to_range(false)
                .custom_formatter(|number, _| short_number(number));
            number_field(ui, None, ui.available_width(), drag);
        }
        Value::Vector(vector) => {
            let width = (ui.available_width() - 6.0) / 3.0;
            ui.spacing_mut().item_spacing.x = 3.0;
            for axis in 0..3 {
                let drag = egui::DragValue::new(&mut vector[axis])
                    .speed(0.02)
                    .range(-1e6..=1e6)
                    .clamp_existing_to_range(false)
                    .custom_formatter(|number, _| short_number(number));
                number_field(ui, Some(axis), width, drag);
            }
        }
        Value::Text(text) => {
            if let Some(new) = text_field(ui, field, text, false) {
                *text = new;
            }
        }
    });
    if reset {
        *value = setting.usual.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Body;
    use crate::{
        editor_ui::tests::{click, draw},
        scripts::PLAYER,
    };

    #[test]
    fn colors_change_no_letter() {
        let odd = "let a = 'ü'; let b = '\\n'; fn f<'a>() {} \"open /* \\\" 1..5 1.5f32 x/y é";
        for code in [PLAYER, odd, "/* open", "'", "\"", "1.", "ß", "a //\n/"] {
            let parts = colored(code);
            let whole: String = parts.iter().map(|(part, _)| *part).collect();
            assert_eq!(whole, code);
            assert!(parts.iter().all(|(part, _)| !part.is_empty()), "{code}");
        }
        let color = |code, wanted: &str| {
            let parts = colored(code).into_iter();
            parts
                .filter(|(part, _)| *part == wanted)
                .map(|(_, color)| color)
                .next()
        };
        assert_eq!(color("1.5 + 2", "1.5"), Some(NUMBER));
        assert_eq!(color("for i in 0..10 {", "0"), Some(NUMBER));
        assert_eq!(color("fn go() // fn", "// fn"), Some(DIM));
        assert_eq!(color("let x = \"a b\";", "\"a b\""), Some(TEXTS));
    }

    #[test]
    fn a_new_line_starts_below_the_one_before() {
        let enter = |code: &str| {
            let mut event = Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            help_typing(&mut event, code, code.chars().count());
            match event {
                Event::Paste(text) => text,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(enter("    let ü = 1;"), "\n    ");
        assert_eq!(enter("fn a() {"), "\n    ");
        assert_eq!(enter("fn a() {\n    if b {"), "\n        ");
        assert_eq!(enter(""), "\n");
    }

    #[test]
    fn pieces_get_lines_of_their_own() {
        let code = "use a;\nfn update() {\n    \n}";
        let with = |cursor| with_piece(code, cursor, "if b {\n    \n}\n").0;
        let inside = "use a;\nfn update() {\n    if b {\n        \n    }\n}";
        assert_eq!(
            with(Some(24)),
            "use a;\nfn update() {\n    if b {\n        \n    }\n}"
        );
        assert_eq!(with(Some(25)), inside);
        let below = "use a;\nfn update() {\n    if b {\n        \n    }\n    \n}";
        assert_eq!(with(None), below);
        assert_eq!(with(Some(9)), below);
        assert_eq!(
            with(Some(0)),
            "use a;\nif b {\n    \n}\nfn update() {\n    \n}"
        );
        assert_eq!(with_piece("", None, "ü();\n"), ("ü();".into(), 4));
    }

    /// The editor with a script on its first object, that was compiled.
    fn editor() -> (Editor, egui::Context, u32) {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        editor.run_now(Command::Select(Some(0)));
        editor.run_now(Command::Code(CodeAct::New(vec![0], Start::Script)));
        editor.finish_frame(false);
        editor.builds.wait(&editor.document.scripts);
        let context = egui::Context::default();
        apply_style(&context);
        let id = editor.document.scripts[0].id;
        (editor, context, id)
    }

    fn typed(text: &str) -> Vec<Event> {
        vec![Event::Text(text.into())]
    }

    fn pressed(key: Key, modifiers: Modifiers) -> Vec<Event> {
        vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }]
    }

    #[test]
    fn code_is_typed_in_its_tab() {
        let (mut editor, context, id) = editor();
        // Making the file didn't open it.
        assert!(editor.codes.open.is_empty());
        editor.run_now(Command::Code(CodeAct::Open(id)));
        let texts = draw(&mut editor, &context, Vec::new());
        let has = |texts: &[(String, Pos2)], wanted: &str| {
            texts.iter().any(|(text, _)| text.contains(wanted))
        };
        assert!(has(&texts, "script.rs") && has(&texts, "Compiled"));
        editor.document.script_mut(id).unwrap().code = String::new();
        editor.finish_frame(false);
        editor.codes.line = Some(1);
        draw(&mut editor, &context, Vec::new());
        draw(&mut editor, &context, typed("fn ü() {"));
        draw(&mut editor, &context, pressed(Key::Enter, Modifiers::NONE));
        draw(&mut editor, &context, typed("let a = 1;"));
        draw(&mut editor, &context, pressed(Key::Enter, Modifiers::NONE));
        draw(&mut editor, &context, typed("}"));
        let code = |editor: &Editor| editor.document.scripts[0].code.clone();
        assert_eq!(code(&editor), "fn ü() {\n    let a = 1;\n}");
        // A click on the right puts more below it.
        let texts = draw(&mut editor, &context, Vec::new());
        let piece = texts.iter().find(|(text, _)| text == "Turn it").unwrap().1;
        click(&mut editor, &context, piece, PointerButton::Primary);
        draw(&mut editor, &context, Vec::new());
        assert!(code(&editor).ends_with("}\nme.turn(vec3(0.0, 90.0 * dt, 0.0));"));
        // Playing keeps it as it is.
        editor.document.script_mut(id).unwrap().code = "pub fn a() {}".into();
        editor.builds.wait(&editor.document.scripts);
        editor.run_now(Command::Play);
        draw(&mut editor, &context, typed("x"));
        assert_eq!(code(&editor), "pub fn a() {}");
    }

    #[test]
    fn rules_of_the_game_need_no_object() {
        let (mut editor, _, _) = editor();
        editor.run_now(Command::Code(CodeAct::New(Vec::new(), Start::Game)));
        assert_eq!(editor.alert, None);
        let id = editor.document.scripts.last().unwrap().id;
        assert!(editor.document.script(id).unwrap().is_game());
        editor.run_now(Command::Code(CodeAct::Attach(vec![0], id)));
        assert!(editor.alert.take().unwrap().contains("no object"));
    }

    #[test]
    fn a_new_file_leads_to_the_game() {
        let (mut editor, context, _) = editor();
        editor.run_now(Command::Code(CodeAct::New(Vec::new(), Start::Script)));
        let id = editor.document.scripts.last().unwrap().id;
        editor.document.objects[0].scripts.clear();
        editor.run_now(Command::Code(CodeAct::Open(id)));
        editor.builds.wait(&editor.document.scripts);
        let place = |texts: &[(String, Pos2)], wanted: &str| {
            let found = texts.iter().find(|(text, _)| text.starts_with(wanted));
            found.unwrap_or_else(|| panic!("{wanted}: {texts:?}")).1
        };
        // Playing says what is missing.
        editor.run_now(Command::Play);
        assert!(editor.play == Play::Stopped);
        assert!(editor.alert.take().unwrap().contains("Choose Object"));
        // What falls needs no code to be played.
        editor.document.objects[1].body = Body::Moving;
        editor.run_now(Command::Play);
        assert!(editor.play == Play::Playing);
        editor.run_now(Command::Stop);
        editor.document.objects[1].body = Body::None;
        editor.run_now(Command::Code(CodeAct::Open(id)));
        let texts = draw(&mut editor, &context, Vec::new());
        place(&texts, "This code is on no object");
        let choose = place(&texts, "Choose Object");
        click(&mut editor, &context, choose, PointerButton::Primary);
        let texts = draw(&mut editor, &context, Vec::new());
        let name = editor.document.objects[1].name.clone();
        let object = texts.iter().rfind(|(text, _)| *text == name).unwrap().1;
        click(&mut editor, &context, object, PointerButton::Primary);
        editor.run_commands();
        assert_eq!(editor.document.objects[1].scripts[0].script, id);
        draw(&mut editor, &context, Vec::new());
        let texts = draw(&mut editor, &context, Vec::new());
        place(&texts, "The code is compiled");
        let play = place(&texts, "Play  F5");
        click(&mut editor, &context, play, PointerButton::Primary);
        editor.run_commands();
        assert!(editor.play == Play::Playing && editor.game.is_some());
    }

    #[test]
    fn problems_are_listed_and_stop_the_game() {
        let (mut editor, context, id) = editor();
        editor.document.script_mut(id).unwrap().code = "\n\nfn a() { b(); }".into();
        editor.builds.wait(&editor.document.scripts);
        editor.run_now(Command::Play);
        assert!(editor.play == Play::Stopped && editor.game.is_none());
        assert_eq!(editor.codes.shown, Some(id));
        editor.alert = None;
        let texts = draw(&mut editor, &context, Vec::new());
        let problem = texts
            .iter()
            .find(|(text, _)| text.starts_with("script.rs:3"));
        assert!(problem.is_some(), "{texts:?}");
    }

    #[test]
    fn the_inspector_shows_and_adds_scripts() {
        let (mut editor, context, id) = editor();
        draw(&mut editor, &context, Vec::new());
        let texts = draw(&mut editor, &context, Vec::new());
        for wanted in ["Script", "script.rs", "Speed", "Add Script"] {
            assert!(
                texts.iter().any(|(text, _)| text == wanted),
                "{wanted}: {texts:?}"
            );
        }
        assert!(editor.document.objects[0].scripts[0].values.is_empty());
        editor.run_now(Command::Select(Some(1)));
        draw(&mut editor, &context, Vec::new());
        let texts = draw(&mut editor, &context, Vec::new());
        let add = texts
            .iter()
            .find(|(text, _)| text == "Add Script")
            .unwrap()
            .1;
        click(&mut editor, &context, add, PointerButton::Primary);
        let texts = draw(&mut editor, &context, Vec::new());
        assert!(texts.iter().any(|(text, _)| text == "New Script"));
        let mut files = texts.iter().filter(|(text, _)| text == "Script");
        let file = files.next().unwrap().1;
        click(&mut editor, &context, file, PointerButton::Primary);
        editor.run_commands();
        assert_eq!(editor.document.objects[1].scripts[0].script, id);
        editor.finish_frame(false);
        editor.run_now(Command::Undo);
        assert!(editor.document.objects[1].scripts.is_empty());
        // Looking at a large number leaves it as it is.
        let code = editor.document.scripts[0].code.replace("90.0", "1e9");
        editor.document.script_mut(id).unwrap().code = code;
        editor.builds.wait(&editor.document.scripts);
        editor.run_now(Command::Select(Some(0)));
        draw(&mut editor, &context, Vec::new());
        draw(&mut editor, &context, Vec::new());
        assert!(editor.document.objects[0].scripts[0].values.is_empty());
    }
}
