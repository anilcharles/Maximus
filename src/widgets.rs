//! The colors, fonts and controls that the editor is made of.

use std::sync::Arc;

use egui::{
    Align, Align2, Color32, CornerRadius, DragValue, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Layout, Margin, Pos2, Rect, Response, RichText, ScrollArea, Sense, Slider, Stroke,
    StrokeKind, TextEdit, TextStyle, TextWrapMode, Ui, UiBuilder, Vec2, WidgetText,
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
        style.spacing.slider_rail_height = 3.0;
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
    let galley = ui.painter().layout_no_wrap(text.into(), font(NORMAL), TEXT);
    let (rect, response) =
        ui.allocate_exact_size(vec2(galley.size().x + 32.0, 24.0), Sense::click());
    let edge = if response.hovered() { EDGE } else { LINE };
    ui.painter()
        .rect(rect, 3.0, BAR, Stroke::new(1.0, edge), StrokeKind::Inside);
    let place = pos2(rect.left() + 9.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(place, galley, TEXT);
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
    });
    clicked
}

/// A line in a list.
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

/// An entry of a menu. Returns true if it was chosen.
pub fn menu_item(ui: &mut Ui, name: &str, keys: &str, chosen: bool, enabled: bool) -> bool {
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

/// A part of the inspector that can be folded. It slides open and closed.
pub fn section(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui)) {
    section_named(ui, name, name, content);
}

/// The same for a name that can change. It stays folded by its `id`.
pub fn section_named(ui: &mut Ui, id: &str, name: &str, content: impl FnOnce(&mut Ui)) {
    let id = ui.scope_id().with(("folded", id));
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, true);
    let size = vec2(ui.available_width(), 24.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = if response.hovered() {
        Color32::from_rgb(54, 58, 62)
    } else {
        BAR
    };
    ui.painter().rect_filled(rect, 0.0, fill);
    let square = Rect::from_center_size(rect.left_center() + vec2(14.0, 0.0), Vec2::splat(11.0));
    let icon = if state.is_open() {
        icons::DOWN
    } else {
        icons::FOLD
    };
    icon.paint(ui.painter(), square, BRIGHT);
    let place = rect.with_min_x(rect.left() + 25.0);
    text_in(ui, place, Align::Min, name, bold(NORMAL), BRIGHT);
    show_focus(ui, &response);
    if response.clicked() {
        state.toggle(ui);
    }
    // What is under it moves along with it, instead of jumping.
    state.show_body_unindented(ui, |ui| {
        Frame::new()
            .inner_margin(Margin {
                left: 25,
                right: 6,
                top: 5,
                bottom: 7,
            })
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                content(ui);
            });
    });
    ui.add_space(1.0);
}

/// A value with its name in front, and an arrow behind it that puts back its usual value.
/// Returns true if that was clicked.
pub fn property(ui: &mut Ui, name: &str, changed: bool, content: impl FnOnce(&mut Ui)) -> bool {
    wide_property(ui, name, 70.0, changed, content)
}

/// The same, with this much room for the name.
pub fn wide_property(
    ui: &mut Ui,
    name: &str,
    width: f32,
    changed: bool,
    content: impl FnOnce(&mut Ui),
) -> bool {
    let size = vec2(ui.available_width(), 22.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let label = rect.with_max_x(rect.left() + width);
    text_in(ui, label, Align::Min, name, font(NORMAL), TEXT);
    let place = Rect::from_x_y_ranges(label.right() + 2.0..=rect.right() - 20.0, rect.y_range());
    inside(ui, place, |ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.horizontal_centered(content);
    });
    if !changed {
        return false;
    }
    let arrow = Rect::from_center_size(rect.right_center() - vec2(8.0, 0.0), vec2(16.0, 20.0));
    let id = ui.scope_id().with(("reset", name));
    let response = ui.interact(arrow, id, Sense::click());
    let color = if response.hovered() { FOCUS } else { SOFT };
    let square = Rect::from_center_size(arrow.center(), Vec2::splat(12.0));
    icons::BACK.paint(ui.painter(), square, color);
    show_focus(ui, &response);
    response.on_hover_text("Back to the usual value").clicked()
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

/// A slider, and a field for the exact number. Small values get more room if `fine` is true.
pub fn slider(
    ui: &mut Ui,
    value: &mut f32,
    limits: std::ops::RangeInclusive<f32>,
    fine: bool,
    unit: &str,
) -> Response {
    let width = ui.available_width() - 60.0;
    ui.spacing_mut().slider_width = width.max(20.0);
    let gray = Color32::from_rgb(90, 94, 99);
    let widgets = &mut ui.visuals_mut().widgets;
    for (widget, color) in [
        (&mut widgets.inactive, Color32::from_rgb(195, 198, 202)),
        (&mut widgets.hovered, FOCUS),
        (&mut widgets.active, FOCUS),
    ] {
        // The line, and the handle, which is all edge.
        widget.bg_fill = gray;
        widget.fg_stroke = Stroke::new(5.0, color);
    }
    // Only showing a value never changes it, even one outside the limits.
    let rail = Slider::new(value, limits.clone())
        .clamping(egui::SliderClamping::Edits)
        .show_value(false)
        .logarithmic(fine)
        .smallest_positive(0.001)
        .handle_shape(egui::style::HandleShape::Rect { aspect_ratio: 0.5 });
    let response = ui.add(rail);
    ui.add_space(5.0);
    let span = limits.end() - limits.start();
    let field = DragValue::new(value)
        .speed(span / 400.0)
        .range(limits)
        // Only showing a number must not change it.
        .clamp_existing_to_range(false)
        .custom_formatter(|number, _| short_number(number))
        .suffix(unit);
    response | number_field(ui, None, 52.0, field)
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
        slider(ui, value, limits, fine, "");
    });
    if reset {
        *value = usual;
    }
}

/// A named check box, with an arrow that puts it back.
pub fn flag(ui: &mut Ui, name: &str, on: &mut bool, usual: bool) {
    let reset = property(ui, name, *on != usual, |ui| {
        check(ui, on, "");
    });
    if reset {
        *on = usual;
    }
}

pub fn color(ui: &mut Ui, name: &str, value: &mut [f32; 3], usual: [f32; 3]) {
    let reset = property(ui, name, *value != usual, |ui| {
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
    let (fill, edge) = match (*on, response.hovered()) {
        (true, _) => (ACCENT, ACCENT),
        (false, true) => (FIELD, SOFT),
        (false, false) => (FIELD, Color32::from_rgb(107, 112, 118)),
    };
    ui.painter().rect(
        square,
        3.0,
        fill,
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    if *on {
        icons::TICK.paint(ui.painter(), square.shrink(2.0), Color32::WHITE);
    }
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
