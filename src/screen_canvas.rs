//! The picture of a screen in the editor: its parts are selected, moved and made larger in it, and its
//! buttons can be tried.

use egui::{
    Align2, Color32, CursorIcon, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};

use crate::{
    editor::Editor,
    editor_ui::count,
    material_editor::Asset,
    screen_play::{Buttons, paint_screen},
    screen_ui::{ScreenAct, room_of, sample},
    screens::{Act, Extent, Kind, Order, Part, ScreenAsset, Side, next_button},
    sound_ui::dashed,
    widgets::*,
    window_target::VIEWPORT,
};

/// The windows that a screen can be seen in.
pub const SHAPES: [(&str, Vec2); 6] = [
    ("16:9", vec2(1920.0, 1080.0)),
    ("16:10, MacBook", vec2(1728.0, 1080.0)),
    ("21:9, very wide", vec2(2520.0, 1080.0)),
    ("4:3, iPad", vec2(1440.0, 1080.0)),
    ("Square", vec2(1080.0, 1080.0)),
    ("Upright", vec2(1080.0, 1920.0)),
];
/// How near something snaps, in points of the window.
const SNAP: f32 = 6.0;
const HANDLE: f32 = 7.0;
/// What is around the picture when all of it is seen.
const MARGIN: Vec2 = vec2(28.0, 34.0);

/// How large the picture is drawn, and where its middle is from the middle of the panel.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct View {
    pub zoom: f32,
    pub middle: Vec2,
}

/// A part that is being dragged.
#[derive(Clone, PartialEq, Debug)]
pub struct Held {
    part: u32,
    /// As it was. All of the way is added to it.
    before: Part,
    /// Where it was drawn, and how large, in the lengths of the screen.
    rect: Rect,
    from: Pos2,
    /// Which edges are dragged: -1 for the left or top one, 1 for the other, and both 0 to move it.
    edges: [i8; 2],
    /// The lines that it has snapped to, as an axis and a place.
    lines: Vec<(usize, f32)>,
}

/// Where a part may snap to: the edges and the middles of its neighbors and of what is around it.
fn targets(screen: &ScreenAsset, placed: &[(u32, Rect)], id: u32, room: Vec2) -> Vec<Rect> {
    let around = screen.around(id);
    let list = around.map_or(&screen.parts, |panel| &panel.parts);
    let rect_of = |id: u32| {
        placed
            .iter()
            .find(|(known, _)| *known == id)
            .map(|(_, rect)| *rect)
    };
    let others = list.iter().filter(|part| part.id != id);
    let mut all: Vec<Rect> = others.filter_map(|part| rect_of(part.id)).collect();
    all.push(match around {
        Some(panel) => rect_of(panel.id).unwrap_or(Rect::ZERO),
        None => Rect::from_min_size(Pos2::ZERO, room),
    });
    all
}

