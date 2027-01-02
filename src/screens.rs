//! What players see over the game: main menus, pause menus, health bars. This is what a screen is made of,
//! and where each part lies. screen_play.rs shows screens in a game, and screen_ui.rs is where they are made.
//!
//! All lengths are for a picture whose shorter side is 1080 long. So a screen looks the same on every
//! display, and only has more or less room on its longer side.

use std::{collections::HashSet, sync::Arc};

use egui::{Color32, Rect, Vec2, pos2, vec2};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

use crate::document::Document;

/// The length of the shorter side of the picture.
pub const SHORT_SIDE: f32 = 1080.0;
/// The most parts of one screen, and how deep they can be inside of each other.
pub const MOST_PARTS: usize = 300;
const MOST_DEPTH: usize = 12;
/// Nothing is longer, and no gap either.
const LONGEST: f32 = 10_000.0;
/// The room between the edge of a button and its text.
const BUTTON_ROOM: Vec2 = vec2(18.0, 10.0);

/// A color with how much it covers what is behind it. In files: "#RRGGBBAA".
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Paint(pub [u8; 4]);

impl Paint {
    pub const WHITE: Self = Self([255; 4]);
    pub const NONE: Self = Self([255, 255, 255, 0]);

    pub fn color(self) -> Color32 {
        let [r, g, b, a] = self.0;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }

    pub fn text(self) -> String {
        let [r, g, b, a] = self.0;
        match a {
            255 => format!("#{r:02X}{g:02X}{b:02X}"),
            _ => format!("#{r:02X}{g:02X}{b:02X}{a:02X}"),
        }
    }

    pub fn read(text: &str) -> Option<Self> {
        let digits = text.trim().trim_start_matches('#');
        if !digits.is_ascii() || !matches!(digits.len(), 6 | 8) {
            return None;
        }
        let mut parts = [255; 4];
        for (place, part) in parts.iter_mut().enumerate().take(digits.len() / 2) {
            *part = u8::from_str_radix(&digits[place * 2..place * 2 + 2], 16).ok()?;
        }
        Some(Self(parts))
    }
}

impl Serialize for Paint {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&self.text())
    }
}

impl<'de> Deserialize<'de> for Paint {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        let wrong =
            || D::Error::custom(format!("{text:?} is no color such as #FF8800 or #FF880080"));
        Self::read(&text).ok_or_else(wrong)
    }
}

impl JsonSchema for Paint {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Paint".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "string", "description": "#RRGGBB or #RRGGBBAA" })
    }
}

/// A side of the picture, of a panel or of a text.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Left or top.
    #[default]
    Start,
    Middle,
    /// Right or bottom.
    End,
}

impl Side {
    pub const ALL: [Self; 3] = [Self::Start, Self::Middle, Self::End];

    /// Where something begins that is this long and has this much room.
    fn begin(self, room: f32, long: f32, offset: f32) -> f32 {
        match self {
            Self::Start => offset,
            Self::Middle => (room - long) / 2.0 + offset,
            Self::End => room - long - offset,
        }
    }
}

/// How long a side of a part is.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Extent {
    /// As its size says.
    #[default]
    Fixed,
    /// As much as there is room, which it shares with others like it in a list.
    Room,
    /// As much as its text or its parts need.
    Content,
}

/// Where a part is and how large.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Place {
    /// What it stays at when the window changes: of the picture, or of the free panel around it. In a column or
    /// a row, only the one across it counts.
    pub anchor: [Side; 2],
    /// How far it is from there, towards the middle. From the middle, to the right and down. With `room`,
    /// how far it stays away from both sides.
    pub offset: [f32; 2],
    pub size: [f32; 2],
    /// How wide and how high it is.
    pub extent: [Extent; 2],
}

impl Default for Place {
    fn default() -> Self {
        Self {
            anchor: [Side::Start; 2],
            offset: [0.0; 2],
            size: [200.0, 60.0],
            extent: [Extent::Fixed; 2],
        }
    }
}

/// How a surface looks.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Look {
    pub color: Paint,
    /// How round its corners are.
    pub corners: f32,
    /// How thick the line around it is.
    pub outline: f32,
    pub outline_color: Paint,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            color: Paint::NONE,
            corners: 0.0,
            outline: 0.0,
            outline_color: Paint::WHITE,
        }
    }
}

/// Words, and how they look.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Words {
    /// `{points}` inside of it is what scripts remember as points, or 0 before that, and `{time:1}` has one digit after
    /// the point.
    pub text: String,
    pub size: f32,
    pub bold: bool,
    pub color: Paint,
    pub align: Side,
}

impl Default for Words {
    fn default() -> Self {
        Self {
            text: "Text".into(),
            size: 32.0,
            bold: false,
            color: Paint::WHITE,
            align: Side::Start,
        }
    }
}

/// How a panel puts its parts.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// Each where it says.
    #[default]
    Free,
    /// Below each other.
    Column,
    /// Beside each other.
    Row,
}

/// How a picture gets into a size that has another shape.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// All of it is seen.
    #[default]
    Inside,
    /// It fills the size, and what is too much is cut off.
    Fill,
    Stretch,
}

