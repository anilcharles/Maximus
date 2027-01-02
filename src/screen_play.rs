//! Screens over a game that plays: which are open, what the mouse, the keys and a controller do in them, and
//! how they are drawn. The editor of screens draws them with the same code.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, channel},
    },
    time::Duration,
};

use egui::{
    Align, Color32, CornerRadius, Galley, Id, Painter, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Ui, Vec2, pos2, text::LayoutJob, vec2,
};

use crate::{
    editor::{Editor, Level, Play},
    game::{Button as Key, Memories},
    screens::{
        Act, Button, Extent, Fit, Kind, Look, Opens, Order, Paint, Part, Place, Plan, ScreenAsset,
        Side, Values, Words, filled, fullness, inside_button, next_button,
    },
    widgets::{bold, font},
};

/// The screen that lists the saved games. No asset has this id.
const SAVED_GAMES: u32 = u32::MAX;
/// How many of them it shows.
const MOST_SAVED: usize = 8;
/// How long a button looks pressed that was pressed with a key, in seconds.
const SEEN_PRESSED: f64 = 0.12;
/// No picture is larger on the graphics card.
const LARGEST_PICTURE: u32 = 2048;

/// A screen that is open in the game.
struct Open {
    screen: Arc<ScreenAsset>,
    chosen: Option<u32>,
    /// A button that was pressed with a key, and until when it looks like it.
    pressed: Option<(u32, f64)>,
    /// Where the buttons were when it was drawn last.
    buttons: Vec<(u32, Rect)>,
    /// The names of the saved games in the order of their buttons.
    saved: Vec<String>,
}

/// All screens over the game.
#[derive(Default)]
pub struct Overlay {
    /// The last one is in front.
    open: Vec<Open>,
    pub pictures: Pictures,
    /// The mouse and the keys belong to a screen.
    takes: bool,
    /// What goes back to the game afterwards: the mouse, and flying without scripts.
    gives_back: [bool; 2],
    /// A new game in the scene that has the main menu doesn't begin with it.
    skips_menus: bool,
    /// Code opened one that isn't there, which is said once.
    said: bool,
    /// Goes on while the game waits, in seconds.
    clock: f64,
}

impl Overlay {
    /// The one with buttons that is in front.
    fn front(&self) -> Option<usize> {
        (self.open.iter()).rposition(|open| open.screen.has_buttons())
    }

    /// Call for every frame.
    pub fn go_on(&mut self, seconds: f32) {
        self.clock += f64::from(seconds);
    }

    pub fn names(&self) -> Vec<String> {
        let open = self.open.iter();
        open.map(|open| open.screen.name.clone()).collect()
    }

    pub fn pauses(&self) -> bool {
        self.open.iter().any(|open| open.screen.pauses)
    }

    /// The last one that hides the others.
    fn alone(&self) -> Option<usize> {
        self.open.iter().rposition(|open| open.screen.alone)
    }

    /// If the text that scripts show would be in the way.
    pub fn hides_text(&self) -> bool {
        self.alone().is_some()
    }

    pub fn has_any(&self) -> bool {
        !self.open.is_empty()
    }

    pub fn takes_input(&self) -> bool {
        self.takes
    }

    fn show(&mut self, screen: Arc<ScreenAsset>) {
        self.open.retain(|open| open.screen.id != screen.id);
        self.open.push(Open {
            screen,
            chosen: None,
            pressed: None,
            buttons: Vec::new(),
            saved: Vec::new(),
        });
    }
}

/// How the buttons of a screen are, for drawing.
#[derive(Default)]
pub struct Buttons<'a> {
    pub chosen: Option<u32>,
    pub pressed: Option<u32>,
    /// If one can't be pressed now.
    pub is_off: Option<&'a dyn Fn(&Act) -> bool>,
}

impl Buttons<'_> {
    fn is_off(&self, act: &Act) -> bool {
        self.is_off.is_some_and(|is_off| is_off(act))
    }
}

/// Images in their own shape and with what is transparent, for screens. They are read on other threads.
#[derive(Default)]
pub struct Pictures {
    known: HashMap<PathBuf, Known>,
}

enum Known {
    Reading(Receiver<Option<egui::ColorImage>>),
    Read(Option<TextureHandle>),
}

