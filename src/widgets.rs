//! The colors, fonts and controls that the editor is made of.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use egui::{
    Align, Align2, Color32, CornerRadius, DragValue, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Layout, Margin, Pos2, Rect, Response, RichText, ScrollArea, Sense, Stroke, StrokeKind,
    TextEdit, TextStyle, TextWrapMode, Ui, UiBuilder, Vec2, WidgetText,
    collapsing_header::CollapsingState,
    containers::menu::{MenuState, SubMenu},
    pos2, vec2,
};
use glam::Vec3;

use crate::icons::{self, Icon};

/// From the darkest: between panels, behind tabs, panels, and bars in them.
pub const GAP: Color32 = Color32::from_rgb(14, 15, 16);
pub const STRIP: Color32 = Color32::from_rgb(24, 25, 27);
pub const PANEL: Color32 = Color32::from_rgb(35, 37, 39);
pub const BAR: Color32 = Color32::from_rgb(47, 49, 51);
pub const FIELD: Color32 = Color32::from_rgb(21, 22, 24);
pub const LINE: Color32 = Color32::from_rgb(54, 57, 61);
pub const EDGE: Color32 = Color32::from_rgb(74, 78, 83);
pub const HOVER: Color32 = Color32::from_rgb(48, 51, 54);
pub const MENU: Color32 = Color32::from_rgb(41, 43, 46);
pub const TEXT: Color32 = Color32::from_rgb(211, 213, 216);
pub const SOFT: Color32 = Color32::from_rgb(162, 167, 173);
pub const DIM: Color32 = Color32::from_rgb(143, 148, 154);
pub const BRIGHT: Color32 = Color32::from_rgb(241, 241, 238);
/// Thin lines, buttons, and the background of what is selected.
pub const FOCUS: Color32 = Color32::from_rgb(106, 169, 236);
/// The part of a value's bar that is filled, also under the mouse and while it is dragged.
pub const BAR_FILL: Color32 = Color32::from_rgb(52, 80, 111);
pub const BAR_LIT: Color32 = Color32::from_rgb(61, 95, 133);
pub const BAR_HELD: Color32 = Color32::from_rgb(66, 105, 154);
pub const ACCENT: Color32 = Color32::from_rgb(54, 115, 181);
pub const SELECTED: Color32 = Color32::from_rgb(45, 79, 120);
pub const ON_SELECTED: Color32 = Color32::from_rgb(201, 216, 234);
pub const GO: Color32 = Color32::from_rgb(132, 189, 114);
pub const HALT: Color32 = Color32::from_rgb(224, 113, 108);
pub const WARNING: Color32 = Color32::from_rgb(220, 181, 101);
/// Around the selected objects.
pub const OUTLINE: Color32 = Color32::from_rgb(255, 157, 61);
/// The colors of x, y and z.
pub const AXES: [Color32; 3] = [
    Color32::from_rgb(240, 119, 123),
    Color32::from_rgb(146, 203, 107),
    Color32::from_rgb(117, 169, 245),
];

/// All of a picture, for showing it.
pub const WHOLE: Rect = Rect {
    min: Pos2::ZERO,
    max: pos2(1.0, 1.0),
};

pub const SMALL: f32 = 12.0;
pub const NORMAL: f32 = 13.0;

fn bold_code_family() -> FontFamily {
    FontFamily::Name("bold code".into())
}

/// Like the text of code, but bold.
pub fn bold_code(size: f32) -> FontId {
    FontId::new(size, bold_code_family())
}

fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

/// Only for the name of the engine.
pub fn name_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("name".into()))
}

pub fn soft(text: impl Into<String>) -> RichText {
    RichText::new(text).color(SOFT)
}

pub fn apply_style(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    // The usual fonts stay behind them, for letters that they lack.
    let mut others = fonts.families[&FontFamily::Proportional].clone();
    // The signs for the Command and Shift keys, which the fonts above lack.
    if cfg!(target_os = "macos")
        && let Ok(signs) = std::fs::read("/System/Library/Fonts/Apple Symbols.ttf")
    {
        let signs = Arc::new(FontData::from_owned(signs));
        fonts.font_data.insert("signs".into(), signs);
        others.insert(0, "signs".into());
    }
    for (name, data, family) in [
        (
            "Lato",
            &include_bytes!("../assets/fonts/Lato-Regular.ttf")[..],
            FontFamily::Proportional,
        ),
        (
            "Lato Bold",
            &include_bytes!("../assets/fonts/Lato-Bold.ttf")[..],
            bold_family(),
        ),
        (
            "Poppins",
            &include_bytes!("../assets/fonts/Poppins-SemiBold.ttf")[..],
            FontFamily::Name("name".into()),
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(data)));
        let list = [name.into()].into_iter().chain(others.clone()).collect();
        fonts.families.insert(family, list);
    }
    // For terminals: the letters of egui's Hack in bold, and the signs that programs draw there.
    for (name, data) in [
        (
            "Hack Bold",
            &include_bytes!("../assets/fonts/Hack-Bold.ttf")[..],
        ),
        (
            "DejaVu Sans Mono",
            &include_bytes!("../assets/fonts/DejaVuSansMono.ttf")[..],
        ),
    ] {
        let data = Arc::new(FontData::from_static(data));
        fonts.font_data.insert(name.into(), data);
    }
    let mut codes = fonts.families[&FontFamily::Monospace].clone();
    codes.insert(1, "DejaVu Sans Mono".into());
    if fonts.font_data.contains_key("signs") {
        codes.push("signs".into());
    }
    fonts.families.insert(FontFamily::Monospace, codes.clone());
    codes[0] = "Hack Bold".into();
    fonts.families.insert(bold_code_family(), codes);
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        for (name, size) in [
            (TextStyle::Body, NORMAL),
            (TextStyle::Button, NORMAL),
            (TextStyle::Small, SMALL),
            (TextStyle::Heading, 14.0),
        ] {
            style.text_styles.insert(name, font(size));
        }
        style.interaction.selectable_labels = false;
        style.spacing.item_spacing = vec2(4.0, 3.0);
        style.spacing.button_padding = vec2(9.0, 3.0);
        style.spacing.interact_size.y = 22.0;
        style.spacing.menu_margin = Margin::same(4);
        style.spacing.scroll = egui::style::ScrollStyle::thin();
        let visuals = &mut style.visuals;
        visuals.panel_fill = PANEL;
        visuals.window_fill = MENU;
        visuals.window_stroke = Stroke::new(1.0, EDGE);
        visuals.window_corner_radius = CornerRadius::same(5);
        visuals.menu_corner_radius = CornerRadius::same(4);
        visuals.extreme_bg_color = FIELD;
        visuals.selection.bg_fill = SELECTED;
        visuals.selection.stroke = Stroke::new(1.0, FOCUS);
        visuals.text_cursor.stroke.color = BRIGHT;
        visuals.weak_text_color = Some(DIM);
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.fg_stroke.color = TEXT;
        widgets.noninteractive.bg_stroke.color = LINE;
        for (widget, fill, text, edge) in [
            (&mut widgets.inactive, BAR, TEXT, LINE),
            (&mut widgets.hovered, HOVER, BRIGHT, EDGE),
            (&mut widgets.active, SELECTED, Color32::WHITE, FOCUS),
            (&mut widgets.open, HOVER, BRIGHT, EDGE),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.fg_stroke.color = text;
            widget.bg_stroke = Stroke::new(1.0, edge);
            widget.corner_radius = CornerRadius::same(3);
            widget.expansion = 0.0;
        }
    });
}