/// What a button does. Scripts are told about every one that is pressed.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Act {
    /// Only the scripts do something.
    #[default]
    Nothing,
    /// Closes this screen, and the game goes on.
    Back,
    /// Opens another screen over this one, by its id.
    OpenScreen(u32),
    /// Forgets what was remembered and starts in a scene, by its lasting number. `null` is the one after this.
    NewGame(Option<u64>),
    /// Goes to a scene, and everything that was remembered stays.
    GoToScene(Option<u64>),
    /// Goes on with the game that was saved last. Grayed out without one.
    Continue,
    /// Shows all saved games, to choose one.
    SavedGames,
    /// Quality, volume, mouse and controller, in an exported game.
    Settings,
    Quit,
}

/// A button while nothing is done with it, while it is chosen, and while it is pressed.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ButtonLook {
    pub look: Look,
    pub text_color: Paint,
}

impl Default for ButtonLook {
    fn default() -> Self {
        Self {
            look: Look {
                corners: 8.0,
                ..Look::default()
            },
            text_color: Paint::WHITE,
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Button {
    /// Its color is not used. Each look has its own.
    pub words: Words,
    pub act: Act,
    pub normal: ButtonLook,
    pub chosen: ButtonLook,
    pub pressed: ButtonLook,
}

impl Default for Button {
    fn default() -> Self {
        let with = |color, text_color| {
            let mut all = ButtonLook::default();
            (all.look.color, all.text_color) = (color, text_color);
            all
        };
        let dark = Paint([0x11, 0x16, 0x1A, 255]);
        Self {
            words: Words {
                text: "Button".into(),
                ..Words::default()
            },
            act: Act::Nothing,
            normal: ButtonLook::default(),
            chosen: with(Paint::WHITE, dark),
            pressed: with(Paint([0xB9, 0xC4, 0xCC, 255]), dark),
        }
    }
}

impl Button {
    pub fn looks_mut(&mut self) -> [&mut ButtonLook; 3] {
        [&mut self.normal, &mut self.chosen, &mut self.pressed]
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Kind {
    Panel {
        #[serde(default)]
        order: Order,
        /// Between two parts of a column or a row.
        #[serde(default)]
        gap: f32,
        /// Between its edge and its parts, to the sides and above and below.
        #[serde(default)]
        padding: [f32; 2],
        #[serde(default)]
        look: Look,
    },
    Text(Words),
    Picture {
        /// One of the images in the assets, by its id.
        #[serde(default)]
        image: Option<u32>,
        #[serde(default)]
        fit: Fit,
        /// The picture is multiplied with it.
        #[serde(default = "white")]
        color: Paint,
        #[serde(default)]
        corners: f32,
    },
    Bar {
        /// The name of the remembered value that it shows.
        #[serde(default)]
        value: String,
        /// The value with which it is full: a number, or the name of a remembered one.
        #[serde(default = "hundred")]
        full: String,
        #[serde(default = "white")]
        color: Paint,
        /// What is behind it.
        #[serde(default)]
        look: Look,
    },
    Button(Box<Button>),
}

fn white() -> Paint {
    Paint::WHITE
}

fn hundred() -> String {
    "100".into()
}

impl Kind {
    pub const NAMES: [&str; 5] = ["Panel", "Text", "Picture", "Bar", "Button"];

    pub fn name(&self) -> &'static str {
        Self::NAMES[match self {
            Self::Panel { .. } => 0,
            Self::Text(_) => 1,
            Self::Picture { .. } => 2,
            Self::Bar { .. } => 3,
            Self::Button(_) => 4,
        }]
    }

    pub fn words(&self) -> Option<&Words> {
        match self {
            Self::Text(words) => Some(words),
            Self::Button(button) => Some(&button.words),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Part {
    pub id: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// The name of a remembered value. The part is only there while that is neither empty, 0 nor false.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub only_if: String,
    #[serde(default)]
    pub place: Place,
    pub kind: Kind,
    /// Of a panel.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
}

impl Part {
    /// One of `Kind::NAMES`, with a size that fits.
    pub fn new(kind: usize) -> Self {
        let dark = Paint([0x0D, 0x12, 0x16, 0xCC]);
        let mut place = Place::default();
        let kind = match kind {
            0 => {
                place.size = [480.0, 320.0];
                place.extent[1] = Extent::Content;
                let look = Look {
                    color: dark,
                    corners: 16.0,
                    ..Look::default()
                };
                Kind::Panel {
                    order: Order::Column,
                    gap: 8.0,
                    padding: [28.0; 2],
                    look,
                }
            }
            1 => {
                place.extent = [Extent::Content; 2];
                Kind::Text(Words::default())
            }
            2 => {
                place.size = [240.0; 2];
                Kind::Picture {
                    image: None,
                    fit: Fit::Inside,
                    color: Paint::WHITE,
                    corners: 0.0,
                }
            }
            3 => {
                place.size = [400.0, 16.0];
                let look = Look {
                    color: Paint([255, 255, 255, 56]),
                    corners: 8.0,
                    ..Look::default()
                };
                Kind::Bar {
                    value: "health".into(),
                    full: hundred(),
                    color: Paint([0xF0, 0x64, 0x5A, 255]),
                    look,
                }
            }
            _ => {
                place.size = [420.0, 68.0];
                Kind::Button(Box::default())
            }
        };
        Self {
            id: 0,
            name: kind.name().into(),
            hidden: false,
            only_if: String::new(),
            place,
            kind,
            parts: Vec::new(),
        }
    }

    pub fn is_button(&self) -> bool {
        matches!(self.kind, Kind::Button(_))
    }

    fn order(&self) -> Option<Order> {
        match &self.kind {
            Kind::Panel { order, .. } => Some(*order),
            _ => None,
        }
    }
}

/// When a screen is seen.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Opens {
    /// From the start of these scenes, by their lasting numbers. Without any, of all scenes.
    WithScenes(Vec<u64>),
    /// By Esc, or Start on a controller, while the game plays. It takes the place of the menu that
    /// every exported game has.
    WithEsc,
    /// Only by a script or a button.
    ByCode,
}

/// A screen in the assets.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ScreenAsset {
    pub id: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub opens: Opens,
    /// The game waits while it is open.
    #[serde(default)]
    pub pauses: bool,
    /// Other screens, and the text that scripts show, aren't seen while it is open.
    #[serde(default)]
    pub alone: bool,
    /// How much darker what is behind it gets, from 0 to 1.
    #[serde(default)]
    pub darkens: f32,
    /// What is further down is in front.
    #[serde(default)]
    pub parts: Vec<Part>,
}

/// What there is to start from.
pub const READY_MADE: [(&str, &str); 4] = [
    (
        "Main Menu",
        "A title and buttons at the left, from the start of this scene",
    ),
    (
        "Pause Menu",
        "Opens with Esc, or Start on a controller, and the game waits",
    ),
    (
        "Health and Points",
        "A bar and a number over the game, which scripts fill",
    ),
    ("Empty", "Nothing but the picture"),
];

fn text(name: &str, words: &str, size: f32, bold: bool) -> Part {
    let mut part = Part::new(1);
    part.name = name.into();
    part.kind = Kind::Text(Words {
        text: words.into(),
        size,
        bold,
        ..Words::default()
    });
    part
}

fn button(words: &str, act: Act) -> Part {
    let mut part = Part::new(4);
    part.name = words.into();
    part.place.extent[0] = Extent::Room;
    let mut button = Button {
        act,
        ..Button::default()
    };
    button.words.text = words.into();
    part.kind = Kind::Button(Box::new(button));
    part
}

fn panel(name: &str, new: Order, space: f32, parts: Vec<Part>) -> Part {
    let mut panel = Part::new(0);
    panel.name = name.into();
    if let Kind::Panel {
        order,
        gap,
        look,
        padding,
        ..
    } = &mut panel.kind
    {
        (*order, *gap, *padding) = (new, space, [0.0; 2]);
        *look = Look::default();
    }
    panel.place.extent = [Extent::Room, Extent::Content];
    panel.parts = parts;
    panel
}

impl ScreenAsset {
    /// One of `READY_MADE`, for a scene of a game with this name.
    pub fn ready_made(kind: usize, game: &str, scene: u64) -> Self {
        let mut screen = Self {
            id: 0,
            name: READY_MADE[kind].0.into(),
            folder: None,
            opens: Opens::ByCode,
            pauses: false,
            alone: false,
            darkens: 0.0,
            parts: Vec::new(),
        };
        match kind {
            0 => {
                let menu = vec![
                    button("Continue", Act::Continue),
                    button("New Game", Act::NewGame(None)),
                    button("Load Game", Act::SavedGames),
                    button("Settings", Act::Settings),
                    button("Quit", Act::Quit),
                ];
                let mut title = text("Title", game, 104.0, true);
                title.place.extent[0] = Extent::Room;
                let menu = panel("Menu", Order::Column, 6.0, menu);
                let mut side = panel("Side", Order::Column, 56.0, vec![title, menu]);
                side.place.size[0] = 640.0;
                side.place.extent = [Extent::Fixed, Extent::Room];
                if let Kind::Panel { look, padding, .. } = &mut side.kind {
                    look.color = Paint([0x0D, 0x12, 0x16, 0xC7]);
                    *padding = [96.0, 110.0];
                }
                screen.opens = Opens::WithScenes(vec![scene]);
                (screen.pauses, screen.alone) = (true, true);
                screen.parts = vec![side];
            }
            1 => {
                let mut title = text("Title", "Paused", 56.0, true);
                title.place.anchor[0] = Side::Middle;
                let mut menu = vec![
                    button("Continue", Act::Back),
                    button("Load Game", Act::SavedGames),
                    button("Settings", Act::Settings),
                    button("Quit", Act::Quit),
                ];
                for part in &mut menu {
                    if let Kind::Button(button) = &mut part.kind {
                        button.words.align = Side::Middle;
                    }
                }
                let menu = panel("Menu", Order::Column, 6.0, menu);
                let mut middle = panel("Middle", Order::Column, 32.0, vec![title, menu]);
                middle.place = Place {
                    anchor: [Side::Middle; 2],
                    size: [520.0, 300.0],
                    extent: [Extent::Fixed, Extent::Content],
                    ..Place::default()
                };
                if let Kind::Panel { look, padding, .. } = &mut middle.kind {
                    look.color = Paint([0x0D, 0x12, 0x16, 0xE6]);
                    look.corners = 20.0;
                    *padding = [40.0; 2];
                }
                (screen.opens, screen.pauses, screen.darkens) = (Opens::WithEsc, true, 0.45);
                screen.parts = vec![middle];
            }
            2 => {
                let mut label = text("Label", "Health", 28.0, false);
                label.place.extent[0] = Extent::Room;
                let number = text("Number", "{health}", 28.0, true);
                let words = panel("Words", Order::Row, 12.0, vec![label, number]);
                let mut bar = Part::new(3);
                bar.name = "Health Bar".into();
                bar.place.extent[0] = Extent::Room;
                let box_look = |panel: &mut Part, size: f32, anchor: [Side; 2]| {
                    panel.place = Place {
                        anchor,
                        offset: [48.0; 2],
                        size: [size, 100.0],
                        extent: [Extent::Fixed, Extent::Content],
                    };
                    if let Kind::Panel { look, padding, .. } = &mut panel.kind {
                        look.color = Paint([0x0D, 0x12, 0x16, 0xB8]);
                        look.corners = 16.0;
                        *padding = [28.0, 22.0];
                    }
                };
                let mut health = panel("Health", Order::Column, 12.0, vec![words, bar]);
                box_look(&mut health, 480.0, [Side::Start, Side::End]);
                let mut label = text("Label", "Points", 28.0, false);
                let mut number = text("Number", "{points}", 56.0, true);
                for part in [&mut label, &mut number] {
                    part.place.anchor[0] = Side::End;
                }
                let mut points = panel("Points", Order::Column, 2.0, vec![label, number]);
                box_look(&mut points, 260.0, [Side::End, Side::Start]);
                points.place.extent[0] = Extent::Content;
                screen.opens = Opens::WithScenes(Vec::new());
                screen.parts = vec![health, points];
            }
            _ => {}
        }
        screen.number();
        screen
    }

    /// Every part with what is inside of it, each before its own parts.
    pub fn all_parts(&self) -> Vec<&Part> {
        fn add<'a>(parts: &'a [Part], all: &mut Vec<&'a Part>) {
            for part in parts {
                all.push(part);
                add(&part.parts, all);
            }
        }
        let mut all = Vec::new();
        add(&self.parts, &mut all);
        all
    }

    pub fn part(&self, id: u32) -> Option<&Part> {
        self.all_parts().into_iter().find(|part| part.id == id)
    }

    pub fn part_mut(&mut self, id: u32) -> Option<&mut Part> {
        fn find(parts: &mut [Part], id: u32) -> Option<&mut Part> {
            for part in parts {
                if part.id == id {
                    return Some(part);
                }
                if let Some(found) = find(&mut part.parts, id) {
                    return Some(found);
                }
            }
            None
        }
        find(&mut self.parts, id)
    }

    /// The panel around a part, if it is in one.
    pub fn around(&self, id: u32) -> Option<&Part> {
        let mut all = self.all_parts().into_iter();
        all.find(|part| part.parts.iter().any(|inside| inside.id == id))
    }

    /// Takes a part out, with what is in it, and says where it was.
    pub fn take(&mut self, id: u32) -> Option<(Option<u32>, usize, Part)> {
        let around = self.around(id).map(|part| part.id);
        let list = self.list_mut(around)?;
        let place = list.iter().position(|part| part.id == id)?;
        Some((around, place, list.remove(place)))
    }

    /// The parts of a panel, or those that are in none.
    pub fn list_mut(&mut self, panel: Option<u32>) -> Option<&mut Vec<Part>> {
        match panel {
            None => Some(&mut self.parts),
            Some(id) => self
                .part_mut(id)
                .filter(|part| part.order().is_some())
                .map(|part| &mut part.parts),
        }
    }

    /// Puts a part into a panel, or moves it there. It can't get into itself.
    pub fn put(&mut self, mut part: Part, panel: Option<u32>, place: usize) -> u32 {
        // Those without a number, and copies, get new ones.
        let used: HashSet<u32> = self.all_parts().iter().map(|part| part.id).collect();
        let mut next = used.iter().max().map_or(1, |most| most + 1);
        fn renumber(part: &mut Part, used: &HashSet<u32>, next: &mut u32) {
            if part.id == 0 || used.contains(&part.id) {
                part.id = *next;
                *next += 1;
            }
            for inside in &mut part.parts {
                renumber(inside, used, next);
            }
        }
        // Numbers of parts that are only moved are kept, and new ones are above them.
        let mut own = vec![&part];
        while let Some(known) = own.pop() {
            next = next.max(known.id + 1);
            own.extend(&known.parts);
        }
        renumber(&mut part, &used, &mut next);
        let id = part.id;
        let list = match self.list_mut(panel) {
            Some(list) => list,
            None => &mut self.parts,
        };
        list.insert(place.min(list.len()), part);
        id
    }

    /// Gives every part a number of its own.
    fn number(&mut self) {
        let mut next = 1;
        fn count(parts: &mut [Part], next: &mut u32) {
            for part in parts {
                part.id = *next;
                *next += 1;
                count(&mut part.parts, next);
            }
        }
        count(&mut self.parts, &mut next);
    }

    /// If it has something to press, which needs the mouse or the keys.
    pub fn has_buttons(&self) -> bool {
        self.all_parts().iter().any(|part| part.is_button())
    }

    pub fn images(&self) -> impl Iterator<Item = u32> {
        self.all_parts()
            .into_iter()
            .filter_map(|part| match &part.kind {
                Kind::Picture { image, .. } => *image,
                _ => None,
            })
    }

    pub fn opens_screens(&self) -> impl Iterator<Item = u32> {
        self.all_parts()
            .into_iter()
            .filter_map(|part| match &part.kind {
                Kind::Button(button) => match button.act {
                    Act::OpenScreen(id) => Some(id),
                    _ => None,
                },
                _ => None,
            })
    }

    pub fn opens_with(&self, scene: u64) -> bool {
        matches!(&self.opens, Opens::WithScenes(scenes) if scenes.is_empty() || scenes.contains(&scene))
    }

    /// Says what is wrong with numbers or the parts.
    pub fn check(&self) -> Result<(), String> {
        if !(0.0..=1.0).contains(&self.darkens) {
            return Err("darkens should be from 0 to 1".into());
        }
        let all = self.all_parts();
        if all.len() > MOST_PARTS {
            return Err(format!("a screen has room for {MOST_PARTS} parts"));
        }
        fn depth(parts: &[Part]) -> usize {
            let inside = parts.iter().map(|part| depth(&part.parts));
            inside.max().map_or(0, |inside| inside + 1)
        }
        if depth(&self.parts) > MOST_DEPTH {
            return Err(format!(
                "parts can be {MOST_DEPTH} deep inside of each other"
            ));
        }
        let mut ids = HashSet::from([0]);
        for part in all {
            if !ids.insert(part.id) {
                return Err(format!("the part {:?} has the id of another", part.name));
            }
            if part.order().is_none() && !part.parts.is_empty() {
                return Err(format!(
                    "only a panel can have parts, and {:?} is none",
                    part.name
                ));
            }
            let fine = |value: f32| (-LONGEST..=LONGEST).contains(&value);
            let long = |value: f32| (0.0..=LONGEST).contains(&value);
            let Place { offset, size, .. } = part.place;
            let surface = |look: &Look| long(look.corners) && long(look.outline);
            let inside = match &part.kind {
                Kind::Panel {
                    gap, padding, look, ..
                } => long(*gap) && padding.iter().all(|part| long(*part)) && surface(look),
                Kind::Bar { look, .. } => surface(look),
                Kind::Picture { corners, .. } => long(*corners),
                Kind::Text(_) => true,
                Kind::Button(button) => {
                    let looks = [&button.normal, &button.chosen, &button.pressed];
                    looks.iter().all(|own| surface(&own.look))
                }
            };
            let words = part.kind.words();
            let words = words.is_none_or(|words| (4.0..=600.0).contains(&words.size));
            if !words {
                return Err(format!(
                    "the text of {:?} should be 4 to 600 high",
                    part.name
                ));
            }
            if !(inside && offset.into_iter().all(fine) && size.into_iter().all(long)) {
                return Err(format!("a length of {:?} is wrong", part.name));
            }
        }
        Ok(())
    }
}

/// What scripts remember, by name.
pub trait Values {
    fn value(&self, name: &str) -> Option<String>;
}

impl<F: Fn(&str) -> Option<String>> Values for F {
    fn value(&self, name: &str) -> Option<String> {
        self(name)
    }
}

/// A number as people write it: without digits after the point, or with as many as were asked for.
fn shown(value: &str, digits: Option<usize>) -> String {
    match value.parse::<f64>() {
        // Names and numbers that are too long for one stay as they are.
        Ok(number) if number.is_finite() && value.len() < 300 => {
            let text = format!("{number:.*}", digits.unwrap_or(0));
            match text.trim_start_matches(['-', '0', '.']).is_empty() {
                true => text.trim_start_matches('-').into(),
                false => text,
            }
        }
        _ => value.into(),
    }
}

/// The text with the values in it.
pub fn filled(text: &str, values: &dyn Values) -> String {
    let mut all = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let Some(length) = rest[start..].find('}') else {
            break;
        };
        all += &rest[..start];
        let inside = &rest[start + 1..start + length];
        let (name, digits) = match inside.split_once(':') {
            Some((name, digits)) => (name, digits.trim().parse::<usize>().ok()),
            None => (inside, None),
        };
        let value = values.value(name.trim());
        all += &value.map_or_else(
            || "0".into(),
            |value| shown(&value, digits.map(|digits| digits.min(6))),
        );
        rest = &rest[start + length + 1..];
    }
    all + rest
}

/// The names of the values in a text.
pub fn names_in(text: &str) -> impl Iterator<Item = &str> {
    let parts = text.split('{').skip(1);
    parts.filter_map(|part| {
        let name = part.split_once('}')?.0;
        Some(name.split(':').next().unwrap_or(name).trim()).filter(|name| !name.is_empty())
    })
}

/// How full a bar is, from 0 to 1.
pub fn fullness(value: &str, full: &str, values: &dyn Values) -> f32 {
    let number = |name: &str| {
        let known = values.value(name.trim());
        known.as_deref().unwrap_or(name).trim().parse::<f32>().ok()
    };
    let part = number(value).unwrap_or(0.0) / number(full).unwrap_or(100.0);
    if part.is_finite() {
        part.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub fn is_there(part: &Part, values: &dyn Values) -> bool {
    let is_on = || {
        let value = values.value(part.only_if.trim());
        value.is_some_and(|value| {
            let value = value.trim();
            !value.is_empty() && value != "false" && value.parse::<f64>() != Ok(0.0)
        })
    };
    !part.hidden && (part.only_if.trim().is_empty() || is_on())
}

/// Where the parts of a screen are.
pub struct Plan<'a> {
    pub values: &'a dyn Values,
    /// How large a text is if it can be this wide.
    pub measure: &'a dyn Fn(&Words, &str, f32) -> Vec2,
}

impl Plan<'_> {
    /// The size of a picture with this shape.
    pub fn room(size: Vec2) -> Vec2 {
        size * (SHORT_SIDE / size.min_elem().max(1.0))
    }

    /// Each part that is seen, from back to front.
    pub fn lay_out<'s>(&self, screen: &'s ScreenAsset, room: Vec2) -> Vec<(&'s Part, Rect)> {
        let mut all = Vec::new();
        let inside = Rect::from_min_size(pos2(0.0, 0.0), room);
        self.put_free(&screen.parts, inside, &mut all);
        all
    }

    fn seen<'s>(&self, parts: &'s [Part]) -> Vec<&'s Part> {
        let parts = parts.iter();
        parts.filter(|part| is_there(part, self.values)).collect()
    }

