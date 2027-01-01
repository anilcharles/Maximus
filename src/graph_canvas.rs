//! What every panel with nodes and wires needs, whatever its nodes are: where it looks, and how the
//! background, wires and comments are drawn.

use egui::{
    Align2, Area, Color32, CornerRadius, Event, FontId, Frame, Id, Key, MouseWheelUnit, Order,
    Painter, PointerButton, Pos2, Rect, Response, Stroke, StrokeKind, TextEdit, Ui, Vec2, pos2,
    vec2,
};

use crate::{icons, widgets::*};

/// Nodes land on a grid with this many points between its lines.
pub const STEP: f32 = 8.0;
pub const NODE: Color32 = Color32::from_rgb(45, 48, 51);
pub const NODE_EDGE: Color32 = Color32::from_rgb(12, 13, 14);
/// Also seen through the pins without a wire.
pub const BACKGROUND: Color32 = Color32::from_rgb(27, 29, 31);

/// The part of a graph that is seen: where its origin is in the panel, and how large it is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct View {
    pub offset: Vec2,
    pub zoom: f32,
}

impl View {
    /// Shows a part of the graph in the middle, not smaller than `least` nor larger than usual.
    pub fn around(part: Rect, rect: Rect, least: f32) -> Self {
        let room = rect.shrink(24.0).size().max(Vec2::splat(1.0));
        let zoom = (room / part.size().max(Vec2::splat(1.0))).min_elem();
        let zoom = zoom.clamp(least, 1.0);
        let mut offset = rect.size() / 2.0 - part.center().to_vec2() * zoom;
        // What all wires lead to is on the right, and matters most if not all of it fits.
        if part.width() * zoom > room.x {
            offset.x = rect.width() - 24.0 - part.right() * zoom;
        }
        Self { offset, zoom }
    }

    pub fn to_window(self, rect: Rect, place: Pos2) -> Pos2 {
        rect.min + self.offset + place.to_vec2() * self.zoom
    }

    pub fn to_graph(self, rect: Rect, point: Pos2) -> Pos2 {
        ((point - rect.min - self.offset) / self.zoom).to_pos2()
    }

    /// Changes how large the graph is, while this point of the window stays where it is.
    pub fn zoom_to(&mut self, zoom: f32, rect: Rect, point: Pos2) {
        let around = point - rect.min;
        let zoom = zoom.clamp(0.25, 2.0);
        self.offset = around - (around - self.offset) * zoom / self.zoom;
        self.zoom = zoom;
    }

    /// Follows the mouse wheel, trackpad and drags that move the graph. The main button only does
    /// that with the space bar, and not if `is_held` says that it holds something already.
    pub fn follow(&mut self, ui: &Ui, response: &egui::Response, rect: Rect, is_held: bool) {
        let (moved, space) = ui.input(|input| (input.pointer.delta(), input.key_down(Key::Space)));
        let is_moving = response.dragged_by(PointerButton::Secondary)
            || response.dragged_by(PointerButton::Middle)
            || response.dragged_by(PointerButton::Primary) && space && !is_held;
        if is_moving {
            self.offset += moved;
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if !response.contains_pointer() {
            return;
        }
        let pointer = response.hover_pos().unwrap_or(rect.center());
        ui.input(|input| {
            for event in &input.events {
                let factor = match event {
                    Event::Zoom(factor) => *factor,
                    Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                        ..
                    } => match unit {
                        MouseWheelUnit::Point if modifiers.command || modifiers.ctrl => {
                            (delta.y * 0.01).exp()
                        }
                        // Two fingers on a trackpad. Only a mouse wheel moves in whole lines.
                        MouseWheelUnit::Point => {
                            self.offset += *delta;
                            continue;
                        }
                        _ => (delta.y * 0.12).exp(),
                    },
                    _ => continue,
                };
                self.zoom_to(self.zoom * factor, rect, pointer);
            }
        });
    }
}

pub fn snapped(value: f32) -> f32 {
    (value / STEP).round() * STEP
}