/// Text on one line, cut off if it is too long.
pub fn text_in(ui: &Ui, rect: Rect, align: Align, text: &str, font: FontId, color: Color32) {
    let text = WidgetText::from(RichText::new(text).color(color));
    let galley = text.into_galley(ui, Some(TextWrapMode::Truncate), rect.width(), font);
    let x = match align {
        Align::Min => rect.left(),
        Align::Center => rect.center().x - galley.size().x / 2.0,
        Align::Max => rect.right() - galley.size().x,
    };
    let place = pos2(x, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(place, galley, color);
}

/// A line around what the keyboard would use.
pub fn show_focus(ui: &Ui, response: &Response) {
    if response.has_focus() {
        let stroke = Stroke::new(1.0, FOCUS);
        ui.painter()
            .rect_stroke(response.rect, 3.0, stroke, StrokeKind::Inside);
    }
}

/// A part of the window as wide as there is room, with everything in one row.
pub fn bar<R>(
    ui: &mut Ui,
    height: f32,
    fill: Color32,
    margin: f32,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, fill);
    inside(ui, rect.shrink2(vec2(margin, 0.0)), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.horizontal_centered(content).inner
    })
}

/// The frame of a window in front of the others, without room around what is in it.
pub fn window_frame() -> Frame {
    Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0, EDGE))
        .corner_radius(5)
}

/// The button at the right end of the title of such a window. Returns true if it was clicked.
pub fn close_button(ui: &mut Ui, title: Rect) -> bool {
    let corner = Rect::from_min_size(title.right_top() - vec2(31.0, -3.0), vec2(27.0, 24.0));
    inside(ui, corner, |ui| {
        icon_button(ui, icons::CLOSE, "Close  Esc", Look::Plain, true).clicked()
    })
}

/// Shows something in a part of the window that is already taken.
pub fn inside<R>(ui: &mut Ui, rect: Rect, content: impl FnOnce(&mut Ui) -> R) -> R {
    let builder = UiBuilder::new()
        .max_rect(rect)
        .layout(Layout::top_down(Align::Min));
    let mut inner = ui.new_child(builder);
    inner.set_clip_rect(rect.expand(2.0).intersect(ui.clip_rect()));
    content(&mut inner)
}

pub fn separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(11.0, 16.0), Sense::hover());
    ui.painter()
        .vline(rect.center().x, rect.y_range(), Stroke::new(1.0, LINE));
}

/// How a button with only an icon looks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Plain,
    Selected,
    Filled(Color32),
}

pub fn icon_button(ui: &mut Ui, icon: Icon, hint: &str, look: Look, enabled: bool) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(27.0, 24.0), sense);
    let hovered = enabled && response.hovered();
    let (fill, color) = match look {
        _ if !enabled => (Color32::TRANSPARENT, Color32::from_rgb(106, 111, 117)),
        Look::Selected => (SELECTED, Color32::WHITE),
        Look::Filled(color) => (if hovered { HOVER } else { Color32::TRANSPARENT }, color),
        Look::Plain if hovered => (HOVER, BRIGHT),
        Look::Plain => (Color32::TRANSPARENT, TEXT),
    };
    ui.painter().rect_filled(rect, 3.0, fill);
    let square = Rect::from_center_size(rect.center(), Vec2::splat(16.0));
    match look {
        Look::Filled(_) if enabled => icon.paint_filled(ui.painter(), square, color),
        _ => icon.paint(ui.painter(), square, color),
    }
    show_focus(ui, &response);
    response.on_hover_text(hint)
}

pub fn drop_button_width(ui: &Ui, text: &str) -> f32 {
    let galley = ui.painter().layout_no_wrap(text.into(), font(NORMAL), TEXT);
    galley.size().x + 32.0
}

/// A button that opens a menu.
pub fn drop_button(ui: &mut Ui, text: &str) -> Response {
    drop_button_with(ui, None, text, drop_button_width(ui, text))
}

/// The same with an icon in front of its text, and as wide as `width`.
pub fn drop_button_with(ui: &mut Ui, icon: Option<Icon>, text: &str, width: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click());
    let edge = if response.hovered() { EDGE } else { LINE };
    ui.painter()
        .rect(rect, 3.0, BAR, Stroke::new(1.0, edge), StrokeKind::Inside);
    let mut left = rect.left() + 9.0;
    if let Some(icon) = icon {
        let center = pos2(left + 7.0, rect.center().y);
        let square = Rect::from_center_size(center, Vec2::splat(14.0));
        icon.paint(ui.painter(), square, TEXT);
        left += 20.0;
    }
    let place = Rect::from_x_y_ranges(left..=rect.right() - 18.0, rect.y_range());
    text_in(ui, place, Align::Min, text, font(NORMAL), TEXT);
    let arrow = Rect::from_center_size(rect.right_center() - vec2(12.0, 0.0), Vec2::splat(12.0));
    icons::DOWN.paint(ui.painter(), arrow, TEXT);
    show_focus(ui, &response);
    response
}