    fn put_free<'s>(&self, parts: &'s [Part], inside: Rect, all: &mut Vec<(&'s Part, Rect)>) {
        for part in self.seen(parts) {
            let Place {
                anchor,
                offset,
                extent,
                ..
            } = part.place;
            let room = inside.size() - 2.0 * self.margin(part);
            let wide = self.width(part, room.x.max(0.0));
            let high = self.height(part, wide, room.y.max(0.0));
            let side = |axis: usize, long: f32| match extent[axis] {
                Extent::Room => offset[axis],
                _ => anchor[axis].begin(inside.size()[axis], long, offset[axis]),
            };
            let start = inside.min + vec2(side(0, wide), side(1, high));
            self.put(part, Rect::from_min_size(start, vec2(wide, high)), all);
        }
    }

    fn margin(&self, part: &Part) -> Vec2 {
        let Place { extent, offset, .. } = part.place;
        let side = |axis: usize| match extent[axis] {
            Extent::Room => offset[axis],
            _ => 0.0,
        };
        vec2(side(0), side(1))
    }

    fn put<'s>(&self, part: &'s Part, rect: Rect, all: &mut Vec<(&'s Part, Rect)>) {
        all.push((part, rect));
        let Kind::Panel {
            order,
            gap,
            padding,
            ..
        } = part.kind
        else {
            return;
        };
        let inside = rect.shrink2(Vec2::from(padding).min(rect.size() / 2.0));
        let parts = self.seen(&part.parts);
        match order {
            Order::Free => self.put_free(&part.parts, inside, all),
            Order::Column => {
                let widths: Vec<f32> = parts
                    .iter()
                    .map(|part| self.width(part, inside.width()))
                    .collect();
                let heights = self.heights(&parts, &widths, gap, inside.height());
                let mut top = inside.top();
                for ((part, wide), high) in parts.iter().zip(widths).zip(heights) {
                    let left = part.place.anchor[0].begin(inside.width(), wide, 0.0);
                    let start = pos2(inside.left() + left, top);
                    self.put(part, Rect::from_min_size(start, vec2(wide, high)), all);
                    top += high + gap;
                }
            }
            Order::Row => {
                let mut left = inside.left();
                for (part, wide) in parts.iter().zip(self.widths(&parts, gap, inside.width())) {
                    let high = self.height(part, wide, inside.height());
                    let top = part.place.anchor[1].begin(inside.height(), high, 0.0);
                    let start = pos2(left, inside.top() + top);
                    self.put(part, Rect::from_min_size(start, vec2(wide, high)), all);
                    left += wide + gap;
                }
            }
        }
    }