impl Pictures {
    /// Reads all of them again, because files may have changed.
    pub fn clear(&mut self) {
        self.known.clear();
    }

    fn get(&mut self, ctx: &egui::Context, path: &Path) -> Option<&TextureHandle> {
        if !self.known.contains_key(path) {
            let (send, receive) = channel();
            let (file, ctx) = (path.to_path_buf(), ctx.clone());
            std::thread::spawn(move || {
                let _ = send.send(read_picture(&file));
                ctx.request_repaint();
            });
            self.known.insert(path.into(), Known::Reading(receive));
        }
        let known = self.known.get_mut(path)?;
        if let Known::Reading(receive) = known {
            let read = match receive.try_recv() {
                Ok(read) => read,
                Err(TryRecvError::Disconnected) => None,
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(30));
                    return None;
                }
            };
            let options = TextureOptions::LINEAR.with_mipmap_mode(None);
            let name = path.display().to_string();
            *known = Known::Read(read.map(|read| ctx.load_texture(name, read, options)));
        }
        match known {
            Known::Read(read) => read.as_ref(),
            Known::Reading(_) => None,
        }
    }
}

fn read_picture(path: &Path) -> Option<egui::ColorImage> {
    let read = image::ImageReader::open(path).and_then(|file| file.with_guessed_format());
    let read = read.map_err(|error| error.to_string());
    let read = read.and_then(|file| file.decode().map_err(|error| error.to_string()));
    let read = read.inspect_err(|error| log::warn!("could not read {}: {error}", path.display()));
    let mut picture = read.ok()?;
    if picture.width().max(picture.height()) > LARGEST_PICTURE {
        let filter = image::imageops::FilterType::Triangle;
        picture = picture.resize(LARGEST_PICTURE, LARGEST_PICTURE, filter);
    }
    let pixels = picture.to_rgba8();
    let size = [pixels.width() as usize, pixels.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, &pixels))
}

fn written(painter: &Painter, words: &Words, text: &str, scale: f32, wide: f32) -> Arc<Galley> {
    let size = words.size * scale;
    let font = if words.bold { bold(size) } else { font(size) };
    let mut job = LayoutJob::simple(text.into(), font, Color32::PLACEHOLDER, wide);
    job.halign = match words.align {
        Side::Start => Align::Min,
        Side::Middle => Align::Center,
        Side::End => Align::Max,
    };
    painter.layout_job(job)
}

fn faded(color: Paint, part: f32) -> Color32 {
    color.color().gamma_multiply(part)
}

fn surface(painter: &Painter, rect: Rect, look: &Look, scale: f32, part: f32) {
    let corners = round(rect, look.corners * scale);
    let line = Stroke::new(look.outline * scale, faded(look.outline_color, part));
    painter.rect(
        rect,
        corners,
        faded(look.color, part),
        line,
        StrokeKind::Inside,
    );
}

/// Corners can't be rounder than half of the side.
fn round(rect: Rect, corners: f32) -> CornerRadius {
    let most = rect.size().min_elem() / 2.0;
    CornerRadius::same(corners.min(most).clamp(0.0, 255.0) as u8)
}

fn write_in(painter: &Painter, rect: Rect, words: &Words, text: &str, color: Color32, scale: f32) {
    let galley = written(painter, words, text, scale, rect.width() + 1.0);
    let left = match words.align {
        Side::Start => rect.left(),
        Side::Middle => rect.center().x,
        Side::End => rect.right(),
    };
    let top = rect.center().y - galley.size().y / 2.0;
    painter.galley(pos2(left, top), galley, color);
}