/// The shortest way that puts one of the `own` places on one of the others, and where that is.
fn snap(own: &[f32], targets: &[Rect], axis: usize, reach: f32) -> Option<(f32, f32)> {
    let places = targets
        .iter()
        .flat_map(|rect| [rect.min[axis], rect.center()[axis], rect.max[axis]]);
    let ways = places.flat_map(|place| own.iter().map(move |own| (place - own, place)));
    let near = ways.filter(|(way, _)| way.abs() <= reach);
    near.min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

/// Moves or resizes a part by this much. `is_free` is false in a column or a row, where its place is not its own.
pub fn dragged(held: &Held, mut way: Vec2, is_free: bool, symmetric: bool) -> Part {
    let mut part = held.before.clone();
    let place = &mut part.place;
    for axis in 0..2 {
        let edge = f32::from(held.edges[axis]);
        let anchor = place.anchor[axis];
        if held.edges == [0, 0] {
            if is_free && place.extent[axis] != Extent::Room {
                place.offset[axis] += match anchor {
                    Side::End => -way[axis],
                    _ => way[axis],
                };
            }
            continue;
        }
        if edge == 0.0 {
            continue;
        }
        let was = held.rect.size()[axis];
        let both = symmetric || is_free && anchor == Side::Middle && symmetric;
        let share = if both { 2.0 } else { 1.0 };
        let new = (was + edge * way[axis] * share).max(4.0);
        way[axis] = (new - was) / share * edge;
        place.size[axis] = new;
        if place.extent[axis] == Extent::Room && is_free {
            // From now on it has a place and a size of its own, and doesn't jump.
            place.extent[axis] = Extent::Fixed;
        }
        place.extent[axis] = Extent::Fixed;
        if is_free && !both {
            let grown = new - was;
            // The other edge stays where it is.
            place.offset[axis] += match (anchor, edge > 0.0) {
                (Side::Start, true) | (Side::End, false) => 0.0,
                (Side::Start, false) | (Side::End, true) => -grown,
                (Side::Middle, true) => grown / 2.0,
                (Side::Middle, false) => -grown / 2.0,
            };
        } else if is_free && anchor != Side::Middle {
            place.offset[axis] -= (new - was) / 2.0;
        }
    }
    place.offset = place.offset.map(f32::round);
    place.size = place.size.map(f32::round);
    part
}

/// Where a part goes in a column or a row if it is let go here, counted without itself.
fn place_in_list(parts: &[Part], placed: &[(u32, Rect)], id: u32, at: Pos2, axis: usize) -> usize {
    let others = parts.iter().filter(|part| part.id != id);
    let before = others.filter(|part| {
        let rect = placed.iter().find(|(known, _)| *known == part.id);
        rect.is_some_and(|(_, rect)| rect.center()[axis] < at[axis])
    });
    before.count()
}

fn handles(rect: Rect) -> impl Iterator<Item = ([i8; 2], Pos2)> {
    let all = (-1..=1).flat_map(|x| (-1..=1).map(move |y| [x, y]));
    all.filter(|edges| *edges != [0, 0]).map(move |[x, y]| {
        let half = rect.size() / 2.0;
        (
            [x, y],
            rect.center() + half * vec2(f32::from(x), f32::from(y)),
        )
    })
}

impl Editor {
    /// Where the picture is in the panel.
    fn screen_frame(&self, panel: Rect) -> (Rect, f32) {
        let room = room_of(self.screens.shape);
        let fits = ((panel.size() - 2.0 * MARGIN) / room).min_elem().max(0.02);
        let view = self.screens.view.unwrap_or(View {
            zoom: fits,
            middle: Vec2::ZERO,
        });
        let frame = Rect::from_center_size(panel.center() + view.middle, room * view.zoom);
        (frame, view.zoom)
    }

    /// How large it is drawn, for the toolbar. It was drawn last with this.
    pub fn screen_zoom(&self) -> f32 {
        self.screens.zoom
    }

    pub fn screen_canvas(
        &mut self,
        ui: &mut Ui,
        panel: Rect,
        screen: &mut ScreenAsset,
        editable: bool,
    ) {
        let response = ui.interact(
            panel,
            ui.scope_id().with("screen canvas"),
            Sense::click_and_drag(),
        );
        let painter = ui.painter_at(panel);
        painter.rect_filled(panel, 0.0, GAP);
        self.move_screen_view(ui, &response, panel);
        let (frame, zoom) = self.screen_frame(panel);
        self.screens.zoom = zoom;
        if self.screens.over_gray {
            painter.rect_filled(frame, 0.0, Color32::from_rgb(112, 118, 124));
        } else {
            // As much of the viewport as there is in a window of this shape.
            let seen = self.viewport.rect.size().max(Vec2::splat(1.0));
            let parts = frame.size() / seen;
            let uv = Rect::from_center_size(WHOLE.center(), parts / parts.max_elem());
            painter.image(VIEWPORT, frame, uv, Color32::WHITE);
        }
        // In the lengths of screens, and back.
        let into = |at: Pos2| ((at - frame.min) / zoom).to_pos2();
        let out = |rect: Rect| {
            Rect::from_min_size(frame.min + rect.min.to_vec2() * zoom, rect.size() * zoom)
        };
        if self.screens.tries {
            self.try_with_mouse(ui, &response, screen, into);
        } else {
            self.select_part_at(ui, &response, screen, into, editable);
            if editable {
                self.drag_part(ui, &response, screen, into, zoom);
            }
        }

        let tabs = &self.screens;
        let selected = tabs.part.filter(|_| !tabs.tries);
        let buttons = Buttons {
            chosen: match tabs.tries {
                true => tabs.tried,
                false => selected.filter(|_| tabs.look == 1),
            },
            pressed: match tabs.tries {
                true => tabs.tried.filter(|_| response.is_pointer_button_down_on()),
                false => selected.filter(|_| tabs.look == 2),
            },
            ..Buttons::default()
        };
        let values = tabs.values.clone();
        let values = |name: &str| {
            Some(
                values
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| sample(screen, name)),
            )
        };
        let images = |image: Option<u32>, name: &str| self.document.picture_file(image, name);
        let mut pictures = std::mem::take(&mut self.screens.pictures);
        let inside = ui.painter_at(frame.intersect(panel));
        let placed = paint_screen(
            &inside,
            screen,
            &images,
            &mut pictures,
            frame,
            &values,
            &buttons,
        );
        self.screens.pictures = pictures;
        let placed = placed.into_iter();
        let placed =
            placed.map(|(id, rect)| (id, Rect::from_min_size(into(rect.min), rect.size() / zoom)));
        self.screens.placed = placed.collect();

        let room = room_of(self.screens.shape);
        let size = format!("{}  {} x {}", screen.name, room.x, room.y);
        let above = frame.min - vec2(0.0, 7.0);
        painter.text(above, Align2::LEFT_BOTTOM, size, font(SMALL), SOFT);
        if !self.screens.tries {
            self.paint_part_marks(&painter, screen, &out, frame);
        }
        if let Some(image) = response.dnd_hover_payload::<Asset>()
            && let Asset::Image(image) = *image
            && editable
        {
            painter.rect_stroke(panel, 0.0, Stroke::new(2.0, FOCUS), StrokeKind::Inside);
            if response.dnd_release_payload::<Asset>().is_some()
                && let Some(at) = ui.ctx().pointer_latest_pos()
            {
                self.drop_image(screen, image, into(at));
            }
        }
        if !self.screens.tries {
            response.context_menu(|ui| self.screen_part_menu(ui, screen, editable));
        }
    }

    /// Zooms with the wheel, and moves with the middle button.
    fn move_screen_view(&mut self, ui: &Ui, response: &Response, panel: Rect) {
        let moved = match response.dragged_by(egui::PointerButton::Middle) {
            true => response.drag_delta(),
            false => Vec2::ZERO,
        };
        let pointer = response.hover_pos();
        let wheel = match pointer {
            Some(_) => {
                ui.input(|input| input.zoom_delta() * (input.smooth_scroll_delta().y * 0.003).exp())
            }
            None => 1.0,
        };
        if moved == Vec2::ZERO && (wheel - 1.0).abs() < 1e-4 {
            return;
        }
        let (frame, zoom) = self.screen_frame(panel);
        let new = (zoom * wheel).clamp(0.05, 8.0);
        // What is under the mouse stays there.
        let at = pointer.unwrap_or(panel.center());
        let middle = at + (frame.center() - at) * (new / zoom) - panel.center() + moved;
        self.screens.view = Some(View { zoom: new, middle });
    }

    /// The part in front at a place. What is clicked again is the panel around it.
    fn part_at(&self, at: Pos2) -> Option<u32> {
        let mut placed = self.screens.placed.iter().rev();
        placed
            .find(|(_, rect)| rect.contains(at))
            .map(|(id, _)| *id)
    }

    fn select_part_at(
        &mut self,
        ui: &Ui,
        response: &Response,
        screen: &ScreenAsset,
        into: impl Fn(Pos2) -> Pos2,
        editable: bool,
    ) {
        let clicked = response.clicked() || response.secondary_clicked();
        let Some(at) = response.interact_pointer_pos().filter(|_| clicked) else {
            return;
        };
        let under = self.part_at(into(at));
        let now = self.screens.part;
        // With Alt, a click goes one further out: to the panel around what is selected.
        let goes_out = ui.input(|input| input.modifiers.alt);
        let chosen = match now.filter(|_| goes_out) {
            Some(now) => screen.around(now).map(|panel| panel.id),
            None => under,
        };
        // The menu is for what is selected, if that is under the mouse too.
        let holds = |id: u32| {
            let rect = self.screens.placed.iter().find(|(known, _)| *known == id);
            rect.is_some_and(|(_, rect)| rect.contains(into(at)))
        };
        if response.secondary_clicked() && now.is_some_and(holds) {
            return;
        }
        self.screens.select(chosen);
        if response.double_clicked() && editable && chosen.is_some() {
            self.screens.rename = true;
        }
    }

    fn drag_part(
        &mut self,
        ui: &Ui,
        response: &Response,
        screen: &mut ScreenAsset,
        into: impl Fn(Pos2) -> Pos2,
        zoom: f32,
    ) {
        let drawn = self.screens.placed.clone();
        let rect_of = |id: u32| {
            drawn
                .iter()
                .find(|(known, _)| *known == id)
                .map(|(_, rect)| *rect)
        };
        let part = self.screens.part;
        let near = |at: Pos2| {
            let rect = rect_of(part?)?;
            let mut all = handles(rect);
            all.find(|(_, place)| (*place - at).abs().max_elem() * zoom <= HANDLE)
                .map(|(edges, _)| edges)
        };
        if let Some(at) = response.hover_pos().filter(|_| self.screens.held.is_none())
            && let Some(edges) = near(into(at))
        {
            ui.ctx().set_cursor_icon(match edges {
                [0, _] => CursorIcon::ResizeVertical,
                [_, 0] => CursorIcon::ResizeHorizontal,
                [x, y] if x == y => CursorIcon::ResizeNwSe,
                _ => CursorIcon::ResizeNeSw,
            });
        }
        let primary = egui::PointerButton::Primary;
        if response.drag_started_by(primary)
            && let Some(at) = ui.input(|input| input.pointer.press_origin())
        {
            let at = into(at);
            let edges = near(at);
            // What is selected is dragged from anywhere in it, also if something else is in front.
            let selected = self
                .screens
                .part
                .filter(|id| edges.is_some() || rect_of(*id).is_some_and(|rect| rect.contains(at)));
            let id = selected.or_else(|| self.part_at(at));
            self.screens.select(id);
            let known = id.and_then(|id| Some((screen.part(id)?.clone(), rect_of(id)?)));
            self.screens.held = known.map(|(before, rect)| Held {
                part: before.id,
                before,
                rect,
                from: at,
                edges: edges.unwrap_or([0, 0]),
                lines: Vec::new(),
            });
        }
        let Some(mut held) = self.screens.held.clone() else {
            return;
        };
        if !response.dragged_by(primary) {
            self.screens.held = None;
            return;
        }
        let Some(at) = response.interact_pointer_pos().map(into) else {
            return;
        };
        let around = screen.around(held.part).cloned();
        let order = around
            .as_ref()
            .map_or(Order::Free, |panel| match &panel.kind {
                Kind::Panel { order, .. } => *order,
                _ => Order::Free,
            });
        let is_free = order == Order::Free;
        if !is_free && held.edges == [0, 0] {
            let axis = usize::from(order == Order::Column);
            if let Some(panel) = &around {
                let place = place_in_list(&panel.parts, &self.screens.placed, held.part, at, axis);
                if let Some((from, was, part)) = screen.take(held.part) {
                    let place = if from == Some(panel.id) { place } else { was };
                    screen.put(part, from, place);
                }
            }
            return;
        }
        let mut way = at - held.from;
        let (command, alt, shift) = ui.input(|input| {
            let keys = input.modifiers;
            (keys.command || keys.ctrl, keys.alt, keys.shift)
        });
        if shift && held.edges == [0, 0] {
            // Only along one side.
            let least = usize::from(way.x.abs() > way.y.abs());
            way[least] = 0.0;
        }
        held.lines.clear();
        if self.screens.snaps != command {
            let room = room_of(self.screens.shape);
            let targets = targets(screen, &self.screens.placed, held.part, room);
            for axis in 0..2 {
                let rect = held.rect;
                let own = match (held.edges, held.edges[axis]) {
                    ([0, 0], _) => vec![rect.min[axis], rect.center()[axis], rect.max[axis]],
                    (_, -1) => vec![rect.min[axis]],
                    (_, 1) => vec![rect.max[axis]],
                    _ => continue,
                };
                let own: Vec<f32> = own.into_iter().map(|own| own + way[axis]).collect();
                if let Some((more, line)) = snap(&own, &targets, axis, SNAP / zoom) {
                    way[axis] += more;
                    held.lines.push((axis, line));
                }
            }
        }
        let new = dragged(&held, way, is_free, alt);
        if let Some(part) = screen.part_mut(held.part) {
            part.place = new.place;
        }
        self.screens.held = Some(held);
    }

    /// Around what is selected and its panel, and the lines that it snaps to.
    fn paint_part_marks(
        &self,
        painter: &Painter,
        screen: &ScreenAsset,
        out: &dyn Fn(Rect) -> Rect,
        frame: Rect,
    ) {
        let rect_of = |id: u32| {
            let placed = self.screens.placed.iter().find(|(known, _)| *known == id);
            placed.map(|(_, rect)| *rect)
        };
        for (axis, line) in self.screens.held.iter().flat_map(|held| &held.lines) {
            let at = out(Rect::from_min_size(pos2(*line, *line), Vec2::ZERO)).min;
            let stroke = Stroke::new(1.0, FOCUS);
            match axis {
                0 => painter.vline(at.x, frame.y_range(), stroke),
                _ => painter.hline(frame.x_range(), at.y, stroke),
            };
        }
        let Some(id) = self.screens.part else { return };
        if let Some(panel) = screen.around(id).and_then(|panel| rect_of(panel.id)) {
            dashed(painter, out(panel), FOCUS);
        }
        let Some(own) = rect_of(id) else { return };
        let rect = out(own);
        painter.rect_stroke(rect, 0.0, Stroke::new(1.5, OUTLINE), StrokeKind::Outside);
        for (_, at) in handles(rect) {
            let square = Rect::from_center_size(at, Vec2::splat(HANDLE));
            let line = Stroke::new(1.0, OUTLINE);
            painter.rect(square, 1.0, Color32::WHITE, line, StrokeKind::Inside);
        }
        if let Some(part) = screen.part(id) {
            let size = own.size().round();
            let text = format!("{}  {} x {}", part.name, size.x, size.y);
            let above = frame.right_top() - vec2(0.0, 7.0);
            painter.text(above, Align2::RIGHT_BOTTOM, text, font(SMALL), BRIGHT);
        }
    }

    /// An image on a picture takes its place, and elsewhere becomes a new part.
    fn drop_image(&mut self, screen: &mut ScreenAsset, image: u32, at: Pos2) {
        let under = self.part_at(at);
        if let Some(part) = under.and_then(|id| screen.part_mut(id))
            && let Kind::Picture { image: known, .. } = &mut part.kind
        {
            *known = Some(image);
            self.screens.select(under);
            return;
        }
        let mut part = Part::new(2);
        if let Kind::Picture { image: own, .. } = &mut part.kind {
            *own = Some(image);
        }
        let name = self.document.image(image).map(|image| image.name.clone());
        part.name = name.unwrap_or(part.name);
        part.place.offset = (at.to_vec2() - Vec2::from(part.place.size) / 2.0)
            .round()
            .into();
        let id = screen.put(part, None, usize::MAX);
        self.screens.select(Some(id));
    }

    /// Moves the selected part a little, or to another place in its column or row.
    pub fn nudge_part(&mut self, way: Vec2) {
        let Some(id) = self.screens.part else { return };
        self.edit_screen(|screen| {
            let around = screen.around(id);
            let order = around.map_or(Order::Free, |panel| match &panel.kind {
                Kind::Panel { order, .. } => *order,
                _ => Order::Free,
            });
            let along = match order {
                Order::Free => 0.0,
                Order::Column => way.y,
                Order::Row => way.x,
            };
            if order != Order::Free {
                if along != 0.0 {
                    crate::screen_ui::step_part(screen, id, if along > 0.0 { 1 } else { -1 });
                }
                return;
            }
            if let Some(part) = screen.part_mut(id) {
                for axis in 0..2 {
                    part.place.offset[axis] += match part.place.anchor[axis] {
                        Side::End if part.place.extent[axis] != Extent::Room => -way[axis],
                        _ => way[axis],
                    };
                }
            }
        });
    }

    fn tried_buttons(&self) -> Vec<(u32, Rect)> {
        let shown = self.screens.shown.and_then(|id| self.document.screen(id));
        let Some(screen) = shown else {
            return Vec::new();
        };
        let placed = self.screens.placed.iter();
        let is_button = |id: u32| screen.part(id).is_some_and(Part::is_control);
        placed.filter(|(id, _)| is_button(*id)).copied().collect()
    }

    fn try_with_mouse(
        &mut self,
        ui: &Ui,
        response: &Response,
        screen: &ScreenAsset,
        into: impl Fn(Pos2) -> Pos2,
    ) {
        let buttons = self.tried_buttons();
        if self.screens.tried.is_none() {
            self.screens.tried = buttons.first().map(|(id, _)| *id);
        }
        let Some(at) = response.hover_pos().or(response.interact_pointer_pos()) else {
            return;
        };
        let at = into(at);
        let under = buttons.iter().rev().find(|(_, rect)| rect.contains(at));
        let has_moved = ui.input(|input| input.pointer.delta() != Vec2::ZERO);
        if let Some((id, _)) = under {
            if has_moved || response.clicked() {
                self.screens.tried = Some(*id);
            }
            if response.clicked() {
                self.try_button(screen, *id);
            }
        }
        let held = response.is_pointer_button_down_on();
        let tried = self.screens.tried;
        let tried = buttons.iter().find(|(id, _)| Some(*id) == tried);
        if let Some((id, rect)) = tried.filter(|_| held)
            && let Some(part) = screen.part(*id)
            && let Kind::Slider(slider) = &part.kind
        {
            let value = slider.at((at.x - rect.left()) / rect.width().max(1.0));
            self.screens.values.insert(slider.value.clone(), value);
        }
    }

    /// A remembered value as it is tried with.
    fn tried_value(&self, screen: &ScreenAsset, name: &str) -> Option<String> {
        let known = self.screens.values.get(name).cloned();
        Some(known.unwrap_or_else(|| sample(screen, name)))
    }

    pub fn move_tried(&mut self, way: Vec2) {
        let shown = self.screens.shown.and_then(|id| self.document.screen(id));
        let part = shown.and_then(|screen| Some((screen, screen.part(self.screens.tried?)?)));
        if way.x != 0.0
            && let Some((screen, part)) = part
            && let Kind::Slider(slider) = &part.kind
        {
            let value = slider.stepped(way.x, &|name: &str| self.tried_value(screen, name));
            let name = slider.value.clone();
            self.screens.values.insert(name, value);
            return;
        }
        let buttons = self.tried_buttons();
        let tried = self.screens.tried;
        self.screens.tried = next_button(&buttons, tried, way).or(tried);
    }

    pub fn press_tried(&mut self) {
        let shown = self
            .screens
            .shown
            .and_then(|id| self.document.screen(id))
            .cloned();
        if let (Some(screen), Some(id)) = (shown, self.screens.tried) {
            self.try_button(&screen, id);
        }
    }

    /// Says what the button would do, and does what can be done without the game.
    fn try_button(&mut self, screen: &ScreenAsset, id: u32) {
        let Some(part) = screen.part(id) else { return };
        let button = match &part.kind {
            Kind::Button(button) => button,
            Kind::Switch(own) => {
                let is_on = own.is_on(&|name: &str| self.tried_value(screen, name));
                let value = u8::from(!is_on).to_string();
                self.screens.values.insert(own.value.clone(), value);
                return;
            }
            _ => return,
        };
        let name = &part.name;
        let scene = |scene: &Option<u64>| {
            let places = 0..self.scenes.count();
            let mut places = places.filter(|place| Some(self.scene_number(*place)) == *scene);
            let known = places.next().map(|place| self.scene_called(place));
            known.unwrap_or_else(|| "the next scene".into())
        };
        let text = match &button.act {
            Act::Nothing => format!("{name} only tells the scripts"),
            Act::Back => format!("{name} closes this screen"),
            Act::OpenScreen(id) => {
                let id = *id;
                self.screen_act(ScreenAct::Open(id));
                return;
            }
            Act::NewGame(to) => format!("{name} starts a new game in {}", scene(to)),
            Act::GoToScene(to) => format!("{name} goes to {}", scene(to)),
            Act::Continue => {
                let saves = self.saves().get().games().len();
                format!(
                    "{name} goes on with the last of {}",
                    count(saves, "saved game")
                )
            }
            Act::SavedGames => format!("{name} shows all saved games"),
            Act::Settings => format!("{name} opens the settings of the exported game"),
            Act::Quit => format!("{name} ends the game"),
        };
        self.screens.say(text, false);
    }
}