    /// Those with `Extent::Room` share what the others leave.
    fn share(&self, longs: Vec<Option<f32>>, gap: f32, room: f32) -> Vec<f32> {
        let known: f32 = longs.iter().flatten().sum();
        let gaps = gap * longs.len().saturating_sub(1) as f32;
        let open = longs.iter().filter(|long| long.is_none()).count();
        let each = ((room - known - gaps) / open.max(1) as f32).max(0.0);
        longs.into_iter().map(|long| long.unwrap_or(each)).collect()
    }

    fn widths(&self, parts: &[&Part], gap: f32, room: f32) -> Vec<f32> {
        let long = |part: &&Part| {
            let is_open = part.place.extent[0] == Extent::Room;
            (!is_open).then(|| self.width(part, room))
        };
        self.share(parts.iter().map(long).collect(), gap, room)
    }

    fn heights(&self, parts: &[&Part], widths: &[f32], gap: f32, room: f32) -> Vec<f32> {
        let long = |(part, wide): (&&Part, &f32)| {
            let is_open = part.place.extent[1] == Extent::Room;
            (!is_open).then(|| self.height(part, *wide, room))
        };
        self.share(parts.iter().zip(widths).map(long).collect(), gap, room)
    }

    fn width(&self, part: &Part, room: f32) -> f32 {
        match part.place.extent[0] {
            Extent::Fixed => part.place.size[0],
            Extent::Room => room,
            Extent::Content => self.own_width(part, room),
        }
    }

