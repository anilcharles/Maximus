//! Screens over a game that plays: which are open, what the mouse, the keys and a controller do in them, and
//! how they are drawn. The editor of screens draws them with the same code.

use std::{
    cell::RefCell,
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
    hearing::{At, INTERFACE, Order as SoundOrder},
    screens::{
        Act, Button, Extent, Fit, Kind, Look, Opens, Order, Paint, Part, Place, Plan, ScreenAsset,
        Side, Spots, Values, Words, filled, fullness, inside_button, keys_called, next_button,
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

/// How fast bars and buttons get to where they should be: the part of the way in a second, over and over.
const QUICKNESS: f32 = 16.0;

/// A screen that is open in the game.
struct Open {
    screen: Arc<ScreenAsset>,
    /// It has buttons that are seen now.
    asks: bool,
    /// When it was opened, or when it was closed if it still fades.
    since: f64,
    motion: RefCell<Motion>,
    chosen: Option<u32>,
    /// A button that was pressed with a key, and until when it looks like it.
    pressed: Option<(u32, f64)>,
    /// Where the buttons were when it was drawn last.
    buttons: Vec<(u32, Rect)>,
    /// The names of the saved games in the order of their buttons.
    saved: Vec<String>,
}

/// Lets lengths and colors get to where they should be little by little.
#[derive(Default)]
pub struct Motion {
    values: HashMap<(u32, u8), f32>,
    /// When it went on last, and how much time there was since then.
    at: f64,
    passed: f32,
    /// If something isn't there yet.
    pub moves: bool,
}

impl Motion {
    /// Call before everything is drawn.
    fn go_on(&mut self, now: f64) {
        self.passed = (now - self.at) as f32;
        (self.at, self.moves) = (now, false);
    }

    /// Something new is there at once.
    fn to(&mut self, part: u32, what: u8, aim: f32) -> f32 {
        let value = self.values.entry((part, what)).or_insert(aim);
        *value += (aim - *value) * (1.0 - (-self.passed * QUICKNESS).exp());
        if (*value - aim).abs() < 0.002 {
            *value = aim;
        } else {
            self.moves = true;
        }
        *value
    }
}

/// All screens over the game.
#[derive(Default)]
pub struct Overlay {
    /// The last one is in front.
    open: Vec<Open>,
    /// Those that were closed and are still seen for a moment.
    leaving: Vec<Open>,
    /// What should be heard next.
    sounds: Vec<u32>,
    /// What players set in a game without scripts, which has nothing else to remember it.
    pub values: Memories,
    pub pictures: Pictures,
    /// The mouse and the keys belong to a screen.
    takes: bool,
    /// What goes back to the game afterwards: the mouse, and flying without scripts.
    gives_back: [bool; 2],
    /// The next scene doesn't begin with its main menu, because the game goes on or begins right away.
    pub skips_menus: bool,
    /// Code opened one that isn't there, which is said once.
    said: bool,
    /// Goes on while the game waits, in seconds.
    clock: f64,
}

impl Overlay {
    /// The one with buttons that is in front. What is hidden by another one doesn't count.
    fn front(&self) -> Option<usize> {
        let first = self.alone().unwrap_or(0);
        let front = self.open.iter().rposition(|open| open.asks);
        front.filter(|front| *front >= first)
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

    /// Starts the sounds of buttons.
    pub fn take_sounds(&mut self) -> impl Iterator<Item = SoundOrder> {
        let sounds = std::mem::take(&mut self.sounds).into_iter();
        sounds.map(|sound| SoundOrder::Play(INTERFACE, sound, At::Everywhere))
    }

    fn is_open(&self, id: u32) -> bool {
        self.open.iter().any(|open| open.screen.id == id)
    }

    fn close(&mut self, id: u32) {
        let Some(place) = self.open.iter().position(|open| open.screen.id == id) else {
            return;
        };
        let mut open = self.open.remove(place);
        if open.screen.fades > 0.0 {
            // One that isn't all there yet goes from where it is.
            let seen = open.strength(self.clock, false);
            open.since = self.clock - f64::from((1.0 - seen) * open.screen.fades);
            self.leaving.push(open);
        }
    }

    fn show(&mut self, screen: Arc<ScreenAsset>) {
        let known = self.open.iter();
        let place = known
            .into_iter()
            .position(|open| open.screen.id == screen.id);
        if let Some(place) = place {
            let known = self.open.remove(place);
            if Arc::ptr_eq(&known.screen, &screen) {
                // It only gets to the front.
                self.open.push(known);
                return;
            }
        }
        self.leaving.retain(|open| open.screen.id != screen.id);
        self.open.push(Open {
            asks: screen.has_buttons(),
            since: self.clock,
            motion: RefCell::default(),
            screen,
            chosen: None,
            pressed: None,
            buttons: Vec::new(),
            saved: Vec::new(),
        });
    }
}

impl Open {
    /// How much of it is seen, from 0 to 1.
    fn strength(&self, now: f64, leaves: bool) -> f32 {
        if self.screen.fades <= 0.0 {
            return f32::from(!leaves);
        }
        let passed = (now - self.since) as f32 / self.screen.fades;
        let seen = if leaves { 1.0 - passed } else { passed };
        seen.clamp(0.0, 1.0)
    }
}

/// How a screen is at this moment, for drawing.
#[derive(Default)]
pub struct Buttons<'a> {
    /// Without it, everything is at once where it should be.
    pub motion: Option<&'a RefCell<Motion>>,
    /// Where objects are that parts follow.
    pub spots: Option<Spots<'a>>,
    pub chosen: Option<u32>,
    pub pressed: Option<u32>,
    /// If one can't be pressed now.
    pub is_off: Option<&'a dyn Fn(&Act) -> bool>,
}

impl Buttons<'_> {
    fn moved(&self, part: u32, what: u8, aim: f32) -> f32 {
        let motion = self.motion.map(|motion| motion.borrow_mut());
        motion.map_or(aim, |mut motion| motion.to(part, what, aim))
    }

    /// The look of a slider or a switch.
    fn look_of(&self, part: u32, normal: &Look, chosen: &Look) -> Look {
        let aim = f32::from(self.chosen == Some(part));
        mixed(normal, chosen, self.moved(part, CHOSEN, aim))
    }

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

/// What `Motion` remembers of each part: how chosen and how pressed it is, and how full.
const CHOSEN: u8 = 0;
const PRESSED: u8 = 1;
const FULL: u8 = 2;

fn between(a: Paint, b: Paint, part: f32) -> Paint {
    Paint(std::array::from_fn(|index| {
        let (a, b) = (f32::from(a.0[index]), f32::from(b.0[index]));
        (a + (b - a) * part).round() as u8
    }))
}

fn mixed(a: &Look, b: &Look, part: f32) -> Look {
    let length = |a: f32, b: f32| a + (b - a) * part;
    Look {
        color: between(a.color, b.color, part),
        corners: length(a.corners, b.corners),
        outline: length(a.outline, b.outline),
        outline_color: between(a.outline_color, b.outline_color, part),
    }
}

/// Fills the left part of a bar.
fn fill(painter: &Painter, at: Rect, full: f32, corners: f32, color: Paint) {
    let mut filled = at;
    filled.set_width(at.width() * full);
    // What is cut off keeps its round start.
    let own = painter.with_clip_rect(filled.intersect(painter.clip_rect()));
    own.rect_filled(at, round(at, corners), color.color());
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
    if words.shadow.0[3] > 0 {
        let aside = Vec2::splat((words.size * scale * 0.05).max(1.0));
        let shadow = faded(words.shadow, f32::from(color.a()) / 255.0);
        painter.galley(pos2(left, top) + aside, galley.clone(), shadow);
    }
    painter.galley(pos2(left, top), galley, color);
}

/// Draws a screen into a part of the window, and says where each of its parts is.
pub fn paint_screen(
    painter: &Painter,
    screen: &ScreenAsset,
    images: &dyn Fn(Option<u32>, &str) -> Option<PathBuf>,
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
        spots: buttons.spots,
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
                let full = buttons.moved(part.id, FULL, fullness(value, full, values));
                fill(painter, at, full, look.corners * scale, *color);
            }
            Kind::Slider(own) => {
                let look = buttons.look_of(part.id, &own.normal, &own.chosen);
                surface(painter, at, &look, scale, 1.0);
                let full = buttons.moved(part.id, FULL, own.fullness(values));
                let inside = at.shrink(look.outline * scale);
                let corners = (look.corners - look.outline).max(0.0) * scale;
                fill(painter, inside, full, corners, own.color);
            }
            Kind::Switch(own) => {
                let look = buttons.look_of(part.id, &own.normal, &own.chosen);
                surface(painter, at, &look, scale, 1.0);
                let full = buttons.moved(part.id, FULL, f32::from(own.is_on(values)));
                let size = at.size() * 0.56 * full;
                let inside = Rect::from_center_size(at.center(), size);
                let corners = round(inside, look.corners * scale * 0.5);
                painter.rect_filled(inside, corners, faded(own.color, full));
            }
            Kind::Picture {
                image,
                value,
                fit,
                color,
                corners,
            } => {
                let name = Some(value.trim()).filter(|name| !name.is_empty());
                let name = name.and_then(|name| values.value(name)).unwrap_or_default();
                let texture =
                    images(*image, &name).and_then(|path| pictures.get(painter.ctx(), &path));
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
                let is = |id: Option<u32>| f32::from(id == Some(part.id));
                let chosen = buttons.moved(part.id, CHOSEN, is(buttons.chosen));
                let pressed = buttons.moved(part.id, PRESSED, is(buttons.pressed));
                let look = mixed(&button.normal.look, &button.chosen.look, chosen);
                let look = mixed(&look, &button.pressed.look, pressed);
                let color = between(button.normal.text_color, button.chosen.text_color, chosen);
                let color = between(color, button.pressed.text_color, pressed);
                let strength = if buttons.is_off(&button.act) {
                    0.35
                } else {
                    1.0
                };
                surface(painter, at, &look, scale, strength);
                let text = filled(&button.words.text, values);
                let inside = inside_button(at, scale);
                let color = faded(color, strength);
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
        let known = self.game.as_ref().map(|game| game.memories());
        let known = known.unwrap_or(&self.overlay.values).get(name).cloned();
        // Without scripts, nothing else reads what is kept.
        let kept = || self.saves().get().values().get(name).cloned();
        known.or_else(|| self.game.is_none().then(kept).flatten())
    }

    /// Takes over what a player set. Scripts can read it, and are told with the name of the part.
    fn set_in_screen(&mut self, screen: &ScreenAsset, part: &Part, value: String) {
        let Some((name, _)) = part.sets() else { return };
        if self.remembered(name).as_ref() == Some(&value) {
            return;
        }
        match &mut self.game {
            Some(game) => {
                game.set_memory(name, value, part.keeps());
                game.press(&mut self.physics, &screen.name, &part.name);
            }
            None => {
                if part.keeps() {
                    let saves = self.saves();
                    let mut saves = saves.get();
                    saves.keep(name.into(), value.clone());
                    if let Err(error) = saves.write_values(true) {
                        log::warn!("{error}");
                    }
                }
                self.overlay.values.insert(name.into(), value);
            }
        }
    }

    /// Where a point over an object of the game is in the picture, from 0 to 1.
    fn spot_over(&self, name: &str, above: f32) -> Option<Vec2> {
        let place = match &self.game {
            Some(game) => game.place_of(self.physics.as_ref()?, name.trim(), self.time),
            None => {
                let mut objects = self.document.objects.iter();
                let object = objects.find(|known| known.name == name.trim() && !known.hidden);
                object.map(|object| self.shown(object).position)
            }
        }?;
        let view = &self.viewport;
        let at = view.project(place + glam::Vec3::Y * above)?;
        Some((at - view.rect.min) / view.rect.size().max(Vec2::splat(1.0)))
    }

    /// Opens what is seen from the start of this scene.
    pub fn begin_screens(&mut self) {
        let skips = std::mem::take(&mut self.overlay.skips_menus);
        self.overlay.open.clear();
        self.overlay.leaving.clear();
        (self.overlay.takes, self.overlay.said) = (false, false);
        self.overlay.pictures.clear();
        if self.example.is_some() {
            return;
        }
        let scene = self.scene_number(self.scenes.place());
        // A game that goes on needs no menu that stops it. Menus are in front of health bars.
        let (menus, others): (Vec<_>, Vec<_>) = (self.document.screens.iter())
            .filter(|screen| screen.opens_with(scene))
            .filter(|screen| !(skips && screen.pauses && screen.has_buttons()))
            .partition(|screen| screen.has_buttons());
        for screen in others.into_iter().chain(menus) {
            self.overlay.show(screen.clone());
        }
        self.share_input();
    }

    pub fn end_screens(&mut self) {
        self.overlay.open.clear();
        self.overlay.leaving.clear();
        self.overlay.values.clear();
        self.overlay.takes = false;
    }

    /// Gives the mouse and the keys to the screen in front, or back to the game.
    fn share_input(&mut self) {
        let asks: Vec<bool> = (self.overlay.open.iter())
            .map(|open| {
                open.screen
                    .shows_buttons(&|name: &str| self.remembered(name))
            })
            .collect();
        for (open, asks) in self.overlay.open.iter_mut().zip(asks) {
            open.asks = asks;
        }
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
                // Scripts may say it in every step.
                Some(id) if opens && self.overlay.is_open(id) => {}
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
        self.overlay.close(id);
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
        if self.overlay.is_open(id) {
            // It has nothing to press, which would have closed it. The editor stops the game.
            if self.player.is_some() {
                self.dismiss_screen(id);
            }
            return self.player.is_some();
        }
        self.open_screen_in_game(id);
        true
    }

    /// If Esc opens a screen of the project now.
    pub fn can_pause_with_screen(&self) -> bool {
        let screens = self.document.screens.iter();
        let mut esc = screens.filter(|screen| screen.opens == Opens::WithEsc);
        !self.overlay.takes
            && esc
                .next()
                .is_some_and(|screen| !self.overlay.is_open(screen.id))
    }

    /// A key that opens or closes a screen of the project. Returns if it did, or else it is for the game.
    pub fn screen_by_key(&mut self, key: Key) -> bool {
        let is_menu_open = self.player.is_some() && self.is_player_menu_open();
        if self.play != Play::Playing
            || self.example.is_some()
            || is_menu_open
            || self.is_asking()
            || key == Key::Mouse(0) && self.overlay.takes
        {
            return false;
        }
        let opens = |screen: &ScreenAsset| match &screen.opens {
            Opens::WithKeys(names) => names
                .iter()
                .filter_map(|name| keys_called(name))
                .any(|keys| keys.contains(&key)),
            _ => false,
        };
        let mut screens = self.document.screens.iter();
        let Some(id) = screens.find(|screen| opens(screen)).map(|screen| screen.id) else {
            return false;
        };
        if self.overlay.is_open(id) {
            self.dismiss_screen(id);
        } else if self.overlay.takes {
            // Another menu is in front.
            return false;
        } else {
            self.open_screen_in_game(id);
        }
        true
    }

    /// In the editor, Esc closes what is over the game. At menus and the pause menu, it stops the game.
    pub fn esc_closes_screen(&self) -> bool {
        let front = self.overlay.front().filter(|_| self.is_screen_asking());
        let screen = front.map(|front| &self.overlay.open[front].screen);
        screen.is_some_and(|screen| {
            !screen.stays && matches!(screen.opens, Opens::WithKeys(_) | Opens::ByCode)
        })
    }

    /// Closes the screen in front. One that was there from the start of the scene stays.
    pub fn leave_screen(&mut self) -> bool {
        let Some(front) = self.overlay.front() else {
            return false;
        };
        let screen = &self.overlay.open[front].screen;
        if screen.stays || matches!(screen.opens, Opens::WithScenes(_)) {
            return false;
        }
        self.dismiss_screen(screen.id);
        true
    }

    /// Closes what a player doesn't want any more, and tells the scripts.
    fn dismiss_screen(&mut self, id: u32) {
        let screen = self.document.screen(id).cloned();
        self.close_screen_in_game(id);
        if let (Some(screen), Some(game)) = (screen, &mut self.game) {
            game.press(&mut self.physics, &screen.name, "Esc");
        }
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

    /// If a key that is held goes on changing the slider that is chosen.
    pub fn slides_with(&self, key: winit::keyboard::KeyCode) -> bool {
        use winit::keyboard::KeyCode as Code;
        let is_aside = matches!(
            key,
            Code::ArrowLeft | Code::ArrowRight | Code::KeyA | Code::KeyD
        );
        let front = self.overlay.front().filter(|_| is_aside);
        let open = front.map(|front| &self.overlay.open[front]);
        let part = open.and_then(|open| open.screen.part(open.chosen?));
        part.is_some_and(|part| matches!(part.kind, Kind::Slider(_))) && self.is_screen_asking()
    }

    pub fn move_in_screen(&mut self, way: Vec2) {
        let Some(front) = self.overlay.front() else {
            return;
        };
        let open = &self.overlay.open[front];
        let (screen, chosen) = (open.screen.clone(), open.chosen);
        // To the sides, a slider changes its value.
        if way.x != 0.0
            && let Some(part) = chosen.and_then(|id| screen.part(id))
            && let Kind::Slider(slider) = &part.kind
        {
            let value = slider.stepped(way.x, &|name: &str| self.remembered(name));
            self.set_in_screen(&screen, part, value);
            return;
        }
        let open = &mut self.overlay.open[front];
        open.chosen = next_button(&open.buttons, open.chosen, way).or(open.chosen);
        if open.chosen != chosen {
            self.overlay.sounds.extend(screen.choose_sound);
        }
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

    /// What the game keeps for good is no saved game.
    fn has_saved_games(&self) -> bool {
        !self.saves().get().games().is_empty()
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
        let button = match &pressed.kind {
            Kind::Button(button) => button,
            Kind::Switch(own) => {
                let is_on = own.is_on(&|name: &str| self.remembered(name));
                self.overlay.sounds.extend(screen.press_sound);
                self.set_in_screen(&screen, pressed, u8::from(!is_on).to_string());
                return;
            }
            _ => return,
        };
        if screen.id == SAVED_GAMES && button.act == Act::Nothing {
            let mut saved = open.saved.iter();
            if let Some(name) = saved.find(|name| **name == pressed.name).cloned() {
                self.overlay.sounds.extend(screen.press_sound);
                self.go_on_with_saved(Some(&name));
            }
            return;
        }
        let has_saved = self.has_saved_games();
        if self.is_act_off(&button.act, has_saved) {
            return;
        }
        self.overlay.sounds.extend(screen.press_sound);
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
                let memories = self.game.as_ref().map(|game| game.memories());
                let memories = memories.unwrap_or(&self.overlay.values).clone();
                self.go_to_scene(self.scene_after(*scene), memories);
            }
            Act::Continue => self.go_on_with_saved(None),
            Act::SavedGames => {
                let saves = self.saves();
                let saves = saves.get();
                let games = saves.games().into_iter().take(MOST_SAVED);
                let games: Vec<_> = games.map(|game| (game.name.clone(), game.when())).collect();
                drop(saves);
                let mut list = saved_games_screen(&games, button);
                list.choose_sound = screen.choose_sound;
                list.press_sound = screen.press_sound;
                self.overlay.show(Arc::new(list));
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
            Some(place) => {
                self.overlay.skips_menus = true;
                self.go_to_scene(place, game.values);
            }
            None => self.say(
                Level::Warning,
                format!("The scene {} of {} is gone.", game.scene, game.name),
            ),
        }
    }

    /// Draws all open screens over the game, and lets the mouse use the one in front.
    pub fn show_screens(&mut self, ui: &mut Ui, rect: Rect) {
        if self.play == Play::Stopped || !self.overlay.has_any() && self.overlay.leaving.is_empty()
        {
            return;
        }
        // What is seen can have changed.
        self.share_input();
        let (front, asks) = (self.overlay.front(), self.is_screen_asking());
        let now = self.screen_clock();
        let has_saved = front.is_some() && self.has_saved_games();
        let mut overlay = std::mem::take(&mut self.overlay);
        // They are needed for drawing.
        self.overlay.values = std::mem::take(&mut overlay.values);
        let (moved, held) = ui.input(|input| {
            let pointer = &input.pointer;
            (pointer.delta() != Vec2::ZERO, pointer.primary_down())
        });
        let mut clicked = None;
        let mut slid = None;
        let spots = |name: &str, above: f32| self.spot_over(name, above);
        let images = |image: Option<u32>, name: &str| self.document.picture_file(image, name);
        let values = |name: &str| self.remembered(name);
        // What was opened over it, such as the saved games, is still seen.
        let first = overlay.alone().unwrap_or(0);
        for (index, open) in overlay.open.iter_mut().enumerate().skip(first) {
            let asks = asks && front == Some(index);
            let off = |act: &Act| self.is_act_off(act, has_saved);
            let pressed = open.pressed.filter(|(_, until)| *until > now);
            let under = |(id, at): &(u32, Rect)| {
                let id = Id::unique(("game screen", open.screen.id, *id));
                ui.interact(at.intersect(rect), id, Sense::click_and_drag())
            };
            let mut mouse_presses = None;
            if asks {
                let chosen = open.chosen;
                for button in &open.buttons {
                    let response = under(button);
                    if let Some(part) = open.screen.part(button.0)
                        && let Kind::Slider(slider) = &part.kind
                        && let Some(at) = response.interact_pointer_pos()
                        && response.is_pointer_button_down_on()
                    {
                        let part = (at.x - button.1.left()) / button.1.width().max(1.0);
                        slid = Some((open.screen.clone(), button.0, slider.at(part)));
                    }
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
                if open.chosen != chosen {
                    overlay.sounds.extend(open.screen.choose_sound);
                }
            }
            open.motion.borrow_mut().go_on(now);
            let buttons = Buttons {
                motion: Some(&open.motion),
                spots: Some(&spots),
                chosen: open.chosen.filter(|_| asks),
                pressed: mouse_presses.or(pressed.map(|(id, _)| id)),
                is_off: Some(&off),
            };
            let mut painter = ui.painter_at(rect);
            let strength = open.strength(now, false);
            painter.multiply_opacity(strength);
            let pictures = &mut overlay.pictures;
            let screen = &open.screen;
            let placed = paint_screen(&painter, screen, &images, pictures, rect, &values, &buttons);
            let can = |id: u32| {
                let part = screen.part(id);
                part.is_some_and(|part| match &part.kind {
                    Kind::Button(button) => !off(&button.act),
                    _ => part.is_control(),
                })
            };
            open.buttons = placed.into_iter().filter(|(id, _)| can(*id)).collect();
            let is_there = |id: &u32| open.buttons.iter().any(|(known, _)| known == id);
            open.chosen = open.chosen.filter(is_there);
            if asks && open.chosen.is_none() {
                open.chosen = open.buttons.first().map(|(id, _)| *id);
                ui.request_repaint();
            }
            if pressed.is_some() || strength < 1.0 || open.motion.borrow().moves {
                ui.request_repaint();
            }
        }
        // What was closed is over the others until it is gone.
        overlay
            .leaving
            .retain(|open| open.strength(now, true) > 0.0);
        for open in &overlay.leaving {
            let mut painter = ui.painter_at(rect);
            painter.multiply_opacity(open.strength(now, true));
            let buttons = Buttons {
                spots: Some(&spots),
                ..Buttons::default()
            };
            let pictures = &mut overlay.pictures;
            paint_screen(
                &painter,
                &open.screen,
                &images,
                pictures,
                rect,
                &values,
                &buttons,
            );
            ui.request_repaint();
        }
        overlay.values = std::mem::take(&mut self.overlay.values);
        self.overlay = overlay;
        if let Some((screen, id, value)) = slid
            && let Some(part) = screen.part(id)
        {
            self.set_in_screen(&screen, part, value);
        }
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
        // Until it isn't transparent any more.
        editor.overlay.go_on(1.0);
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
    fn a_key_opens_options_that_players_change() {
        let mut editor = Editor::new(None, None);
        let mut screen = ScreenAsset::ready_made(3, "", 0);
        screen.opens = Opens::WithKeys(vec!["I".into(), "PadY".into()]);
        (screen.fades, screen.choose_sound, screen.press_sound) = (0.2, Some(3), Some(4));
        for (kind, top) in [(5, 300.0), (6, 500.0)] {
            let mut part = Part::new(kind);
            part.place.offset = [300.0, top];
            screen.put(part, None, kind);
        }
        editor.run_now(Command::Screen(ScreenAct::Add(screen.into())));
        let context = egui::Context::default();
        crate::widgets::apply_style(&context);
        editor.run_now(Command::Play);
        draw(&mut editor, &context, Vec::new());
        assert!(!editor.screen_by_key(Key::Key(KeyCode::KeyO)));
        assert!(editor.screen_by_key(Key::Pad(Pad::Y)) && editor.is_screen_asking());
        draw(&mut editor, &context, Vec::new());
        draw(&mut editor, &context, Vec::new());
        let value = |editor: &Editor, name: &str| editor.remembered(name);

        assert!(editor.slides_with(KeyCode::ArrowRight) && !editor.slides_with(KeyCode::ArrowUp));
        key(&mut editor, KeyCode::ArrowRight);
        assert_eq!(value(&editor, "volume").unwrap(), "55");
        key(&mut editor, KeyCode::ArrowDown);
        key(&mut editor, KeyCode::Enter);
        assert_eq!(value(&editor, "subtitles").unwrap(), "1");
        key(&mut editor, KeyCode::Enter);
        assert_eq!(value(&editor, "subtitles").unwrap(), "0");
        let sounds: Vec<_> = editor.overlay.take_sounds().collect();
        let heard = [3, 4, 4].map(|sound| SoundOrder::Play(INTERFACE, sound, At::Everywhere));
        assert_eq!(sounds, heard);

        // A click near the right end.
        let bar = editor.overlay.open[0].buttons[0].1;
        let at = pos2(bar.left() + bar.width() * 0.9, bar.center().y);
        click(&mut editor, &context, at, PointerButton::Primary);
        assert_eq!(value(&editor, "volume").unwrap(), "90");

        // It is seen for a moment after it was closed, but the game goes on at once.
        editor.overlay.go_on(1.0);
        assert!(editor.screen_by_key(Key::Key(KeyCode::KeyI)));
        assert!(!editor.overlay.has_any() && !editor.is_screen_asking());
        assert_eq!(editor.overlay.leaving.len(), 1);
        editor.overlay.go_on(0.3);
        draw(&mut editor, &context, Vec::new());
        assert!(editor.overlay.leaving.is_empty());
        // It is there again in every game.
        assert!(!editor.has_saved_games());
        editor.run_now(Command::Stop);
        editor.run_now(Command::Play);
        assert_eq!(value(&editor, "volume").unwrap(), "90");
    }

    #[test]
    fn only_what_is_seen_takes_the_keys() {
        let mut editor = Editor::new(None, None);
        let mut talk = ScreenAsset::ready_made(3, "", 0);
        talk.name = "Talk".into();
        talk.opens = Opens::WithScenes(Vec::new());
        let mut answer = Part::new(4);
        answer.only_if = "talks".into();
        talk.put(answer, None, 0);
        let mut over = ScreenAsset::ready_made(3, "", 0);
        (over.name, over.alone) = ("Over".into(), true);
        let mut question = ScreenAsset::ready_made(3, "", 0);
        (question.name, question.stays) = ("Question".into(), true);
        question.put(Part::new(4), None, 0);
        for screen in [talk, over, question] {
            editor.run_now(Command::Screen(ScreenAct::Add(screen.into())));
        }
        editor.run_now(Command::Play);
        assert!(editor.overlay.has_any() && !editor.is_screen_asking());
        editor.overlay.values.insert("talks".into(), "1".into());
        editor.share_input();
        assert!(editor.is_screen_asking());
        // What it says is also drawn, and the button isn't there before.
        let context = egui::Context::default();
        crate::widgets::apply_style(&context);
        draw(&mut editor, &context, Vec::new());
        assert_eq!(editor.overlay.open[0].buttons.len(), 1);
        assert_eq!(editor.overlay.values["talks"], "1");
        // Another one hides it.
        let id = |editor: &Editor, name: &str| {
            let mut screens = editor.document.screens.iter();
            screens.find(|screen| screen.name == name).unwrap().id
        };
        let over = id(&editor, "Over");
        editor.open_screen_in_game(over);
        assert!(!editor.is_screen_asking());
        // One that needs an answer can't be left.
        let question = id(&editor, "Question");
        editor.open_screen_in_game(question);
        assert!(editor.is_screen_asking() && !editor.leave_screen());
        assert!(!editor.esc_closes_screen());
        // After a saved game was loaded, or after dying, no menu is in the way.
        let scene = editor.scene_number(0);
        let mut menu = ScreenAsset::ready_made(0, "", scene);
        menu.id = 99;
        editor.document.screens.push(Arc::new(menu));
        editor.begin_screens();
        assert_eq!(editor.overlay.names(), ["Talk", "Main Menu"]);
        editor.overlay.skips_menus = true;
        editor.begin_screens();
        assert_eq!(editor.overlay.names(), ["Talk"]);
    }

    #[test]
    fn saved_games_are_listed_over_the_menu() {
        let games = [("Slot {1}".to_string(), "today".to_string())];
        let screen = saved_games_screen(&games, &Button::default());
        screen.check().unwrap();
        let buttons = screen
            .all_parts()
            .into_iter()
            .filter(|part| part.is_control());
        let texts = buttons.filter_map(|part| Some(part.kind.words()?.text.clone()));
        assert_eq!(texts.collect::<Vec<_>>(), ["Slot 1   today", "Back"]);
    }
}