/// Draws a screen into a part of the window, and says where each of its parts is.
pub fn paint_screen(
    painter: &Painter,
    screen: &ScreenAsset,
    images: &dyn Fn(u32) -> Option<PathBuf>,
    pictures: &mut Pictures,
    rect: Rect,
    values: &dyn Values,
    buttons: &Buttons,
) -> Vec<(u32, Rect)> {
    let room = Plan::room(rect.size());
    let scale = rect.width() / room.x.max(1.0);
    let measure = |words: &Words, text: &str, wide: f32| {
        // A hair more, so that what just fits stays in one line.
        let size = written(painter, words, text, scale, wide * scale + 1.0).size();
        (size / scale).min(vec2(wide, f32::INFINITY))
    };
    let plan = Plan {
        values,
        measure: &measure,
    };
    if screen.darkens > 0.0 {
        let black = Color32::from_black_alpha((screen.darkens * 255.0) as u8);
        painter.rect_filled(rect, 0.0, black);
    }
    let placed = plan.lay_out(screen, room).into_iter();
    let placed = placed.map(|(part, at)| {
        let at = Rect::from_min_size(rect.min + at.min.to_vec2() * scale, at.size() * scale);
        match &part.kind {
            Kind::Panel { look, .. } => surface(painter, at, look, scale, 1.0),
            Kind::Text(words) => {
                let text = filled(&words.text, values);
                write_in(painter, at, words, &text, words.color.color(), scale);
            }
            Kind::Bar {
                value,
                full,
                color,
                look,
            } => {
                surface(painter, at, look, scale, 1.0);
                let mut filled = at;
                filled.set_width(at.width() * fullness(value, full, values));
                // What is cut off keeps its round start.
                let corners = round(at, look.corners * scale);
                let own = painter.with_clip_rect(filled.intersect(painter.clip_rect()));
                own.rect_filled(at, corners, color.color());
            }
            Kind::Picture {
                image,
                fit,
                color,
                corners,
            } => {
                let texture =
                    (image.and_then(images)).and_then(|path| pictures.get(painter.ctx(), &path));
                if let Some(texture) = texture {
                    let (at, uv) = fitted(at, texture.resolution_vec2(), *fit);
                    let shape = egui::epaint::RectShape::filled(
                        at,
                        round(at, corners * scale),
                        color.color(),
                    );
                    painter.add(shape.with_texture(texture.id(), uv));
                }
            }
            Kind::Button(button) => {
                let own = match Some(part.id) {
                    id if id == buttons.pressed => &button.pressed,
                    id if id == buttons.chosen => &button.chosen,
                    _ => &button.normal,
                };
                let strength = if buttons.is_off(&button.act) {
                    0.35
                } else {
                    1.0
                };
                surface(painter, at, &own.look, scale, strength);
                let text = filled(&button.words.text, values);
                let inside = inside_button(at, scale);
                let color = faded(own.text_color, strength);
                write_in(painter, inside, &button.words, &text, color, scale);
            }
        }
        (part.id, at)
    });
    placed.collect()
}

/// Where a picture of this size is drawn, and which part of it.
fn fitted(rect: Rect, size: Vec2, fit: Fit) -> (Rect, Rect) {
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let parts = rect.size() / size.max(Vec2::splat(1.0));
    match fit {
        Fit::Stretch => (rect, whole),
        Fit::Inside => {
            let size = size * parts.min_elem();
            (Rect::from_center_size(rect.center(), size), whole)
        }
        Fit::Fill => {
            let seen = parts / parts.max_elem().max(1e-6);
            (rect, Rect::from_center_size(whole.center(), seen))
        }
    }
}

/// Lists the saved games, in the look of the button that opened it.
fn saved_games_screen(names: &[(String, String)], model: &Button) -> ScreenAsset {
    let mut screen = ScreenAsset::ready_made(1, "", 0);
    (screen.id, screen.name) = (SAVED_GAMES, "Saved Games".into());
    (screen.opens, screen.darkens) = (Opens::ByCode, 0.6);
    let row = |name: &str, text: String, act: Act| {
        let mut part = Part::new(4);
        part.name = name.into();
        part.place = Place {
            extent: [Extent::Room, Extent::Fixed],
            ..part.place
        };
        let mut button = model.clone();
        button.act = act;
        button.words.text = text;
        button.words.align = Side::Start;
        part.kind = Kind::Button(Box::new(button));
        part
    };
    // Names can have brackets, which are no values.
    let plain = |text: &str| text.replace(['{', '}'], "");
    let rows = names.iter();
    let rows =
        rows.map(|(name, when)| row(name, format!("{}   {when}", plain(name)), Act::Nothing));
    let mut rows: Vec<Part> = rows.collect();
    rows.push(row("Back", "Back".into(), Act::Back));
    if let Some(middle) = screen.parts.first_mut() {
        middle.place.size[0] = 860.0;
        if let Some(Kind::Text(words)) = middle.parts.first_mut().map(|title| &mut title.kind) {
            words.text = "Saved Games".into();
        }
        if let Some(menu) = middle.parts.get_mut(1) {
            menu.parts.clear();
        }
    }
    let menu = screen.all_parts().into_iter();
    let mut menu = menu.filter(|part| {
        matches!(
            part.kind,
            Kind::Panel {
                order: Order::Column,
                ..
            }
        )
    });
    let menu = menu.next_back().map(|part| part.id);
    for row in rows {
        screen.put(row, menu, usize::MAX);
    }
    screen
}