    /// As wide as what is in it.
    fn own_width(&self, part: &Part, room: f32) -> f32 {
        match &part.kind {
            Kind::Text(words) => self.text(words, room).x,
            Kind::Button(button) => {
                let inside = (room - 2.0 * BUTTON_ROOM.x).max(0.0);
                self.text(&button.words, inside).x + 2.0 * BUTTON_ROOM.x
            }
            Kind::Panel {
                order,
                gap,
                padding,
                ..
            } => {
                let inside = (room - 2.0 * padding[0]).max(0.0);
                let parts = self.seen(&part.parts);
                // Here there is no room to fill yet.
                let widths = parts.iter().map(|part| match part.place.extent[0] {
                    Extent::Fixed => part.place.size[0],
                    _ => self.own_width(part, inside),
                });
                let wide = match order {
                    Order::Row => widths.sum::<f32>() + gap * parts.len().saturating_sub(1) as f32,
                    _ => widths.fold(0.0, f32::max),
                };
                wide + 2.0 * padding[0]
            }
            Kind::Picture { .. } | Kind::Bar { .. } => part.place.size[0],
        }
    }

    fn height(&self, part: &Part, wide: f32, room: f32) -> f32 {
        match part.place.extent[1] {
            Extent::Fixed => part.place.size[1],
            Extent::Room => room,
            Extent::Content => self.own_height(part, wide),
        }
    }

