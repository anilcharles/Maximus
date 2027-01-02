//! Measuring how far two points of a scene are from each other.

use egui::{Align2, Color32, Painter, Pos2, Response, Stroke, Ui, vec2};
use glam::Vec3;

use crate::{
    document::Object,
    editor::{Editor, Tool},
    editor_ui::label_at,
    widgets::{GAP, OUTLINE},
};

/// How near the mouse has to be to a corner to take it, in points of the window.
const SNAP: f32 = 12.0;
/// Larger meshes have so many corners that there is one everywhere.
const MOST_CORNERS: usize = 2_000_000;

/// What is measured with `Tool::Measure`. It isn't saved.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Measured {
    pub from: Vec3,
    /// Nothing while the other point is still to be chosen.
    pub to: Option<Vec3>,
}

impl Measured {
    /// The whole way, the level part of it and how much higher the end is.
    fn parts(from: Vec3, to: Vec3) -> [f32; 3] {
        let way = to - from;
        [way.length(), way.x.hypot(way.z), way.y]
    }
}

/// Like `4.20 m`, or in millimeters for small things.
pub fn meters(length: f32) -> String {
    match length.abs() {
        ..0.1 => format!("{:.1} mm", length * 1000.0),
        ..1000.0 => format!("{length:.3} m"),
        _ => format!("{:.3} km", length / 1000.0),
    }
}

/// What is written next to the line.
pub fn in_words(from: Vec3, to: Vec3) -> String {
    let [all, level, up] = Measured::parts(from, to);
    // What is level or upright has only one length.
    if level < all * 1e-3 || up.abs() < all * 1e-3 {
        return meters(all);
    }
    format!("{}   ↔ {}   ↕ {}", meters(all), meters(level), meters(up))
}

impl Editor {
    /// If the mouse measures now.
    pub fn measures(&self) -> bool {
        self.tool == Tool::Measure && self.editing.is_none() && self.can_edit()
    }

    /// The point of the scene at a point of the window: the corner of a mesh if one is near, else the
    /// surface or the floor. Says if it is a corner.
    pub fn measured_point(&self, point: Pos2) -> Option<(Vec3, bool)> {
        let along = self.viewport.ray(point);
        let from = self.camera.position;
        let solid = |object: &Object| object.has_surface();
        let Some((index, far)) = self.hit_along(along, solid) else {
            let far = -from.y / along.y;
            return (far > 0.0 && far < 1000.0).then(|| (from + along * far, false));
        };
        let surface = from + along * far;
        let object = self.shown(&self.document.objects[index]);
        let transform = object.transform_at(self.shown_time());
        let reach = SNAP * self.viewport.point_size(surface);
        let near = self
            .library
            .corner_near(&object, &transform, surface, reach, MOST_CORNERS);
        match near {
            Some(corner) => Some((corner, true)),
            None => Some((surface, false)),
        }
    }

    /// Takes a click with the tool.
    pub fn measure_at(&mut self, point: Pos2) {
        let Some((place, _)) = self.measured_point(point) else {
            return;
        };
        self.measured = Some(match self.measured {
            Some(Measured { from, to: None }) => Measured {
                from,
                to: Some(place),
            },
            _ => Measured {
                from: place,
                to: None,
            },
        });
    }

    /// Two clicks measure, and so does dragging from one point to the other.
    pub fn measure_with_mouse(&mut self, ui: &Ui, response: &Response) {
        let pointer = ui.input(|input| input.pointer.clone());
        if response.clicked()
            && let Some(point) = pointer.interact_pos()
        {
            self.measure_at(point);
        }
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(point) = pointer.press_origin()
        {
            self.measured = None;
            self.measure_at(point);
        }
        if response.drag_stopped_by(egui::PointerButton::Primary)
            && let Some(point) = pointer.latest_pos()
        {
            self.measure_at(point);
        }
    }

    pub fn paint_measured(&self, ui: &Ui, response: &Response) {
        if !self.measures() {
            return;
        }
        let painter = ui.painter_at(self.viewport.rect);
        let pointer = response.hover_pos().filter(|_| !self.flying);
        let under = pointer.and_then(|point| self.measured_point(point));
        if let Some((place, is_corner)) = under
            && let Some(at) = self.viewport.project(place)
        {
            self.paint_point(&painter, at, is_corner);
        }
        let Some(Measured { from, to }) = self.measured else {
            return;
        };
        let Some(to) = to.or(under.map(|(place, _)| place)) else {
            return;
        };
        if let Some(line) = self.viewport.line(from, to) {
            painter.line_segment(line, Stroke::new(4.0, GAP));
            painter.line_segment(line, Stroke::new(2.0, OUTLINE));
            let middle = line[0].lerp(line[1], 0.5) - vec2(0.0, 12.0);
            label_at(ui, middle, Align2::CENTER_BOTTOM, &in_words(from, to));
        }
        for end in [from, to] {
            if let Some(at) = self.viewport.project(end) {
                painter.circle(at, 3.5, OUTLINE, Stroke::new(1.0, GAP));
            }
        }
    }

    fn paint_point(&self, painter: &Painter, at: Pos2, is_corner: bool) {
        let stroke = Stroke::new(1.5, Color32::WHITE);
        if is_corner {
            let square = egui::Rect::from_center_size(at, vec2(10.0, 10.0));
            painter.rect_stroke(square, 0.0, stroke, egui::StrokeKind::Middle);
        } else {
            painter.circle_stroke(at, 4.0, stroke);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, Shape};
    use egui::{Rect, pos2};

    #[test]
    fn a_wall_is_as_long_as_it_is() {
        let mut wall = Object::new(Shape::Cube);
        wall.scale = Vec3::new(4.2, 2.6, 0.2);
        wall.position.y = 1.3;
        let mut editor = Editor::new(None, None);
        editor.document = Document::default();
        editor.document.objects = vec![wall];
        editor.look_from(Vec3::new(0.0, 1.5, 8.0), Vec3::new(0.0, 1.3, 0.0));
        editor.set_viewport(Rect::from_min_size(pos2(50.0, 20.0), vec2(800.0, 600.0)));
        editor.tool = Tool::Measure;
        // Next to two corners in the front, so that it takes them.
        for corner in [Vec3::new(-2.1, 2.6, 0.1), Vec3::new(2.1, 2.6, 0.1)] {
            let at = editor.viewport.project(corner).unwrap();
            let toward = editor.viewport.project(Vec3::new(0.0, 1.3, 0.1)).unwrap();
            let near = at + (toward - at).normalized() * 6.0;
            assert!(editor.measured_point(near).unwrap().1);
            editor.measure_at(near);
        }
        let Some(Measured { from, to: Some(to) }) = editor.measured else {
            panic!("it has two ends");
        };
        assert!((from.distance(to) - 4.2).abs() < 1e-4);
        assert_eq!(in_words(from, to), "4.200 m");
        // The next click starts again.
        editor.measure_at(pos2(450.0, 320.0));
        assert_eq!(editor.measured.unwrap().to, None);
    }

    #[test]
    fn a_slanted_line_has_a_level_and_an_upright_part() {
        let words = in_words(Vec3::ZERO, Vec3::new(3.0, 4.0, 0.0));
        assert_eq!(words, "5.000 m   ↔ 3.000 m   ↕ 4.000 m");
        assert_eq!(meters(0.0125), "12.5 mm");
    }
}