/// Selects a node. With `adds`, the others stay, and one that is selected already is not any more.
pub fn select(nodes: &mut Vec<u32>, id: u32, adds: bool) {
    if !adds {
        *nodes = vec![id];
    } else if let Some(known) = nodes.iter().position(|known| *known == id) {
        nodes.remove(known);
    } else {
        nodes.push(id);
    }
}

/// A line between two pins, as points that are close enough to look round.
pub fn curve(from: Pos2, to: Pos2) -> Vec<Pos2> {
    const POINTS: usize = 28;
    let reach = ((to.x - from.x).abs() * 0.5).clamp(24.0, 160.0);
    let (a, b) = (from + vec2(reach, 0.0), to - vec2(reach, 0.0));
    let point = |index: usize| {
        let t = index as f32 / (POINTS - 1) as f32;
        let u = 1.0 - t;
        let sum = from.to_vec2() * u * u * u
            + a.to_vec2() * 3.0 * u * u * t
            + b.to_vec2() * 3.0 * u * t * t
            + to.to_vec2() * t * t * t;
        sum.to_pos2()
    };
    (0..POINTS).map(point).collect()
}

/// How far a point is from a line.
pub fn distance(point: Pos2, line: &[Pos2]) -> f32 {
    let pieces = line.windows(2).map(|ends| {
        let along = ends[1] - ends[0];
        let part = (point - ends[0]).dot(along) / along.length_sq().max(1e-6);
        point.distance(ends[0] + along * part.clamp(0.0, 1.0))
    });
    pieces.fold(f32::INFINITY, f32::min)
}

/// The background, with small crosses to see how far it moved.
pub fn paint_grid(painter: &Painter, rect: Rect, view: View) {
    painter.rect_filled(rect, 0.0, BACKGROUND);
    let origin = rect.min + view.offset;
    let mut step = 128.0 * view.zoom;
    while step < 60.0 {
        step *= 2.0;
    }
    let line = Stroke::new(1.0, Color32::from_rgb(61, 64, 68));
    let first = |start: f32, origin: f32| start + (origin - start).rem_euclid(step);
    let mut y = first(rect.top(), origin.y);
    while y < rect.bottom() {
        let mut x = first(rect.left(), origin.x);
        while x < rect.right() {
            let at = pos2(x.round() + 0.5, y.round() + 0.5);
            painter.hline(at.x - 3.0..=at.x + 3.0, at.y, line);
            painter.vline(at.x, at.y - 3.0..=at.y + 3.0, line);
            x += step;
        }
        y += step;
    }
}

/// A wire with a dark edge, so that wires that cross stay apart.
pub fn paint_wire(painter: &Painter, line: Vec<Pos2>, width: f32, color: Color32) {
    let edge = Stroke::new(width + 2.4, NODE_EDGE);
    painter.add(egui::Shape::line(line.clone(), edge));
    painter.add(egui::Shape::line(line, Stroke::new(width, color)));
}

/// Letters in steps, or every zoom would need new ones.
pub fn letters(size: f32, zoom: f32) -> f32 {
    ((size * zoom * 2.0).round() / 2.0).max(1.0)
}

/// Round above, and straight where the rest of a node begins.
fn only_top(round: u8) -> CornerRadius {
    CornerRadius {
        nw: round,
        ne: round,
        sw: 0,
        se: 0,
    }
}

/// A node without anything on it: its shadow, and its head in the color of its group.
pub fn paint_body(
    painter: &Painter,
    [area, head]: [Rect; 2],
    round: u8,
    color: Color32,
    zoom: f32,
) {
    let shadow = area.translate(vec2(0.0, 3.0 * zoom)).expand(1.0);
    painter.rect_filled(shadow, round, Color32::from_black_alpha(110));
    painter.rect_filled(area, round, NODE);
    painter.rect_filled(head, only_top(round), color);
}