    fn own_height(&self, part: &Part, wide: f32) -> f32 {
        match &part.kind {
            Kind::Text(words) => self.text(words, wide).y,
            Kind::Button(button) => {
                let inside = (wide - 2.0 * BUTTON_ROOM.x).max(0.0);
                self.text(&button.words, inside).y + 2.0 * BUTTON_ROOM.y
            }
            Kind::Panel {
                order,
                gap,
                padding,
                ..
            } => {
                let inside = (wide - 2.0 * padding[0]).max(0.0);
                let parts = self.seen(&part.parts);
                let widths = match order {
                    Order::Row => self.widths(&parts, *gap, inside),
                    _ => parts.iter().map(|part| self.width(part, inside)).collect(),
                };
                let heights = parts.iter().zip(widths);
                let heights = heights.map(|(part, wide)| match part.place.extent[1] {
                    Extent::Fixed => part.place.size[1],
                    _ => self.own_height(part, wide),
                });
                let high = match order {
                    Order::Column => {
                        heights.sum::<f32>() + gap * parts.len().saturating_sub(1) as f32
                    }
                    _ => heights.fold(0.0, f32::max),
                };
                high + 2.0 * padding[1]
            }
            Kind::Picture { .. } | Kind::Bar { .. } => part.place.size[1],
        }
    }