/// A button as wide as `width`, with an icon in front of its text.
pub fn wide_button(ui: &mut Ui, icon: Icon, text: &str, main: bool, width: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
    let (fill, edge, color) = match (main, response.hovered()) {
        (true, false) => (ACCENT, ACCENT, Color32::WHITE),
        (true, true) => (Color32::from_rgb(47, 103, 159), ACCENT, Color32::WHITE),
        (false, false) => (BAR, EDGE, TEXT),
        (false, true) => (HOVER, EDGE, BRIGHT),
    };
    ui.painter()
        .rect(rect, 3.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    let square = Rect::from_center_size(rect.left_center() + vec2(21.0, 0.0), Vec2::splat(16.0));
    icon.paint(ui.painter(), square, color);
    let font = if main { bold(NORMAL) } else { font(NORMAL) };
    let place = rect.with_min_x(rect.left() + 37.0);
    text_in(ui, place, Align::Min, text, font, color);
    show_focus(ui, &response);
    response
}

/// Buttons side by side, of which one is chosen. Returns the one that was clicked.
pub fn choices(ui: &mut Ui, names: &[&str], chosen: Option<usize>) -> Option<usize> {
    choices_with(ui, names, chosen, 20.0)
}

/// The same with less room around short names.
pub fn tight_choices(ui: &mut Ui, names: &[&str], chosen: Option<usize>) -> Option<usize> {
    choices_with(ui, names, chosen, 11.0)
}

fn choices_with(ui: &mut Ui, names: &[&str], chosen: Option<usize>, margin: f32) -> Option<usize> {
    let galleys: Vec<_> = names
        .iter()
        .map(|name| {
            let name = name.to_string();
            ui.painter()
                .layout_no_wrap(name, font(NORMAL), Color32::PLACEHOLDER)
        })
        .collect();
    let width = galleys
        .iter()
        .map(|galley| galley.size().x.ceil() + margin)
        .sum();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
    ui.painter().rect_filled(rect, 3.0, FIELD);
    let mut clicked = None;
    let mut left = rect.left();
    for (index, galley) in galleys.into_iter().enumerate() {
        let size = vec2(galley.size().x.ceil() + margin, 24.0);
        let part = Rect::from_min_size(pos2(left, rect.top()), size);
        left = part.right();
        let id = ui
            .scope_id()
            .with(("choice", names[index], rect.min.x as i32, rect.min.y as i32));
        let response = ui.interact(part, id, Sense::click());
        let (fill, color) = match chosen == Some(index) {
            true => (SELECTED, Color32::WHITE),
            false if response.hovered() => (HOVER, BRIGHT),
            false => (Color32::TRANSPARENT, TEXT),
        };
        ui.painter().rect_filled(part, 3.0, fill);
        let place = part.center() - galley.size() / 2.0;
        ui.painter().galley(place, galley, color);
        if index > 0 {
            let line = Stroke::new(1.0, LINE);
            ui.painter().vline(part.left(), part.y_range(), line);
        }
        show_focus(ui, &response);
        if response.clicked() {
            clicked = Some(index);
        }
    }
    ui.painter()
        .rect_stroke(rect, 3.0, Stroke::new(1.0, LINE), StrokeKind::Inside);
    clicked
}

/// The names of panels that share a place. Returns the one that was clicked.
pub fn tabs(ui: &mut Ui, names: &[&str], chosen: usize) -> Option<usize> {
    tabs_with(ui, names, chosen, |_| {})
}

/// The same with something at the right end, which starts there.
pub fn tabs_with(
    ui: &mut Ui,
    names: &[&str],
    chosen: usize,
    right: impl FnOnce(&mut Ui),
) -> Option<usize> {
    let mut clicked = None;
    bar(ui, 26.0, STRIP, 0.0, |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (index, name) in names.iter().enumerate() {
            let galley =
                ui.painter()
                    .layout_no_wrap(name.to_string(), font(NORMAL), Color32::PLACEHOLDER);
            let size = vec2(galley.size().x + 24.0, 26.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            let mut color = if response.hovered() { BRIGHT } else { SOFT };
            if index == chosen {
                color = BRIGHT;
                ui.painter().rect_filled(rect, 0.0, PANEL);
                let line = rect.with_max_y(rect.top() + 2.0);
                ui.painter().rect_filled(line, 0.0, FOCUS);
            }
            let place = rect.center() - galley.size() / 2.0 + vec2(0.0, 1.0);
            ui.painter().galley(place, galley, color);
            show_focus(ui, &response);
            if response.clicked() {
                clicked = Some(index);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
    clicked
}

/// A line in a list.
#[derive(Default)]
pub struct Row<'a> {
    pub icon: Option<Icon>,
    pub text: &'a str,
    pub right: &'a str,
    pub selected: bool,
    pub dim: bool,
    /// How far to the right it starts, for what is inside something else.
    pub indent: f32,
}

impl Row<'_> {
    /// `end` is how much room to leave on the right.
    pub fn show(&self, ui: &mut Ui, height: f32, end: f32) -> Response {
        let size = vec2(ui.available_width(), height);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let (fill, color, small) = match self.selected {
            true => (SELECTED, Color32::WHITE, ON_SELECTED),
            false if response.hovered() => (HOVER, TEXT, SOFT),
            false => (Color32::TRANSPARENT, TEXT, SOFT),
        };
        let color = if self.dim && !self.selected {
            DIM
        } else {
            color
        };
        ui.painter().rect_filled(rect, 0.0, fill);
        let mut left = rect.left() + 10.0 + self.indent;
        if let Some(icon) = self.icon {
            let middle = pos2(left + 8.0, rect.center().y);
            icon.paint(
                ui.painter(),
                Rect::from_center_size(middle, Vec2::splat(16.0)),
                color,
            );
            left += 23.0;
        }
        let right = rect.right() - end;
        let place = Rect::from_x_y_ranges(left..=right, rect.y_range());
        let room = ui
            .painter()
            .layout_no_wrap(self.right.into(), font(SMALL), small)
            .size()
            .x;
        text_in(ui, place, Align::Max, self.right, font(SMALL), small);
        let place = place.with_max_x(right - room - 6.0);
        text_in(ui, place, Align::Min, self.text, font(NORMAL), color);
        show_focus(ui, &response);
        response
    }
}

/// An entry of the menus at the top, for finding it by its name.
#[derive(Clone, PartialEq, Debug)]
pub struct MenuEntry {
    pub menu: String,
    pub name: String,
    pub keys: String,
    pub chosen: bool,
    pub enabled: bool,
}

/// Goes through the menus without showing them, to list what is in them or to use one entry.
#[derive(Default)]
struct Listing {
    menu: String,
    found: Vec<MenuEntry>,
    /// Which entry to use, counted from the first one.
    used: Option<usize>,
}

/// Shared, because a value in egui's memory is copied each time that it is read, and every entry reads
/// it.
type SharedListing = Arc<Mutex<Listing>>;

fn listing_id() -> egui::Id {
    egui::Id::unique("listing the menus")
}

fn listing(ui: &Ui) -> Option<SharedListing> {
    ui.data(|data| data.get_temp(listing_id()))
}

fn opened(listing: &SharedListing) -> MutexGuard<'_, Listing> {
    listing.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lists the entries of the menus that `menus` shows. Uses one of them if its place in
/// that list is given, just as a click on it would.
pub fn list_menus(ui: &mut Ui, used: Option<usize>, menus: impl FnOnce(&mut Ui)) -> Vec<MenuEntry> {
    let listing = SharedListing::new(Mutex::new(Listing {
        used,
        ..Listing::default()
    }));
    ui.data_mut(|data| data.insert_temp(listing_id(), listing.clone()));
    hidden(ui, 245.0, menus);
    ui.data_mut(|data| data.remove::<SharedListing>(listing_id()));
    std::mem::take(&mut opened(&listing).found)
}

pub fn is_listing(ui: &Ui) -> bool {
    listing(ui).is_some()
}

/// What the next entries are in, while the menus are listed.
pub fn list_menu(ui: &Ui, name: &str) {
    if let Some(listing) = listing(ui) {
        opened(&listing).menu = name.into();
    }
}

/// An entry of a menu. Returns true if it was chosen.
pub fn menu_item(ui: &mut Ui, name: &str, keys: &str, chosen: bool, enabled: bool) -> bool {
    if let Some(listing) = listing(ui) {
        let mut listing = opened(&listing);
        let entry = MenuEntry {
            menu: listing.menu.clone(),
            name: name.into(),
            keys: keys.into(),
            chosen,
            enabled,
        };
        let is_used = enabled && listing.used == Some(listing.found.len());
        listing.found.push(entry);
        return is_used;
    }
    ui.set_width(245.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), sense);
    let lit = enabled && (response.hovered() || response.has_focus());
    let (color, small) = match (enabled, lit) {
        (false, _) => (
            Color32::from_rgb(106, 111, 117),
            Color32::from_rgb(106, 111, 117),
        ),
        (true, true) => (Color32::WHITE, ON_SELECTED),
        (true, false) => (TEXT, SOFT),
    };
    if lit {
        ui.painter().rect_filled(rect, 3.0, SELECTED);
    }
    if chosen {
        let tick = Rect::from_center_size(rect.left_center() + vec2(12.0, 0.0), Vec2::splat(13.0));
        icons::TICK.paint(ui.painter(), tick, color);
    }
    let place = Rect::from_x_y_ranges(rect.left() + 26.0..=rect.right() - 8.0, rect.y_range());
    text_in(ui, place, Align::Min, name, font(NORMAL), color);
    text_in(ui, place, Align::Max, keys, font(NORMAL), small);
    if response.clicked() {
        ui.close();
    }
    response.clicked()
}

/// The entries of a menu, which scroll if they don't all fit in the window.
pub fn tall_menu(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    // Room for the bar that the menu hangs from, and its edges.
    let most = ui.ctx().content_rect().height() - 48.0;
    ScrollArea::vertical()
        .max_height(most)
        // A new menu is first measured in less room than it has.
        .min_scrolled_height(most)
        .show(ui, content);
}

/// An entry of a menu that opens another menu beside it.
pub fn sub_menu(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui)) {
    // What is in it only makes sense there.
    if is_listing(ui) {
        return;
    }
    ui.set_width(245.0);
    let sense = if ui.is_enabled() {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(245.0, 24.0), sense);
    let menu = SubMenu::id_from_widget_id(response.id);
    let is_open = MenuState::from_ui(ui, |state, _| state.open_item == Some(menu));
    let lit = ui.is_enabled() && (is_open || response.hovered() || response.has_focus());
    let color = if lit { Color32::WHITE } else { TEXT };
    if lit {
        ui.painter().rect_filled(rect, 3.0, SELECTED);
    }
    let place = Rect::from_x_y_ranges(rect.left() + 26.0..=rect.right() - 24.0, rect.y_range());
    text_in(ui, place, Align::Min, name, font(NORMAL), color);
    let arrow = Rect::from_center_size(rect.right_center() - vec2(13.0, 0.0), Vec2::splat(11.0));
    icons::FOLD.paint(ui.painter(), arrow, color);
    SubMenu::new().show(ui, &response, |ui| tall_menu(ui, content));
}

/// What the entries below it in a menu are about.
pub fn menu_title(ui: &mut Ui, name: &str) {
    ui.set_width(220.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let place = rect.with_min_x(rect.left() + 8.0);
    text_in(ui, place, Align::Min, name, font(SMALL), DIM);
}

pub fn menu_line(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
    let line = Stroke::new(1.0, LINE);
    ui.painter().hline(rect.x_range(), rect.center().y, line);
}

pub fn search(ui: &mut Ui, text: &mut String, width: f32) {
    search_for(ui, text, width, "Search");
}

pub fn search_for(ui: &mut Ui, text: &mut String, width: f32, hint: &str) -> Response {
    let field = TextEdit::singleline(text)
        .hint_text(hint)
        .margin(Margin {
            left: 26,
            right: 6,
            top: 3,
            bottom: 3,
        })
        .desired_width(width);
    let response = ui.add(field);
    let middle = response.rect.left_center() + vec2(14.0, 0.0);
    let square = Rect::from_center_size(middle, Vec2::splat(14.0));
    icons::FIND.paint(ui.painter(), square, SOFT);
    response
}

/// What the sections of a panel need to know about the search above them.
#[derive(Clone, Default)]
struct Sections {
    /// In lower case. Empty if nothing is searched for.
    words: String,
    /// The section being drawn isn't called that, so only its values that are.
    only_values: Option<Values>,
    /// Folds or unfolds all of them.
    fold: Option<bool>,
    /// Whether one is open, and whether there is one at all.
    any_open: bool,
    any: bool,
}

/// Where the values that were found go. The rest of their section is drawn out of sight.
#[derive(Clone)]
struct Values {
    area: Rect,
    next: f32,
    clip: Rect,
    enabled: bool,
    id: egui::Id,
}

fn sections_id() -> egui::Id {
    egui::Id::unique("sections of a panel")
}

fn sections(ui: &Ui) -> Option<Sections> {
    ui.data(|data| data.get_temp(sections_id()))
}

fn change_sections(ui: &Ui, change: impl FnOnce(&mut Sections)) {
    ui.data_mut(|data| {
        if let Some(mut known) = data.get_temp::<Sections>(sections_id()) {
            change(&mut known);
            data.insert_temp(sections_id(), known);
        }
    });
}

/// Whether the sections being drawn are searched, so that what is around them would be in the way.
pub fn is_searching(ui: &Ui) -> bool {
    sections(ui).is_some_and(|known| !known.words.is_empty())
}

/// The field to search the sections of a panel, with a button that folds or unfolds all of them.
pub fn section_search(ui: &mut Ui, panel: &str, text: &mut String, hint: &str) {
    bar(ui, 34.0, PANEL, 8.0, |ui| {
        let width = ui.available_width() - 32.0;
        let field = search_for(ui, text, width, hint);
        if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            text.clear();
        }
        let any_open = egui::Id::unique(("open sections", panel));
        let open = ui.data(|data| data.get_temp(any_open)).unwrap_or(true);
        let (icon, hint) = match open {
            true => (icons::FOLD_ALL, "Fold all sections"),
            false => (icons::UNFOLD_ALL, "Unfold all sections"),
        };
        // While searching, all that has something is open.
        if icon_button(ui, icon, hint, Look::Plain, text.is_empty()).clicked() {
            let id = egui::Id::unique(("fold sections", panel));
            ui.data_mut(|data| data.insert_temp(id, !open));
        }
    });
}

/// Draws the sections of a panel, or only what is in them with the searched name.
pub fn searched_sections(
    ui: &mut Ui,
    panel: &str,
    text: &mut String,
    content: impl FnOnce(&mut Ui),
) {
    let fold = egui::Id::unique(("fold sections", panel));
    let new = Sections {
        words: text.trim().to_lowercase(),
        fold: ui.data_mut(|data| data.remove_temp(fold)),
        ..Sections::default()
    };
    ui.data_mut(|data| data.insert_temp(sections_id(), new));
    content(ui);
    let done = ui.data_mut(|data| data.remove_temp::<Sections>(sections_id()));
    let done = done.unwrap_or_default();
    if done.words.is_empty() {
        let any_open = egui::Id::unique(("open sections", panel));
        ui.data_mut(|data| data.insert_temp(any_open, done.any_open));
    } else if !done.any {
        Frame::new()
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.label(soft(format!("Nothing here is called “{}”.", text.trim())));
                ui.add_space(6.0);
                if ui.button("Clear Search").clicked() {
                    text.clear();
                }
            });
    }
}