impl Editor {
    /// What the scripts remember, for the texts and bars of screens.
    fn remembered(&self, name: &str) -> Option<String> {
        self.game.as_ref()?.memories().get(name).cloned()
    }

    /// Opens what is seen from the start of this scene.
    pub fn begin_screens(&mut self) {
        let skips = std::mem::take(&mut self.overlay.skips_menus);
        self.overlay.open.clear();
        (self.overlay.takes, self.overlay.said) = (false, false);
        self.overlay.pictures.clear();
        if self.example.is_some() {
            return;
        }
        let scene = self.scene_number(self.scenes.place());
        // Menus are in front of health bars.
        let (menus, others): (Vec<_>, Vec<_>) = (self.document.screens.iter())
            .filter(|screen| screen.opens_with(scene))
            .partition(|screen| screen.has_buttons());
        for screen in others
            .into_iter()
            .chain(menus.into_iter().filter(|_| !skips))
        {
            self.overlay.show(screen.clone());
        }
        self.share_input();
    }

    pub fn end_screens(&mut self) {
        self.overlay.open.clear();
        self.overlay.takes = false;
    }

    /// Gives the mouse and the keys to the screen in front, or back to the game.
    fn share_input(&mut self) {
        let takes = self.overlay.front().is_some() && self.play != Play::Stopped;
        if takes == self.overlay.takes {
            return;
        }
        self.overlay.takes = takes;
        if takes {
            self.overlay.gives_back = [self.grabbed, self.flying];
            (self.grabbed, self.flying) = (false, false);
            self.walk.halt();
            if let Some(game) = &mut self.game {
                game.input.clear();
            }
        } else {
            let [grabbed, flying] = self.overlay.gives_back;
            self.grabbed = grabbed && self.game.is_some();
            self.flying = flying && self.game.is_none();
        }
    }

    /// The mouse is for the game once no screen needs it any more.
    pub fn grab_after_screens(&mut self, grabs: bool) {
        match self.overlay.takes {
            true => self.overlay.gives_back[0] |= grabs,
            false => self.grabbed = grabs && self.game.is_some(),
        }
    }

    pub fn would_grab(&self) -> bool {
        self.grabbed || self.overlay.takes && self.overlay.gives_back[0]
    }

    /// If the keys are for a screen in front of the game.
    pub fn is_screen_asking(&self) -> bool {
        let is_menu_open = self.player.is_some() && self.is_player_menu_open();
        self.overlay.takes && self.play == Play::Playing && !is_menu_open && !self.is_asking()
    }

    fn open_screen_in_game(&mut self, id: u32) {
        if let Some(screen) = self.document.screen(id).cloned() {
            self.overlay.show(screen);
            self.share_input();
        }
    }

    /// Does what scripts asked for. Names are as in the assets.
    pub fn follow_screen_orders(&mut self) {
        let Some(game) = &mut self.game else { return };
        for (opens, name) in game.take_screen_orders() {
            let known = self.document.screens.iter();
            let id = known
                .filter(|screen| screen.name == name)
                .map(|screen| screen.id)
                .next();
            match id {
                Some(id) if opens => self.open_screen_in_game(id),
                Some(id) => self.close_screen_in_game(id),
                None if !std::mem::replace(&mut self.overlay.said, true) => {
                    self.say(Level::Warning, format!("There is no screen called {name}."));
                }
                None => {}
            }
        }
        let names = self.overlay.names();
        if let Some(game) = &mut self.game {
            game.know_screens(names);
        }
    }

    fn close_screen_in_game(&mut self, id: u32) {
        self.overlay.open.retain(|open| open.screen.id != id);
        self.share_input();
    }