    fn text(&self, words: &Words, wide: f32) -> Vec2 {
        (self.measure)(words, &filled(&words.text, self.values), wide)
    }
}

/// Where the text of a button is, if everything is drawn this much larger.
pub fn inside_button(rect: Rect, scale: f32) -> Rect {
    rect.shrink2(vec2(BUTTON_ROOM.x * scale, 0.0).min(rect.size() / 2.0))
}

/// The next button in a direction, as people expect it from where they all are.
pub fn next_button(buttons: &[(u32, Rect)], now: Option<u32>, way: Vec2) -> Option<u32> {
    let from = buttons.iter().find(|(id, _)| Some(*id) == now);
    let Some((_, from)) = from else {
        return buttons.first().map(|(id, _)| *id);
    };
    let far = |rect: &Rect, along: f32| {
        let apart = rect.center() - from.center();
        let (ahead, aside) = match way.x != 0.0 {
            true => (apart.x * way.x, apart.y.abs()),
            false => (apart.y * way.y, apart.x.abs()),
        };
        (ahead * along > 1.0).then_some(ahead * along + aside * 3.0)
    };
    let closest = |along: f32| {
        let others = buttons.iter().filter(|(id, _)| Some(*id) != now);
        let others = others.filter_map(|(id, rect)| Some((*id, far(rect, along)?)));
        others.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(id, _)| id)
    };
    // After the last one comes the first, in a column.
    closest(1.0).or_else(|| {
        if way.x != 0.0 {
            return None;
        }
        let aside = |rect: &Rect| (rect.center().x - from.center().x).abs() < rect.width() / 2.0;
        let column = buttons.iter().filter(|(_, rect)| aside(rect));
        let high = |rect: &Rect| rect.center().y * way.y;
        let first = column.min_by(|a, b| high(&a.1).total_cmp(&high(&b.1)));
        first.map(|(id, _)| *id)
    })
}

impl Document {
    pub fn screen(&self, id: u32) -> Option<&Arc<ScreenAsset>> {
        self.screens.iter().find(|known| known.id == id)
    }

    pub fn screen_mut(&mut self, id: u32) -> Result<&mut ScreenAsset, String> {
        let known = self.screens.iter_mut().find(|known| known.id == id);
        let known = known.ok_or_else(|| format!("There is no screen {id}."))?;
        Ok(Arc::make_mut(known))
    }

    /// The names of the screens with this image.
    pub fn screens_with_image(&self, image: u32) -> impl Iterator<Item = &str> {
        let screens = self.screens.iter();
        let screens = screens.filter(move |screen| screen.images().any(|id| id == image));
        screens.map(|screen| screen.name.as_str())
    }