/// Text in one line, with the searched part marked.
pub fn marked_text(ui: &Ui, rect: Rect, text: &str, words: &str, font: FontId, color: Color32) {
    let lower = text.to_lowercase();
    // Some letters get longer in lower case, and then the places don't match.
    if let Some(start) = lower.find(words).filter(|_| !words.is_empty())
        && lower.len() == text.len()
        && let (Some(before), Some(found)) =
            (text.get(..start), text.get(start..start + words.len()))
    {
        let width = |text: &str| {
            let galley = ui
                .painter()
                .layout_no_wrap(text.into(), font.clone(), color);
            galley.size().x
        };
        let from = rect.left() + width(before);
        let to = (from + width(found)).min(rect.right());
        if from < to {
            let mark = Rect::from_x_y_ranges(from - 1.0..=to + 1.0, rect.y_range());
            let mark = mark.shrink2(vec2(0.0, (rect.height() - 17.0).max(0.0) / 2.0));
            ui.painter().rect_filled(mark, 2.0, SELECTED);
        }
    }
    text_in(ui, rect, Align::Min, text, font, color);
}

/// A part of the inspector that can be folded. It slides open and closed.
pub fn section(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui)) {
    Section::new(name).show(ui, content);
}

/// The same for a name that can change. It stays folded by its `id`.
pub fn section_named(ui: &mut Ui, id: &str, name: &str, content: impl FnOnce(&mut Ui)) {
    let section = Section {
        id,
        ..Section::new(name)
    };
    section.show(ui, content);
}