/// A kind of node in a list, with the color of its group.
pub fn group_row(ui: &mut Ui, name: &str, right: &str, marked: bool, color: Color32) -> Response {
    let row = Row {
        // Room for the color.
        icon: Some(icons::EMPTY),
        text: name,
        right,
        selected: marked,
        dim: false,
        indent: 0.0,
    };
    let response = row.show(ui, 22.0, 10.0);
    let middle = response.rect.left_center() + vec2(18.0, 0.0);
    let dot = Rect::from_center_size(middle, Vec2::splat(8.0));
    ui.painter().rect_filled(dot, 2.0, color);
    response
}

/// What becomes of an open menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuEnd {
    Stays,
    /// Something was chosen, or a click somewhere else closed it. What was typed counts.
    Done,
    /// Escape closed it.
    GivenUp,
}

/// Shows a menu in the graph. `content` returns true once something was chosen. `is_bare` is for a field
/// without a frame, and `is_new` for the first time, when the click that opened it still counts.
pub fn show_menu(
    ui: &Ui,
    id: &str,
    place: Pos2,
    [is_bare, is_new]: [bool; 2],
    content: impl FnOnce(&mut Ui) -> bool,
) -> MenuEnd {
    let area = Area::new(Id::unique(id))
        .kind(egui::UiKind::Menu)
        .order(Order::Foreground)
        .fixed_pos(place)
        .constrain(true)
        .show(ui.ctx(), |ui| {
            let frame = match is_bare {
                true => Frame::NONE,
                false => Frame::menu(ui.style()),
            };
            frame.show(ui, content).inner
        });
    let (gives_up, is_outside) = ui.input(|input| {
        let at = input.pointer.interact_pos();
        let is_inside = at.is_some_and(|at| area.response.rect.contains(at));
        (
            input.key_pressed(Key::Escape),
            input.pointer.any_pressed() && !is_inside,
        )
    });
    let is_left = (gives_up || is_outside) && !is_new;
    match area.inner || area.response.should_close() || is_left {
        true if gives_up => MenuEnd::GivenUp,
        true => MenuEnd::Done,
        false => MenuEnd::Stays,
    }
}

/// A field over a node to type something. When it is new, all of its text is selected.
pub fn typing_field(
    ui: &mut Ui,
    size: Vec2,
    text: &mut String,
    letters: FontId,
    align: Align2,
    is_new: bool,
) -> Response {
    let field = TextEdit::singleline(text)
        .margin(egui::Margin::symmetric(5, 0))
        .font(letters)
        .text_color(BRIGHT)
        .align(align);
    let field = ui.add_sized(size, field);
    if is_new {
        let end = egui::text::CCursor::new(text.chars().count());
        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), end);
        let mut state =
            egui::text_edit::TextEditState::load(ui.ctx(), field.id).unwrap_or_default();
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), field.id);
        field.request_focus();
    }
    field
}

/// The number that was typed, if it is one and another than `known`.
pub fn typed_number(text: &str, known: f32) -> Option<f32> {
    // Germans type a comma.
    let text = text.trim().replace(',', ".").replace('\u{2212}', "-");
    let number = text.parse::<f32>().ok().filter(|number| number.is_finite());
    number.filter(|_| text != short_number(known.into()))
}

/// A frame around nodes with a title.
pub struct Comment<'a> {
    /// Where it is in the graph.
    pub place: Rect,
    pub title: &'a str,
    /// The size of the title's letters.
    pub letters: f32,
    pub color: Color32,
    pub selected: bool,
}