    /// Opens the pause menu of the project, if it has one and no other screen has the keys.
    pub fn open_pause_screen(&mut self) -> bool {
        if self.play != Play::Playing || self.overlay.takes || self.example.is_some() {
            return false;
        }
        let mut screens = self.document.screens.iter();
        let screen = screens.find(|screen| screen.opens == Opens::WithEsc);
        let Some(id) = screen.map(|screen| screen.id) else {
            return false;
        };
        self.open_screen_in_game(id);
        true
    }

    /// Closes the screen in front. One that was there from the start of the scene stays.
    pub fn leave_screen(&mut self) -> bool {
        let Some(front) = self.overlay.front() else {
            return false;
        };
        let screen = &self.overlay.open[front].screen;
        if matches!(screen.opens, Opens::WithScenes(_)) {
            return false;
        }
        self.close_screen_in_game(screen.id);
        true
    }

    /// A key or a button of a controller for the screen in front.
    pub fn screen_key(&mut self, key: Key) {
        use winit::keyboard::KeyCode as Code;

        use crate::controllers::Pad;
        match key {
            Key::Key(Code::ArrowUp | Code::KeyW) => self.move_in_screen(vec2(0.0, -1.0)),
            Key::Key(Code::ArrowDown | Code::KeyS) => self.move_in_screen(vec2(0.0, 1.0)),
            Key::Key(Code::ArrowLeft | Code::KeyA) => self.move_in_screen(vec2(-1.0, 0.0)),
            Key::Key(Code::ArrowRight | Code::KeyD) => self.move_in_screen(vec2(1.0, 0.0)),
            Key::Key(Code::Enter | Code::NumpadEnter | Code::Space) | Key::Pad(Pad::A) => {
                self.press_in_screen();
            }
            Key::Pad(Pad::B | Pad::Start) => {
                self.leave_screen();
            }
            _ => {}
        }
    }

    pub fn move_in_screen(&mut self, way: Vec2) {
        let Some(front) = self.overlay.front() else {
            return;
        };
        let open = &mut self.overlay.open[front];
        open.chosen = next_button(&open.buttons, open.chosen, way).or(open.chosen);
    }

    fn press_in_screen(&mut self) {
        let Some(front) = self.overlay.front() else {
            return;
        };
        let now = self.screen_clock();
        let open = &mut self.overlay.open[front];
        if let Some(chosen) = open.chosen {
            open.pressed = Some((chosen, now + SEEN_PRESSED));
            self.act_in_screen(chosen);
        }
    }

    /// The time that goes on while the game waits.
    fn screen_clock(&self) -> f64 {
        self.overlay.clock
    }

    /// If there is nothing that a button could do now.
    fn is_act_off(&self, act: &Act, has_saved: bool) -> bool {
        match act {
            Act::Continue | Act::SavedGames => !has_saved,
            _ => false,
        }
    }

    fn act_in_screen(&mut self, part: u32) {
        let Some(front) = self.overlay.front() else {
            return;
        };
        let open = &self.overlay.open[front];
        let screen = open.screen.clone();
        let Some(pressed) = screen.part(part) else {
            return;
        };
        let Kind::Button(button) = &pressed.kind else {
            return;
        };
        if screen.id == SAVED_GAMES && button.act == Act::Nothing {
            if let Some(name) = open
                .saved
                .iter()
                .find(|name| **name == pressed.name)
                .cloned()
            {
                self.go_on_with_saved(Some(&name));
            }
            return;
        }
        let has_saved = !self.saves().get().is_empty();
        if self.is_act_off(&button.act, has_saved) {
            return;
        }
        if screen.id != SAVED_GAMES
            && let Some(game) = &mut self.game
        {
            game.press(&mut self.physics, &screen.name, &pressed.name);
        }
        match &button.act {
            Act::Nothing => {}
            Act::Back => self.close_screen_in_game(screen.id),
            Act::OpenScreen(id) => self.open_screen_in_game(*id),
            Act::NewGame(scene) => {
                let place = self.scene_after(*scene);
                self.overlay.skips_menus = place == self.scenes.place();
                self.go_to_scene(place, Memories::new());
            }
            Act::GoToScene(scene) => {
                let memories = self.game.as_ref().map(|game| game.memories().clone());
                self.go_to_scene(self.scene_after(*scene), memories.unwrap_or_default());
            }
            Act::Continue => self.go_on_with_saved(None),
            Act::SavedGames => {
                let saves = self.saves();
                let saves = saves.get();
                let games = saves.games().into_iter().take(MOST_SAVED);
                let games: Vec<_> = games.map(|game| (game.name.clone(), game.when())).collect();
                drop(saves);
                self.overlay
                    .show(Arc::new(saved_games_screen(&games, button)));
                if let Some(open) = self.overlay.open.last_mut() {
                    open.saved = games.into_iter().map(|(name, _)| name).collect();
                }
                self.share_input();
            }
            Act::Settings => {
                if !self.open_player_settings() {
                    self.say(
                        Level::Info,
                        "The settings open in an exported game. Here they are in the Render tab and the Mixer.",
                    );
                }
            }
            Act::Quit => self.game_quits(),
        }
    }