pub struct Section<'a> {
    pub id: &'a str,
    pub name: &'a str,
    /// What is in it, at the right. Only while it is folded, unless `always` is true.
    pub summary: &'a str,
    pub always: bool,
    /// Nothing in it is set, so it starts folded.
    pub quiet: bool,
    /// What it is about, if each has its own that is folded or not.
    pub owner: usize,
    /// Something in it is to be seen now.
    pub open_now: bool,
}

impl<'a> Section<'a> {
    pub fn new(name: &'a str) -> Self {
        Self {
            id: name,
            name,
            summary: "",
            always: false,
            quiet: false,
            owner: 0,
            open_now: false,
        }
    }

    fn header(&self, ui: &mut Ui, openness: f32, words: &str) -> Response {
        let size = vec2(ui.available_width(), 24.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let lit =
            ui.ctx()
                .animate_bool_with_time(response.id.with("lit"), response.hovered(), 0.12);
        let fill = BAR.lerp_to_gamma(Color32::from_rgb(54, 58, 62), lit);
        ui.painter().rect_filled(rect, 0.0, fill);
        let middle = rect.left_center() + vec2(14.0, 0.0);
        let square = Rect::from_center_size(middle, Vec2::splat(11.0));
        let icon = if openness > 0.5 {
            icons::DOWN
        } else {
            icons::FOLD
        };
        icon.paint(ui.painter(), square, BRIGHT);
        let place = rect.with_min_x(rect.left() + 25.0);
        marked_text(ui, place, self.name, words, bold(NORMAL), BRIGHT);
        let shown = if self.always { 1.0 } else { 1.0 - openness };
        if !self.summary.is_empty() && shown > 0.0 {
            let galley =
                ui.painter()
                    .layout_no_wrap(self.name.into(), bold(NORMAL), Color32::PLACEHOLDER);
            let place = place.with_min_x(place.left() + galley.size().x + 10.0);
            let place = place.with_max_x(rect.right() - 10.0);
            let color = SOFT.gamma_multiply(shown);
            text_in(ui, place, Align::Max, self.summary, font(SMALL), color);
        }
        show_focus(ui, &response);
        response
    }

    pub fn show(self, ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
        let known = sections(ui).unwrap_or_default();
        if !known.words.is_empty() {
            self.show_found(ui, &known.words, content);
            ui.add_space(1.0);
            return;
        }
        // Only the first time. It must not close while its last value is dragged to zero.
        let id = ui.scope_id().with(("folded", self.id, self.owner));
        let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, !self.quiet);
        if let Some(open) = known.fold.or(self.open_now.then_some(true)) {
            state.set_open(open);
        }
        let openness = state.openness(ui.ctx());
        if self.header(ui, openness, "").clicked() {
            state.toggle(ui);
        }
        change_sections(ui, |known| {
            known.any = true;
            known.any_open |= state.is_open();
        });
        // What is under it moves along with it, instead of jumping.
        state.show_body_unindented(ui, |ui| {
            body().show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                content(ui);
            });
        });
        ui.add_space(1.0);
    }

    fn show_found(&self, ui: &mut Ui, words: &str, content: impl FnOnce(&mut Ui)) {
        ui.push_id(("found", self.id), |ui| {
            if self.name.to_lowercase().contains(words) {
                self.header(ui, 1.0, words);
                body().show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    change_sections(ui, |known| {
                        known.any = true;
                        // Its values are only marked, not chosen from.
                        known.only_values = None;
                    });
                    content(ui);
                });
                return;
            }
            let whole = ui.available_rect_before_wrap();
            let margin = body().inner_margin;
            let area = Rect::from_x_y_ranges(
                whole.left() + margin.leftf()..=whole.right() - margin.rightf(),
                whole.y_range(),
            );
            let start = whole.top() + 24.0 + margin.topf();
            let values = Values {
                area,
                next: start,
                clip: ui.clip_rect(),
                enabled: ui.is_enabled(),
                id: ui.scope_id(),
            };
            change_sections(ui, |known| known.only_values = Some(values));
            hidden(ui, area.width(), content);
            let values = sections(ui).and_then(|known| known.only_values);
            change_sections(ui, |known| known.only_values = None);
            let end = values.map_or(start, |values| values.next);
            if end > start {
                change_sections(ui, |known| known.any = true);
                self.header(ui, 1.0, words);
                let width = ui.available_width();
                let height = end - start + margin.topf() + margin.bottomf();
                ui.allocate_exact_size(vec2(width, height), Sense::hover());
            }
        });
    }
}

/// What is in a section.
fn body() -> Frame {
    Frame::new().inner_margin(Margin {
        left: 25,
        right: 6,
        top: 5,
        bottom: 7,
    })
}