impl Comment<'_> {
    /// How high the bar with the title is.
    pub const HEAD: f32 = 24.0;

    /// Where the mouse takes hold of it to change its size, for its place in the graph.
    pub fn corner(place: Rect) -> Rect {
        Rect::from_min_size(place.max - Vec2::splat(16.0), Vec2::splat(18.0))
    }

    /// `rect` is the panel.
    pub fn paint(&self, painter: &Painter, rect: Rect, view: View) {
        let Self { place, color, .. } = *self;
        let [least, most] = [place.min, place.max].map(|at| view.to_window(rect, at));
        let area = Rect::from_min_max(least, most);
        painter.rect_filled(area, 4.0, color.gamma_multiply(0.22));
        let head = area.with_max_y(area.top() + Self::HEAD * view.zoom);
        painter.rect_filled(head, only_top(4), color);
        let edge = match self.selected {
            true => Stroke::new(2.0, FOCUS),
            false => Stroke::new(1.0, color),
        };
        painter.rect_stroke(area, 4.0, edge, StrokeKind::Inside);
        // The corner that changes its size.
        let corner = area.max - Vec2::splat(4.0);
        let side = 9.0 * view.zoom;
        let line = Stroke::new(2.0, color.gamma_multiply(1.4));
        painter.line_segment([corner, corner - vec2(side, 0.0)], line);
        painter.line_segment([corner, corner - vec2(0.0, side)], line);
        painter.with_clip_rect(head.intersect(rect)).text(
            head.left_center() + vec2(9.0 * view.zoom, 0.0),
            Align2::LEFT_CENTER,
            self.title,
            bold(letters(self.letters, view.zoom)),
            BRIGHT,
        );
    }
}

/// The box that is dragged around nodes to select them.
pub fn paint_box(painter: &Painter, start: Pos2, end: Pos2) {
    let area = Rect::from_two_pos(start, end);
    let fill = FOCUS.gamma_multiply(0.12);
    painter.rect(area, 0.0, fill, Stroke::new(1.0, FOCUS), StrokeKind::Inside);
}

/// What would happen with a wire that is let go at `end`, beside that but inside of the panel.
pub fn paint_hint(painter: &Painter, rect: Rect, end: Pos2, text: String, color: Color32) {
    let galley = painter.layout(text, font(NORMAL), color, 300.0);
    let size = galley.size() + vec2(16.0, 8.0);
    let place = end + vec2(16.0, 18.0);
    let place = place.min(rect.max - size - Vec2::splat(4.0));
    let place = place.max(rect.min + Vec2::splat(4.0));
    let area = Rect::from_min_size(place, size);
    painter.rect(area, 4.0, MENU, Stroke::new(1.0, EDGE), StrokeKind::Inside);
    painter.galley(place + vec2(8.0, 4.0), galley, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_keeps_the_point_under_the_mouse() {
        let rect = Rect::from_min_size(pos2(40.0, 30.0), vec2(800.0, 600.0));
        let part = Rect::from_min_size(pos2(-500.0, 20.0), vec2(300.0, 200.0));
        let mut view = View::around(part, rect, 0.25);
        assert_eq!(view.zoom, 1.0);
        assert!(view.to_window(rect, part.center()).distance(rect.center()) < 1e-3);
        let point = pos2(200.0, 100.0);
        let before = view.to_graph(rect, point);
        view.zoom_to(0.5, rect, point);
        assert!(view.to_graph(rect, point).distance(before) < 1e-3);
        view.zoom_to(99.0, rect, point);
        assert_eq!(view.zoom, 2.0);
        // Too wide for the panel, its right end is seen.
        let wide = part.with_max_x(5000.0);
        let end = View::around(wide, rect, 0.6).to_window(rect, wide.max);
        assert!((end.x - (rect.right() - 24.0)).abs() < 1e-2);
    }

    #[test]
    fn a_typed_number_is_read_as_people_write_it() {
        assert_eq!(typed_number(" 1,5 ", 2.0), Some(1.5));
        assert_eq!(typed_number("\u{2212}3", 2.0), Some(-3.0));
        for same_or_none in ["2", "", "two", "inf"] {
            assert_eq!(typed_number(same_or_none, 2.0), None, "{same_or_none}");
        }
    }

    #[test]
    fn selecting_again_with_others_lets_go() {
        let mut nodes = vec![1];
        select(&mut nodes, 2, true);
        assert_eq!(nodes, [1, 2]);
        select(&mut nodes, 1, true);
        assert_eq!(nodes, [2]);
        select(&mut nodes, 7, false);
        assert_eq!(nodes, [7]);
    }
}