    /// The place of a scene by its lasting number, or the one after this.
    fn scene_after(&self, number: Option<u64>) -> usize {
        let count = self.scenes.count().max(1);
        let mut places = 0..count;
        number
            .and_then(|number| places.find(|place| self.scene_number(*place) == number))
            .unwrap_or((self.scenes.place() + 1) % count)
    }

    fn go_on_with_saved(&mut self, name: Option<&str>) {
        let saves = self.saves();
        let saves = saves.get();
        let game = match name {
            Some(name) => saves.game(name),
            None => saves.games().first().copied(),
        };
        let Some(game) = game.cloned() else { return };
        drop(saves);
        match self.stage(Memories::new()).find(&game) {
            Some(place) => self.go_to_scene(place, game.values),
            None => self.say(
                Level::Warning,
                format!("The scene {} of {} is gone.", game.scene, game.name),
            ),
        }
    }

    /// Draws all open screens over the game, and lets the mouse use the one in front.
    pub fn show_screens(&mut self, ui: &mut Ui, rect: Rect) {
        if self.play == Play::Stopped || !self.overlay.has_any() {
            return;
        }
        let (front, asks) = (self.overlay.front(), self.is_screen_asking());
        let now = self.screen_clock();
        let has_saved = front.is_some() && !self.saves().get().is_empty();
        let mut overlay = std::mem::take(&mut self.overlay);
        let (moved, held) = ui.input(|input| {
            let pointer = &input.pointer;
            (pointer.delta() != Vec2::ZERO, pointer.primary_down())
        });
        let mut clicked = None;
        // What was opened over it, such as the saved games, is still seen.
        let first = overlay.alone().unwrap_or(0);
        for (index, open) in overlay.open.iter_mut().enumerate().skip(first) {
            let asks = asks && front == Some(index);
            let off = |act: &Act| self.is_act_off(act, has_saved);
            let values = |name: &str| self.remembered(name);
            let images = |id: u32| self.document.image(id).map(|image| image.file.clone());
            let pressed = open.pressed.filter(|(_, until)| *until > now);
            let under = |(id, at): &(u32, Rect)| {
                let id = Id::unique(("game screen", open.screen.id, *id));
                ui.interact(at.intersect(rect), id, Sense::click())
            };
            let mut mouse_presses = None;
            if asks {
                for button in &open.buttons {
                    let response = under(button);
                    // A mouse that lies still doesn't take the choice away from the keys.
                    if response.hovered() && (moved || held) {
                        open.chosen = Some(button.0);
                    }
                    if response.is_pointer_button_down_on() {
                        mouse_presses = Some(button.0);
                    }
                    if response.clicked() {
                        clicked = Some(button.0);
                    }
                }
            }
            let buttons = Buttons {
                chosen: open.chosen.filter(|_| asks),
                pressed: mouse_presses.or(pressed.map(|(id, _)| id)),
                is_off: Some(&off),
            };
            let painter = ui.painter_at(rect);
            let pictures = &mut overlay.pictures;
            let screen = &open.screen;
            let placed = paint_screen(&painter, screen, &images, pictures, rect, &values, &buttons);
            let can = |id: u32| {
                let part = screen.part(id);
                part.is_some_and(
                    |part| matches!(&part.kind, Kind::Button(button) if !off(&button.act)),
                )
            };
            open.buttons = placed.into_iter().filter(|(id, _)| can(*id)).collect();
            let is_there = |id: &u32| open.buttons.iter().any(|(known, _)| known == id);
            open.chosen = open.chosen.filter(is_there);
            if asks && open.chosen.is_none() {
                open.chosen = open.buttons.first().map(|(id, _)| *id);
                ui.request_repaint();
            }
            if pressed.is_some() {
                ui.request_repaint();
            }
        }
        self.overlay = overlay;
        if let Some(part) = clicked {
            self.act_in_screen(part);
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::{PointerButton, Pos2};
    use winit::keyboard::KeyCode;

    use super::*;
    use crate::{
        controllers::Pad,
        editor::Command,
        editor_ui::tests::{Texts, click, draw},
        screen_ui::ScreenAct,
    };

    /// A scene with a main menu, a pause menu and a health bar.
    fn with_screens() -> Editor {
        let mut editor = Editor::new(None, None);
        for kind in 0..3 {
            editor.run_now(Command::Screen(ScreenAct::New(kind)));
        }
        editor
    }

    fn find(texts: &Texts, text: &str) -> Option<Pos2> {
        // Only over the scene: the assets and the inspector have small pictures of the screens.
        let scene = Rect::from_min_max(pos2(246.0, 120.0), pos2(960.0, 510.0));
        let mut all = texts.iter();
        let found = all.rfind(|(known, at)| known == text && scene.contains(*at));
        found.map(|(_, at)| *at)
    }

    fn key(editor: &mut Editor, key: KeyCode) {
        editor.screen_key(Key::Key(key));
    }

    #[test]
    fn menus_open_pause_and_close() {
        let mut editor = with_screens();
        let context = egui::Context::default();
        crate::widgets::apply_style(&context);
        draw(&mut editor, &context, Vec::new());
        editor.run_now(Command::Play);
        assert_eq!(editor.overlay.names(), ["Health and Points", "Main Menu"]);
        assert!(editor.overlay.pauses() && editor.is_screen_asking());
        draw(&mut editor, &context, Vec::new());
        let texts = draw(&mut editor, &context, Vec::new());
        // The health bar would be in the way.
        assert!(find(&texts, "New Game").is_some() && find(&texts, "Points").is_none());
        // Nothing was saved, so the first button that can be pressed is the second one.
        let chosen = |editor: &Editor| {
            let open = &editor.overlay.open[editor.overlay.front().unwrap()];
            open.screen.part(open.chosen.unwrap()).unwrap().name.clone()
        };
        assert_eq!(chosen(&editor), "New Game");
        key(&mut editor, KeyCode::ArrowDown);
        assert_eq!(chosen(&editor), "Settings");
        // It is there from the start, so Esc doesn't close it.
        assert!(!editor.leave_screen());

        click(
            &mut editor,
            &context,
            find(&texts, "New Game").unwrap(),
            PointerButton::Primary,
        );
        assert_eq!(editor.overlay.names(), ["Health and Points"]);
        assert!(!editor.is_screen_asking() && !editor.overlay.pauses());
        let texts = draw(&mut editor, &context, Vec::new());
        assert!(find(&texts, "Points").is_some() && find(&texts, "New Game").is_none());

        assert!(editor.open_pause_screen() && !editor.open_pause_screen());
        assert!(editor.overlay.pauses());
        draw(&mut editor, &context, Vec::new());
        draw(&mut editor, &context, Vec::new());
        assert_eq!(chosen(&editor), "Continue");
        editor.screen_key(Key::Pad(Pad::A));
        assert!(!editor.overlay.pauses());
        // Start and B close it too.
        assert!(editor.open_pause_screen());
        editor.screen_key(Key::Pad(Pad::B));
        assert!(!editor.overlay.pauses());
        editor.run_now(Command::Stop);
        assert!(!editor.overlay.has_any() && !editor.overlay.takes_input());
    }

    #[test]
    fn saved_games_are_listed_over_the_menu() {
        let games = [("Slot {1}".to_string(), "today".to_string())];
        let screen = saved_games_screen(&games, &Button::default());
        screen.check().unwrap();
        let buttons = screen
            .all_parts()
            .into_iter()
            .filter(|part| part.is_button());
        let texts = buttons.filter_map(|part| Some(part.kind.words()?.text.clone()));
        assert_eq!(texts.collect::<Vec<_>>(), ["Slot 1   today", "Back"]);
    }
}