/// Runs `content` where nobody can see or use it, for what it does besides being drawn.
pub fn hidden(ui: &mut Ui, width: f32, content: impl FnOnce(&mut Ui)) {
    let rect = Rect::from_min_size(pos2(-1e5, -1e5), vec2(width, 1e4));
    let builder = UiBuilder::new()
        .id_salt("out of sight")
        .max_rect(rect)
        .layout(Layout::top_down(Align::Min))
        .disabled()
        .invisible();
    let mut out_of_sight = ui.new_child(builder);
    out_of_sight.set_clip_rect(Rect::NOTHING);
    content(&mut out_of_sight);
}

/// A value with its name in front, and an arrow behind it that puts back its usual value.
/// Returns true if that was clicked.
pub fn property(ui: &mut Ui, name: &str, changed: bool, content: impl FnOnce(&mut Ui)) -> bool {
    wide_property(ui, name, 70.0, changed, content)
}

/// The same, but grayed out if it does nothing now.
pub fn property_if(
    ui: &mut Ui,
    enabled: bool,
    name: &str,
    changed: bool,
    content: impl FnOnce(&mut Ui),
) -> bool {
    let reset = in_found_row(ui, name, name, |ui, words| {
        ui.add_enabled_ui(enabled, |ui| {
            property_row(ui, name, words, 70.0, changed, content)
        })
        .inner
    });
    reset.unwrap_or(false)
}

/// The same, with this much room for the name.
pub fn wide_property(
    ui: &mut Ui,
    name: &str,
    width: f32,
    changed: bool,
    content: impl FnOnce(&mut Ui),
) -> bool {
    in_found_row(ui, name, name, |ui, words| {
        property_row(ui, name, words, width, changed, content)
    })
    .unwrap_or(false)
}

/// Draws a row of a section. While its panel is searched, only if `searched` has the words in it.
pub fn in_found_row<R>(
    ui: &mut Ui,
    name: &str,
    searched: &str,
    content: impl FnOnce(&mut Ui, &str) -> R,
) -> Option<R> {
    let known = sections(ui).unwrap_or_default();
    let Some(mut values) = known.only_values else {
        return Some(content(ui, &known.words));
    };
    if !searched.to_lowercase().contains(&known.words) {
        return None;
    }
    let place = values.area.with_min_y(values.next);
    let mut builder = UiBuilder::new()
        .max_rect(place)
        .layout(Layout::top_down(Align::Min))
        .layer_id(ui.layer_id())
        .style(ui.style().clone());
    if !values.enabled {
        builder = builder.disabled();
    }
    let mut row = Ui::new(ui.ctx().clone(), values.id.with(name), builder);
    row.set_clip_rect(values.clip);
    row.spacing_mut().item_spacing.y = 3.0;
    let result = content(&mut row, &known.words);
    values.next = row.min_rect().bottom() + 3.0;
    change_sections(ui, |known| known.only_values = Some(values));
    Some(result)
}

fn property_row(
    ui: &mut Ui,
    name: &str,
    words: &str,
    width: f32,
    changed: bool,
    content: impl FnOnce(&mut Ui),
) -> bool {
    let size = vec2(ui.available_width(), 22.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let label = rect.with_max_x(rect.left() + width);
    marked_text(ui, label, name, words, font(NORMAL), TEXT);
    let place = Rect::from_x_y_ranges(label.right() + 2.0..=rect.right() - 20.0, rect.y_range());
    inside(ui, place, |ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.horizontal_centered(content);
    });
    changed && back_arrow(ui, rect, name, "Back to the usual value")
}

/// The arrow at the right end of a row that puts something back. Returns true if it was clicked.
pub fn back_arrow(ui: &mut Ui, row: Rect, name: &str, hint: &str) -> bool {
    let arrow = Rect::from_center_size(row.right_center() - vec2(8.0, 0.0), vec2(16.0, 20.0));
    let id = ui.scope_id().with(("reset", name));
    let response = ui.interact(arrow, id, Sense::click());
    let color = if response.hovered() { FOCUS } else { SOFT };
    let square = Rect::from_center_size(arrow.center(), Vec2::splat(12.0));
    icons::BACK.paint(ui.painter(), square, color);
    show_focus(ui, &response);
    response.on_hover_text(hint).clicked()
}

/// A number that can be dragged or typed, with a colored edge and a letter if it is one of three.
pub fn number_field(ui: &mut Ui, axis: Option<usize>, width: f32, field: DragValue) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
    ui.painter()
        .rect(rect, 3.0, FIELD, Stroke::new(1.0, LINE), StrokeKind::Inside);
    let mut place = rect.shrink(1.0);
    if let Some(axis) = axis {
        let edge = rect.with_max_x(rect.left() + 2.0);
        ui.painter().rect_filled(edge, 1.0, AXES[axis]);
        let letter = rect.left_center() + vec2(7.0, 0.0);
        let name = ["X", "Y", "Z"][axis];
        ui.painter()
            .text(letter, Align2::LEFT_CENTER, name, font(SMALL), SOFT);
        place.min.x += 14.0;
    }
    // Esc puts back the number that was there, as it does in the bars.
    let field = field.update_while_editing(false);
    inside(ui, place, |ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for widget in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            widget.weak_bg_fill = Color32::TRANSPARENT;
            widget.bg_stroke = Stroke::NONE;
        }
        ui.spacing_mut().button_padding = vec2(2.0, 1.0);
        ui.add_sized(place.size(), field)
    })
}