    pub fn check_screens(&self) -> Result<(), String> {
        let mut ids = HashSet::from([0]);
        for screen in &self.screens {
            let name = &screen.name;
            if !ids.insert(screen.id) {
                return Err(format!("the screen {name:?} has the id of another"));
            }
            let fine = screen.check();
            fine.map_err(|error| format!("the screen {name:?} is broken: {error}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each letter is half as wide as the text is high.
    fn measure(words: &Words, text: &str, wide: f32) -> Vec2 {
        let long = text.chars().count() as f32 * words.size / 2.0;
        let lines = (long / wide.max(1.0)).ceil().max(1.0);
        vec2(long.min(wide), lines * words.size)
    }

    fn places(screen: &ScreenAsset, room: Vec2) -> Vec<(String, Rect)> {
        let values = |name: &str| match name {
            "health" => Some("72.4".to_string()),
            "points" => Some("5".to_string()),
            _ => None,
        };
        let plan = Plan {
            values: &values,
            measure: &measure,
        };
        let all = plan.lay_out(screen, room).into_iter();
        all.map(|(part, rect)| (part.name.clone(), rect)).collect()
    }

    fn place(all: &[(String, Rect)], name: &str) -> Rect {
        all.iter().find(|(known, _)| known == name).unwrap().1
    }

    #[test]
    fn ready_made_screens_are_right_on_every_shape_of_window() {
        for kind in 0..READY_MADE.len() {
            let screen = ScreenAsset::ready_made(kind, "My Game", 7);
            screen.check().unwrap();
            for size in [
                [1920.0, 1080.0],
                [3440.0, 1440.0],
                [800.0, 600.0],
                [390.0, 844.0],
            ] {
                let room = Plan::room(size.into());
                assert!((room.min_elem() - SHORT_SIDE).abs() < 0.01);
                let window = Rect::from_min_size(pos2(0.0, 0.0), room).expand(0.01);
                for (name, rect) in places(&screen, room) {
                    assert!(window.contains_rect(rect), "{name} {rect:?} in {room}");
                    assert!(rect.area() > 0.0, "{name} {rect:?}");
                }
            }
        }
    }

    #[test]
    fn panels_place_their_parts() {
        let screen = ScreenAsset::ready_made(2, "", 0);
        let all = places(&screen, vec2(1920.0, 1080.0));
        let health = place(&all, "Health");
        assert_eq!((health.left(), health.bottom()), (48.0, 1032.0));
        let bar = place(&all, "Health Bar");
        assert_eq!(bar.width(), health.width() - 56.0);
        // The label takes the room that the number leaves.
        let (label, number) = (place(&all, "Label"), place(&all, "Number"));
        assert_eq!(number.right(), bar.right());
        assert_eq!(label.right() + 12.0, number.left());
        let points = place(&all, "Points");
        assert_eq!((points.right(), points.top()), (1872.0, 48.0));
    }

    #[test]
    fn texts_and_bars_show_what_is_remembered() {
        let values = |name: &str| match name {
            "health" => Some("72.6".to_string()),
            "most" => Some("145.2".into()),
            "name" => Some("Ada".into()),
            "zero" => Some("-0.2".into()),
            _ => None,
        };
        let text = "{name}: {health} {health:2} {zero} [{none}] {open";
        assert_eq!(filled(text, &values), "Ada: 73 72.60 0 [0] {open");
        assert_eq!(
            names_in(text).collect::<Vec<_>>(),
            ["name", "health", "health", "zero", "none"]
        );
        assert!((fullness("health", "most", &values) - 0.5).abs() < 1e-5);
        assert_eq!(fullness("health", "50", &values), 1.0);
        assert_eq!(fullness("none", "0", &values), 0.0);
        let mut part = Part::new(1);
        assert!(is_there(&part, &values));
        part.only_if = "none".into();
        assert!(!is_there(&part, &values));
        part.only_if = "name".into();
        assert!(is_there(&part, &values));
    }

    #[test]
    fn the_keys_go_to_the_button_that_people_expect() {
        let at = |x: f32, y: f32| Rect::from_min_size(pos2(x, y), vec2(100.0, 40.0));
        let all = [
            (1, at(0.0, 0.0)),
            (2, at(0.0, 50.0)),
            (3, at(0.0, 100.0)),
            (4, at(300.0, 45.0)),
        ];
        let (down, right) = (vec2(0.0, 1.0), vec2(1.0, 0.0));
        assert_eq!(next_button(&all, None, down), Some(1));
        assert_eq!(next_button(&all, Some(1), down), Some(2));
        assert_eq!(next_button(&all, Some(3), down), Some(1));
        assert_eq!(next_button(&all, Some(1), -down), Some(3));
        assert_eq!(next_button(&all, Some(2), right), Some(4));
        assert_eq!(next_button(&all, Some(4), right), None);
        assert_eq!(next_button(&all, Some(4), -right), Some(2));
    }

    #[test]
    fn parts_move_and_keep_their_numbers() {
        let mut screen = ScreenAsset::ready_made(1, "", 0);
        let ids = |screen: &ScreenAsset| screen.all_parts().len();
        let before = ids(&screen);
        let menu = screen
            .all_parts()
            .iter()
            .find(|part| part.name == "Menu")
            .unwrap()
            .id;
        let quit = screen
            .all_parts()
            .iter()
            .find(|part| part.name == "Quit")
            .unwrap()
            .id;
        let (around, place, part) = screen.take(quit).unwrap();
        assert_eq!((around, place), (Some(menu), 3));
        assert_eq!(screen.put(part.clone(), around, 0), quit);
        assert_eq!(screen.part(menu).unwrap().parts[0].id, quit);
        // A copy gets another one.
        assert_ne!(screen.put(part, None, 9), quit);
        assert_eq!(ids(&screen), before + 1);
        screen.check().unwrap();
    }

    #[test]
    fn screens_are_the_same_after_saving() {
        for kind in 0..READY_MADE.len() {
            let screen = ScreenAsset::ready_made(kind, "My Game", u64::MAX);
            let text = serde_json::to_string(&screen).unwrap();
            assert_eq!(serde_json::from_str::<ScreenAsset>(&text).unwrap(), screen);
        }
        assert_eq!(Paint::read("#ff8800"), Some(Paint([255, 136, 0, 255])));
        assert_eq!(Paint::read("#ÄÄÄ"), None);
        assert!(Paint::read("#FF880").is_none());
    }
}