/// With as many digits as fit, and none that say nothing.
pub fn short_number(number: f64) -> String {
    let digits = match number.abs() {
        ..1.0 => 3,
        ..100.0 => 2,
        _ => 1,
    };
    let text = format!("{number:.digits$}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

/// How a value may be changed.
#[derive(Clone)]
pub struct Range {
    pub limits: std::ops::RangeInclusive<f32>,
    /// How much it changes for each point that the mouse moves.
    pub speed: f32,
    pub unit: &'static str,
}

pub fn vector(ui: &mut Ui, name: &str, value: &mut Vec3, usual: Vec3, range: &Range) {
    let reset = property(ui, name, *value != usual, |ui| {
        let width = (ui.available_width() - 6.0) / 3.0;
        for axis in 0..3 {
            let field = DragValue::new(&mut value[axis])
                .speed(range.speed)
                .range(range.limits.clone())
                // Only showing a number must not change it.
                .clamp_existing_to_range(false)
                .custom_formatter(|number, _| short_number(number));
            number_field(ui, Some(axis), width, field).on_hover_text(range.unit);
        }
    });
    if reset {
        *value = usual;
    }
}

/// How much room values have on a bar.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Room {
    Even,
    /// Small values get more.
    Fine,
    /// For a volume in decibels, where the loud ones get more.
    Loud,
}

/// How a value lies between its limits, for the bar that shows it.
pub struct Scale {
    pub limits: std::ops::RangeInclusive<f32>,
    pub room: Room,
}

impl Scale {
    /// From 0 at the left end to 1 at the right.
    pub fn place(&self, value: f32) -> f32 {
        let (least, most) = (*self.limits.start(), *self.limits.end());
        let value = value.clamp(least, most);
        let place = match self.room {
            Room::Loud => ((value - least) / (most - least)).powf(1.6),
            Room::Fine if least > 0.0 => (value / least).ln() / (most / least).ln(),
            // Zero has no logarithm, so it is moved by a little.
            Room::Fine if least == 0.0 => (value / most * 1000.0).ln_1p() / 1000f32.ln_1p(),
            _ => (value - least) / (most - least),
        };
        if place.is_finite() { place } else { 0.0 }
    }

    /// The value at a place, without digits that nobody asked for.
    pub fn value(&self, place: f32, digits: i32) -> f32 {
        let (least, most) = (*self.limits.start(), *self.limits.end());
        let value = match self.room {
            Room::Loud => least + place.powf(1.0 / 1.6) * (most - least),
            Room::Fine if least > 0.0 => least * (most / least).powf(place),
            Room::Fine if least == 0.0 => (place * 1000f32.ln_1p()).exp_m1() * most / 1000.0,
            _ => least + place * (most - least),
        };
        // Steps of the range, as a value close to zero in it would never become zero.
        let size = match self.room {
            Room::Fine => value.abs(),
            _ => value.abs().max((most - least) / 100.0),
        };
        let digits = (digits - 1 - size.max(1e-6).log10().floor() as i32).max(0);
        let tens = 10f64.powi(digits);
        let rounded = (f64::from(value) * tens).round() / tens;
        (rounded as f32).clamp(least, most)
    }
}

pub const BAR_HINT: &str = "Drag to change, Shift for small steps. Click to type.";

/// A value as a bar that is filled up to it. It is dragged anywhere, or clicked to type a number.
/// Small values get more room if `fine` is true. It stops at the `usual` value on its way.
pub fn value_bar(
    ui: &mut Ui,
    value: &mut f32,
    limits: std::ops::RangeInclusive<f32>,
    fine: bool,
    unit: &str,
    usual: Option<f32>,
) -> Response {
    let room = if fine { Room::Fine } else { Room::Even };
    let text = |value| format!("{}{unit}", short_number(f64::from(value)));
    value_bar_as(ui, value, Scale { limits, room }, unit, usual, &text)
}

/// The same with its own words for the value. `unit` can be typed after a number.
pub fn value_bar_as(
    ui: &mut Ui,
    value: &mut f32,
    scale: Scale,
    unit: &str,
    usual: Option<f32>,
    words: &dyn Fn(f32) -> String,
) -> Response {
    let before = *value;
    let size = vec2(ui.available_width().max(30.0), 22.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let id = response.id;
    let (typing, dragging) = (id.with("typing"), id.with("dragging"));
    let small = ui.input(|input| input.modifiers.shift);
    let digits = if small { 4 } else { 3 };

    if response.dragged() {
        let start = || scale.place(before);
        let known = ui.data(|data| data.get_temp::<f32>(dragging));
        let place = known.filter(|_| !response.drag_started());
        let step = response.drag_delta().x / rect.width() * if small { 0.1 } else { 1.0 };
        let place = (place.unwrap_or_else(start) + step).clamp(0.0, 1.0);
        ui.data_mut(|data| data.insert_temp(dragging, place));
        let near = |usual: &f32| !small && (scale.place(*usual) - place).abs() < 1.0 / 90.0;
        if step != 0.0 {
            *value = match usual.filter(near) {
                Some(usual) => usual,
                None => scale.value(place, digits),
            };
        }
    }

    let mut text = ui.data(|data| data.get_temp::<String>(typing));
    let focused = response.has_focus();
    // A number that is typed on a chosen bar goes into it.
    let typed = focused.then(|| {
        ui.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Text(text)
                    if text.starts_with(|c: char| c.is_ascii_digit() || "-.,".contains(c)) =>
                {
                    Some(text.clone())
                }
                _ => None,
            })
        })
    });
    let typed = typed.flatten();
    let starts = text.is_none() && (response.clicked() || typed.is_some());
    // From where its text is selected.
    let mut chosen = None;
    if starts {
        let whole = typed.is_none();
        let new = typed.unwrap_or_else(|| short_number(f64::from(before)));
        chosen = Some(if whole { 0 } else { new.chars().count() });
        // It is in the text already.
        ui.input_mut(|input| {
            input
                .events
                .retain(|event| !matches!(event, egui::Event::Text(_)));
        });
        text = Some(new);
    }
    // All arrows change the value, instead of going to another control.
    let arrows = egui::EventFilter {
        horizontal_arrows: true,
        vertical_arrows: true,
        ..Default::default()
    };
    let presses = |ui: &Ui, key| ui.input(|input| input.num_presses(key)) as f32;
    let mut steps = 0.0;
    if focused || text.is_some() {
        steps += presses(ui, egui::Key::ArrowUp) - presses(ui, egui::Key::ArrowDown);
    }
    if focused {
        ui.memory_mut(|memory| memory.set_focus_lock_filter(id, arrows));
        steps += presses(ui, egui::Key::ArrowRight) - presses(ui, egui::Key::ArrowLeft);
    }
    if steps != 0.0 {
        let step = steps / if small { 1000.0 } else { 100.0 };
        let place = (scale.place(*value) + step).clamp(0.0, 1.0);
        *value = scale.value(place, digits);
        text = text.map(|_| short_number(f64::from(*value)));
    }

    let held = response.is_pointer_button_down_on() || response.dragged();
    let lit = ui.ctx().animate_bool_with_time(
        id.with("lit"),
        response.hovered() && !held && ui.is_enabled(),
        0.12,
    );
    let edge = if held || text.is_some() { FOCUS } else { LINE };
    let line = Stroke::new(1.0, edge);
    ui.painter()
        .rect(rect, 3.0, FIELD, line, StrokeKind::Inside);
    if let Some(mut text) = text {
        let field = TextEdit::singleline(&mut text)
            .id(typing)
            .frame(Frame::NONE)
            .margin(Margin::symmetric(7, 0))
            .align(Align2::RIGHT_CENTER)
            .font(font(NORMAL))
            .text_color(BRIGHT);
        let field = inside(ui, rect, |ui| ui.add_sized(rect.size(), field));
        if let Some(start) = chosen {
            // After it was drawn, because a press in this frame takes the keyboard from it, and
            // puts the cursor where the mouse is.
            let mut state =
                egui::text_edit::TextEditState::load(ui.ctx(), typing).unwrap_or_default();
            let [start, end] = [start, text.chars().count()].map(egui::text::CCursor::new);
            let range = egui::text::CCursorRange::two(start, end);
            state.cursor.set_char_range(Some(range));
            state.store(ui.ctx(), typing);
            ui.memory_mut(|memory| memory.request_focus(typing));
        }
        ui.memory_mut(|memory| memory.set_focus_lock_filter(typing, arrows));
        if field.has_focus() || starts {
            ui.data_mut(|data| data.insert_temp(typing, text));
        } else {
            let gives_up = ui.input(|input| input.key_pressed(egui::Key::Escape));
            if field.lost_focus() && !gives_up {
                let number = text.trim().trim_end_matches(unit.trim()).trim();
                // Germans type a comma.
                let number = number.replace(',', ".").replace('\u{2212}', "-");
                let changed = number != short_number(f64::from(before));
                if let (Ok(number), true) = (number.parse::<f32>(), changed)
                    && number.is_finite()
                {
                    *value = number.clamp(*scale.limits.start(), *scale.limits.end());
                }
            }
            ui.data_mut(|data| data.remove::<String>(typing));
        }
    } else {
        let place = scale.place(*value);
        // It glides there, but never stays behind the mouse.
        let time = if held { 0.0 } else { 0.12 };
        let place = ui
            .ctx()
            .animate_value_with_time(id.with("place"), place, time);
        let zero = match *scale.limits.start() < 0.0 && *scale.limits.end() > 0.0 {
            true if scale.room != Room::Loud => scale.place(0.0),
            _ => 0.0,
        };
        let inner = rect.shrink(1.0);
        let [from, to] = [zero.min(place), zero.max(place)]
            .map(|place| inner.left() + place.clamp(0.0, 1.0) * inner.width());
        let color = match held {
            true => BAR_HELD,
            false => BAR_FILL.lerp_to_gamma(BAR_LIT, lit),
        };
        let filled = Rect::from_x_y_ranges(from..=to, inner.y_range());
        if filled.width() > 0.5 {
            ui.painter().rect_filled(filled, 2.0, color);
        }
        let shown = words(*value);
        let place = rect.shrink2(vec2(7.0, 0.0));
        text_in(ui, place, Align::Max, &shown, font(NORMAL), BRIGHT);
        show_focus(ui, &response);
    }
    if response.hovered() {
        response = response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    }
    if *value != before {
        response.mark_changed();
    }
    let (now, enabled) = (f64::from(*value), ui.is_enabled());
    response.widget_info(|| egui::WidgetInfo::slider(enabled, now, ""));
    response
}

pub fn number(
    ui: &mut Ui,
    name: &str,
    value: &mut f32,
    usual: f32,
    limits: std::ops::RangeInclusive<f32>,
    fine: bool,
) {
    wide_number(ui, name, 70.0, value, usual, limits, fine);
}

/// The same, with this much room for the name.
pub fn wide_number(
    ui: &mut Ui,
    name: &str,
    width: f32,
    value: &mut f32,
    usual: f32,
    limits: std::ops::RangeInclusive<f32>,
    fine: bool,
) {
    let reset = wide_property(ui, name, width, *value != usual, |ui| {
        value_bar(ui, value, limits, fine, "", Some(usual)).on_hover_text(BAR_HINT);
    });
    if reset {
        *value = usual;
    }
}

/// A named check box, with an arrow that puts it back.
pub fn flag(ui: &mut Ui, name: &str, on: &mut bool, usual: bool) {
    wide_flag(ui, name, 70.0, on, usual);
}

/// The same, with this much room for the name.
pub fn wide_flag(ui: &mut Ui, name: &str, width: f32, on: &mut bool, usual: bool) {
    let reset = wide_property(ui, name, width, *on != usual, |ui| {
        check(ui, on, "");
    });
    if reset {
        *on = usual;
    }
}

pub fn color(ui: &mut Ui, name: &str, value: &mut [f32; 3], usual: [f32; 3]) {
    wide_color(ui, name, 70.0, value, usual);
}

/// The same, with this much room for the name.
pub fn wide_color(ui: &mut Ui, name: &str, width: f32, value: &mut [f32; 3], usual: [f32; 3]) {
    let reset = wide_property(ui, name, width, *value != usual, |ui| {
        ui.spacing_mut().interact_size = vec2(ui.available_width(), 20.0);
        // Opening the picker already rounds a color a little, which must not count as a change.
        let mut shown = *value;
        let differs = |shown: [f32; 3]| (0..3).any(|i| (shown[i] - value[i]).abs() > 1e-5);
        if ui.color_edit_button_rgb(&mut shown).changed() && differs(shown) {
            *value = shown;
        }
    });
    if reset {
        *value = usual;
    }
}

/// The square of a check box. Its tick fades in and out.
pub fn paint_check(ui: &Ui, id: egui::Id, square: Rect, on: bool, enabled: bool, hovered: bool) {
    let edge = match (enabled, hovered) {
        (false, _) => LINE,
        (true, true) => SOFT,
        (true, false) => Color32::from_rgb(107, 112, 118),
    };
    let shown = ui.ctx().animate_bool_with_time(id.with("on"), on, 0.12);
    let ticked = if enabled { ACCENT } else { EDGE };
    let line = Stroke::new(1.0, edge.lerp_to_gamma(ticked, shown));
    let fill = FIELD.lerp_to_gamma(ticked, shown);
    ui.painter()
        .rect(square, 3.0, fill, line, StrokeKind::Inside);
    if shown > 0.0 {
        let color = Color32::WHITE.gamma_multiply(shown);
        icons::TICK.paint(ui.painter(), square.shrink(2.0), color);
    }
}

pub fn check(ui: &mut Ui, on: &mut bool, text: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(text.into(), font(NORMAL), TEXT);
    let width = 15.0
        + if text.is_empty() {
            0.0
        } else {
            8.0 + galley.size().x
        };
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let square = Rect::from_center_size(rect.left_center() + vec2(7.5, 0.0), Vec2::splat(15.0));
    let enabled = ui.is_enabled();
    paint_check(ui, response.id, square, *on, enabled, response.hovered());
    let place = pos2(
        square.right() + 8.0,
        rect.center().y - galley.size().y / 2.0,
    );
    ui.painter().galley(place, galley, TEXT);
    show_focus(ui, &response);
    response
}

/// The logo of the engine, as in assets/logo.svg.
pub fn logo(ui: &Ui, rect: Rect) {
    let scale = rect.width() / 512.0;
    let painter = ui.painter();
    painter.rect_filled(rect, 104.0 * scale, Color32::from_rgb(21, 22, 26));
    let [main, light, dark] =
        [(255, 122, 0), (255, 160, 51), (217, 83, 0)].map(|(r, g, b)| Color32::from_rgb(r, g, b));
    for (points, color) in [
        ([(92, 108), (168, 184), (168, 404), (92, 404)], main),
        ([(168, 184), (256, 272), (256, 380), (168, 292)], light),
        ([(344, 184), (256, 272), (256, 380), (344, 292)], dark),
        ([(420, 108), (344, 184), (344, 404), (420, 404)], main),
    ] {
        let place = |(x, y): (i16, i16)| rect.min + vec2(x.into(), y.into()) * scale;
        let points: Vec<Pos2> = points.into_iter().map(place).collect();
        painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
    }
}
