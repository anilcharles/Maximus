//! Cameras in a scene: their lenses, piloting them, and how the editor shows them. The names and
//! the behaviour follow Unreal Engine.

use std::{
    ops::RangeInclusive,
    time::{Duration, Instant},
};

use egui::{Color32, Mesh, Painter, Pos2, Rect, Stroke, Vec2, vec2};
use glam::{EulerRot, Mat4, Vec3};
use serde::{Deserialize, Serialize};

use crate::{
    camera::Camera,
    document::{Document, Object, Shape},
    editor::{Editor, Play, View},
    widgets::{GAP, OUTLINE},
};

/// The part of a camera that catches the light. Its size decides the shape of the picture.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filmback {
    #[default]
    DigitalFilm,
    Dslr,
    FullFrame,
    Super35,
    Square,
}

/// With the name shown in menus, and the width and height in millimeters.
pub const FILMBACKS: [(Filmback, &str, [f32; 2]); 5] = [
    (Filmback::DigitalFilm, "16:9 Digital Film", [23.76, 13.365]),
    (Filmback::Dslr, "16:9 DSLR", [36.0, 20.25]),
    (Filmback::FullFrame, "Full Frame", [36.0, 24.0]),
    (Filmback::Super35, "Super 35", [24.89, 18.66]),
    (Filmback::Square, "Square", [24.0, 24.0]),
];

/// How long it is at least and at most remembered which cameras are behind something.
const LOOK_AGAIN: [Duration; 2] = [Duration::from_millis(200), Duration::from_secs(2)];

/// The focal lengths that a camera can have, in millimeters.
pub const LENSES: RangeInclusive<f32> = 12.0..=200.0;
pub const USUAL_LENS: f32 = 35.0;
/// How wide the lens of a camera can be open. Smaller numbers are wider.
pub const F_STOPS: RangeInclusive<f32> = 0.7..=32.0;
/// How far away a camera can focus, in meters. 0 is for what is in the middle.
pub const FOCUS: RangeInclusive<f32> = 0.0..=10000.0;

impl Filmback {
    fn known(self) -> &'static (Self, &'static str, [f32; 2]) {
        let known = FILMBACKS.iter().find(|(filmback, ..)| *filmback == self);
        known.expect("every filmback is in the list")
    }

    pub fn name(self) -> &'static str {
        self.known().1
    }

    /// The width and height in millimeters.
    pub fn size(self) -> [f32; 2] {
        self.known().2
    }
}

impl Object {
    /// The width of a camera's picture for each unit of its height.
    pub fn aspect(&self) -> f32 {
        if self.panorama {
            return 2.0;
        }
        let [width, height] = self.filmback.size();
        width / height
    }

    /// The height of a camera's picture in pixels, for a width.
    pub fn picture_height(&self, width: u32) -> u32 {
        ((width as f32 / self.aspect()).round() as u32).max(1)
    }

    /// How much a camera sees from left to right, in degrees.
    pub fn field_of_view(&self) -> f32 {
        let [width, _] = self.filmback.size();
        (width / 2.0 / self.focal_length).atan().to_degrees() * 2.0
    }

    /// What a camera sees, where it was put.
    pub fn as_camera(&self) -> Camera {
        let [_, height] = self.filmback.size();
        Camera::turned(self.position, self.turn())
            .with_slope(height / 2.0 / self.focal_length)
            .with_lens(self.focal_length / self.f_stop / 1000.0, self.focus)
            .with_straight_lines(self.straight)
    }

    /// The same for its finished picture, which can show everything around it.
    pub fn as_picture(&self) -> Camera {
        match self.panorama {
            true => self.as_camera().with_lens(0.0, 0.0).with_panorama(true),
            false => self.as_camera(),
        }
    }

    /// Puts an object where a camera is, looking the same way.
    pub fn place_like(&mut self, camera: &Camera) {
        self.position = camera.position;
        let (y, x, z) = camera.turn().to_euler(EulerRot::YXZ);
        self.rotation = Vec3::new(x, y, z).map(f32::to_degrees);
    }
}

/// The camera that the viewport looks through, and how it is shown.
#[derive(Default)]
pub struct Pilot {
    index: Option<usize>,
    /// Where the camera was when it and the view were last the same.
    last: Option<Camera>,
    moved: Option<Instant>,
    /// Shows exactly what will be in the picture, instead of the usual view.
    pub is_wide: bool,
    pub thirds: bool,
}

/// Cameras are never drawn smaller than this in the window, in points.
const SMALLEST: f32 = 70.0;
/// How far the lines go that show what a camera sees, for a camera of the usual size.
const REACH: f32 = 1.9;
/// A camera this close would only be in the way.
const TOO_CLOSE: f32 = 0.9;

impl Editor {
    /// The cameras in the scene, by their place in the document.
    pub fn cameras(&self) -> impl Iterator<Item = (usize, &Object)> {
        let objects = self.document.objects.iter().enumerate();
        objects.filter(|(_, object)| object.shape == Shape::Camera)
    }

    /// A camera as it is seen now, by its place in the document.
    pub fn camera_at(&self, index: usize) -> Option<Object> {
        let object = self.document.objects.get(index)?;
        (object.shape == Shape::Camera).then(|| self.shown(object))
    }

    /// The main selected object, if it is a camera.
    pub fn selected_camera(&self) -> Option<usize> {
        let index = *self.selected.last()?;
        self.camera_at(index).map(|_| index)
    }

    /// The camera that is piloted.
    pub fn piloted(&self) -> Option<usize> {
        self.pilot.index
    }

    /// Lets the viewport look through a camera, so that moving the view moves it.
    pub fn start_piloting(&mut self, index: usize) {
        if self.camera_at(index).is_some() && self.can_edit() {
            self.end_drag(false);
            self.pilot.index = Some(index);
            self.pilot.last = None;
            self.view = View::Perspective;
            self.follow_pilot();
            // Dragging turns around what the camera looks at.
            let hit = self.hit_along(self.camera.forward(), |object| {
                object.shape != Shape::Camera
            });
            self.distance = hit.map_or(5.0, |(_, far)| far.clamp(1.0, 50.0));
        }
    }

    /// The view stays where it is, and the camera too.
    pub fn stop_piloting(&mut self) {
        if self.pilot.index.take().is_some() {
            self.pilot.last = None;
            self.camera = self.camera.upright();
        }
    }

    /// Keeps the view and the piloted camera together, whichever of them moved.
    pub fn follow_pilot(&mut self) {
        let Some(index) = self.pilot.index else {
            return;
        };
        let Some(mut object) = self.camera_at(index) else {
            return self.stop_piloting();
        };
        if self
            .pilot
            .last
            .is_some_and(|last| !last.is_like(&self.camera))
        {
            let before = object.rotation;
            object.place_like(&self.camera);
            object.rotation = crate::animation::nearest_angles(object.rotation, before);
            let known = &self.document.objects[index];
            object.tracks.clone_from(&known.tracks);
            self.change(index, object.clone());
            self.pilot.moved = Some(Instant::now());
        }
        let exact = object.as_camera();
        self.camera = if self.pilot.is_wide {
            Camera::turned(object.position, object.turn())
        } else {
            let rect = self.viewport.rect;
            let frame = frame_in(rect, object.aspect());
            exact.with_slope(exact.slopes(1.0).y * rect.height() / frame.height())
        };
        self.pilot.last = Some(self.camera);
    }

    /// If the piloted camera moved a moment ago. Turns of a mouse wheel then become one step that
    /// can be undone.
    pub fn is_steering(&self) -> bool {
        let settled = Duration::from_millis(350);
        let moved = self.pilot.moved.filter(|_| self.pilot.index.is_some());
        moved.is_some_and(|moved| moved.elapsed() < settled)
    }

    /// The part of the viewport that will be in the picture, if it is shown exactly.
    pub fn picture_frame(&self) -> Option<Rect> {
        let camera = self.camera_at(self.pilot.index?)?;
        (!self.pilot.is_wide).then(|| frame_in(self.viewport.rect, camera.aspect()))
    }

    /// Makes the way that the camera went so far a step that can be undone.
    pub fn keep_steering(&mut self) {
        if self.is_steering() {
            self.keep_step();
            self.pilot.moved = None;
        }
    }

    /// Finds the same cameras after objects were added or removed. `place` tells where each is now.
    pub fn follow_cameras(&mut self, place: impl Fn(usize) -> Option<usize>) {
        if let Some(index) = self.pilot.index {
            match place(index) {
                // The document decides where the camera is now.
                Some(now) => (self.pilot.index, self.pilot.last) = (Some(now), None),
                None => self.stop_piloting(),
            }
        }
        self.pinned = self
            .pinned
            .iter()
            .filter_map(|&index| place(index))
            .collect();
        self.pictures.follow_cameras(&place);
    }

    /// The same, after going to another document.
    pub fn follow_cameras_from(&mut self, before: &Document) {
        let objects = std::mem::take(&mut self.document.objects);
        self.follow_cameras(|index| {
            let known = before.objects.get(index)?;
            let is_camera = |index: &usize| {
                (objects.get(*index)).is_some_and(|object| object.shape == Shape::Camera)
            };
            if objects.len() == before.objects.len() {
                return Some(index).filter(is_camera);
            }
            let mut names = objects.iter();
            names
                .position(|object| object.name == known.name)
                .filter(is_camera)
        });
        self.document.objects = objects;
    }

    /// Where the view is from, or on what is at a point in the window.
    pub fn add_camera(&mut self, point: Option<Pos2>) {
        let mut object = Object::new(Shape::Camera);
        let mut camera = self.camera;
        if point.is_some() {
            // As high as somebody holds it, looking straight ahead.
            camera = camera.level();
            camera.position = self.free_place(&object, point) + Vec3::Y * 1.6;
        }
        object.place_like(&camera);
        object.rotation.z = 0.0;
        self.stop_piloting();
        self.add(vec![object]);
    }

    /// Moves the main selected object to where the view is from.
    pub fn object_to_camera(&mut self) {
        let Some(&index) = self.selected.last() else {
            return;
        };
        let Some(object) = self.document.objects.get(index) else {
            return;
        };
        if self.pilot.index != Some(index) {
            let mut object = self.shown(object);
            object.place_like(&self.camera);
            object.rotation.z = 0.0;
            object
                .tracks
                .clone_from(&self.document.objects[index].tracks);
            self.change(index, object);
        }
    }

    /// The cameras whose pictures are shown in the corner of the viewport, from the right, each with
    /// the place of its picture.
    pub fn preview_places(&self) -> Vec<(usize, Rect)> {
        let rect = self.viewport.rect;
        if self.play != Play::Stopped || self.full_window || self.pilot.index.is_some() {
            return Vec::new();
        }
        let selected = self.selected_camera().filter(|_| self.preview_cameras);
        let mut found: Vec<(usize, Rect)> = Vec::new();
        let mut right = rect.right() - 11.0;
        for index in selected.into_iter().chain(self.pinned.iter().copied()) {
            let Some(camera) = self.camera_at(index) else {
                continue;
            };
            if found.iter().any(|(known, _)| *known == index) {
                continue;
            }
            let most = vec2(
                (rect.width() * 0.42).min(264.0),
                (rect.height() * 0.42).min(176.0),
            );
            let width = most.x.min(most.y * camera.aspect()).round();
            let size = vec2(width, (width / camera.aspect()).round());
            let place = Rect::from_min_size(
                egui::pos2(right - size.x, rect.bottom() - 11.0 - size.y),
                size,
            );
            if place.left() < rect.left() + 4.0 {
                break;
            }
            right = place.left() - 10.0;
            found.push((index, place));
        }
        found
    }

    /// Where an object is, with its size. A camera that is far away is shown larger than it is, so
    /// that it can be seen and clicked.
    pub fn shown_transform(&self, object: &Object) -> Mat4 {
        let transform = self.shown(object).transform_at(self.time);
        if object.shape != Shape::Camera {
            return transform;
        }
        let place = transform.w_axis.truncate();
        let size = self.viewport.point_size(place) * SMALLEST;
        transform * Mat4::from_scale(Vec3::splat(size.clamp(1.0, 8.0)))
    }

    /// Whether an object can be seen in the viewport.
    pub fn is_shown(&self, index: usize) -> bool {
        let Some(object) = self.document.objects.get(index) else {
            return false;
        };
        let is_seen = || {
            let place = self.shown(object).position;
            self.can_edit()
                && self.pilot.index != Some(index)
                && place.distance(self.camera.position) > TOO_CLOSE
        };
        !object.hidden && (object.shape != Shape::Camera || is_seen())
    }

    /// Draws all cameras over the scene, the ones that are further away first.
    pub fn paint_cameras(&self, painter: &Painter) {
        let cameras = self.cameras().filter(|(index, _)| self.is_shown(*index));
        let mut cameras: Vec<_> = cameras
            .map(|(index, object)| (index, self.shown_transform(object), self.shown(object)))
            .collect();
        let far = |transform: &Mat4| transform.w_axis.truncate().distance(self.camera.position);
        cameras.sort_by(|(_, a, _), (_, b, _)| far(b).total_cmp(&far(a)));
        let covered = self.covered(painter, &cameras);
        for (index, transform, object) in cameras {
            let selected = self.selected.contains(&index);
            // Behind something else than a character, it is only hinted at.
            let hidden = !selected && covered.contains(&index);
            self.paint_body(painter, &transform, if hidden { 0.3 } else { 1.0 });
            let color = if selected {
                OUTLINE
            } else {
                Color32::from_rgb(228, 230, 232)
            };
            let color = color.gamma_multiply(if hidden { 0.4 } else { 1.0 });
            self.paint_frustum(painter, &transform, &object, color);
        }
    }

    /// The cameras that are behind something else. That takes long in a large scene, so it is only
    /// looked up a few times each second, and less often the longer it takes.
    fn covered(&self, painter: &Painter, cameras: &[(usize, Mat4, Object)]) -> Vec<usize> {
        if cameras.is_empty() {
            return Vec::new();
        }
        let id = egui::Id::unique("covered cameras");
        let known: Option<(Instant, Duration, usize, Vec<usize>)> =
            painter.ctx().data(|data| data.get_temp(id));
        if let Some((since, pause, count, covered)) = known
            && since.elapsed() < pause
            && count == cameras.len()
        {
            painter.ctx().request_repaint_after(pause);
            return covered;
        }
        let start = Instant::now();
        let middle = |transform: &Mat4| transform.transform_point3(Vec3::Z * 0.6);
        let covered = cameras.iter().filter(|(index, transform, _)| {
            !self.selected.contains(index) && self.is_covered(middle(transform))
        });
        let covered: Vec<usize> = covered.map(|(index, ..)| *index).collect();
        let pause = (start.elapsed() * 50).clamp(LOOK_AGAIN[0], LOOK_AGAIN[1]);
        let found = (Instant::now(), pause, cameras.len(), covered.clone());
        painter.ctx().data_mut(|data| data.insert_temp(id, found));
        covered
    }

    /// If something that is not a camera is in front of a place. Characters don't count: finding out
    /// where their animation bends them takes long in a crowd.
    fn is_covered(&self, place: Vec3) -> bool {
        let along = place - self.camera.position;
        self.hit_along(along, |object| {
            object.shape != Shape::Camera && object.animator.is_none()
        })
        .is_some_and(|(_, far)| far < 1.0)
    }

    /// The solid part, as triangles from the back to the front.
    fn paint_body(&self, painter: &Painter, transform: &Mat4, opacity: f32) {
        let sun = Vec3::new(0.35, 0.85, 0.4).normalize();
        let mut triangles: Vec<(f32, [Pos2; 3], Color32)> = Vec::new();
        for (mesh, shade) in self.library.camera_body().into_iter().zip([1.0, 0.24]) {
            for corners in mesh.indices.as_chunks::<3>().0 {
                let vertex = |index: usize| &mesh.vertices[corners[index] as usize];
                let place =
                    |index: usize| transform.transform_point3(vertex(index).position.into());
                let [a, b, c] = [place(0), place(1), place(2)];
                let across = (b - a).cross(c - a);
                let middle = (a + b + c) / 3.0;
                if across.dot(self.camera.position - middle) <= 0.0 {
                    continue;
                }
                let [Some(a), Some(b), Some(c)] = [a, b, c].map(|at| self.viewport.project(at))
                else {
                    continue;
                };
                let light = 0.45 + 0.55 * across.normalize_or_zero().dot(sun).max(0.0);
                let [red, green, blue] =
                    [172.0, 179.0, 187.0].map(|part: f32| (part * shade * light) as u8);
                let color = Color32::from_rgb(red, green, blue).gamma_multiply(opacity);
                let depth = middle.distance_squared(self.camera.position);
                triangles.push((depth, [a, b, c], color));
            }
        }
        triangles.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut mesh = Mesh::default();
        for (_, corners, color) in triangles {
            let first = mesh.vertices.len() as u32;
            for corner in corners {
                mesh.colored_vertex(corner, color);
            }
            mesh.add_triangle(first, first + 1, first + 2);
        }
        painter.add(mesh);
    }

    /// Three rings around a camera that sees everything.
    fn paint_around(&self, painter: &Painter, center: Vec3, color: Color32) {
        const STEPS: usize = 48;
        let radius = REACH * 0.5;
        for (one, other) in [(Vec3::X, Vec3::Z), (Vec3::X, Vec3::Y), (Vec3::Y, Vec3::Z)] {
            let place = |step: usize| {
                let (sin, cos) = (step as f32 / STEPS as f32 * std::f32::consts::TAU).sin_cos();
                center + (one * cos + other * sin) * radius
            };
            let lines = (0..STEPS).filter_map(|i| self.viewport.line(place(i), place(i + 1)));
            for line in lines {
                painter.line_segment(line, Stroke::new(1.7, color));
            }
        }
    }

    /// Lines around what a camera sees, and a mark for the top of its picture.
    fn paint_frustum(&self, painter: &Painter, transform: &Mat4, camera: &Object, color: Color32) {
        let start = transform.w_axis.truncate();
        if camera.panorama {
            return self.paint_around(painter, start, color);
        }
        let lens = camera.as_camera();
        let slopes = lens.slopes(camera.aspect());
        let depth = REACH / slopes.extend(1.0).length();
        let place = |x: f32, y: f32| {
            if camera.straight {
                return start + lens.ray(glam::Vec2::new(x, y), camera.aspect()) * depth;
            }
            let corner = Vec3::new(x * slopes.x, y * slopes.y, -1.0) * depth;
            transform.transform_point3(corner)
        };
        let corners =
            [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| place(x, y));
        let sides = (0..4).map(|side| (corners[side], corners[(side + 1) % 4]));
        let lines = sides.chain(corners.map(|corner| (start, corner)));
        let lines: Vec<_> = lines
            .filter_map(|(from, to)| self.viewport.line(from, to))
            .collect();
        for (width, color) in [
            (3.4, GAP.gamma_multiply(0.6 * color.a() as f32 / 255.0)),
            (1.7, color),
        ] {
            for line in &lines {
                painter.line_segment(*line, Stroke::new(width, color));
            }
        }
        let mark = [place(-0.3, 1.1), place(0.3, 1.1), place(0.0, 1.45)];
        if let [Some(a), Some(b), Some(c)] = mark.map(|corner| self.viewport.project(corner)) {
            let points = vec![a, b, c];
            painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
        }
    }
}

/// The largest place for a picture in the viewport that leaves some room around it.
pub fn frame_in(rect: Rect, aspect: f32) -> Rect {
    let height = (rect.height() * 0.84)
        .min((rect.height() - 88.0).max(rect.height() * 0.5))
        .min(rect.width() * 0.94 / aspect);
    Rect::from_center_size(rect.center(), Vec2::new(height * aspect, height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Command;
    use egui::pos2;

    fn editor() -> Editor {
        let mut editor = Editor::new(None, None);
        editor.set_viewport(Rect::from_min_size(pos2(100.0, 50.0), vec2(800.0, 600.0)));
        editor
    }

    fn run(editor: &mut Editor, command: Command) {
        editor.commands.push(command);
        editor.run_commands();
        editor.finish_frame(false);
    }

    /// Adds a camera and returns its place in the document.
    fn add(editor: &mut Editor) -> usize {
        run(editor, Command::Add(Shape::Camera, None));
        editor.document.objects.len() - 1
    }

    #[test]
    fn a_new_camera_looks_from_where_the_view_is() {
        let mut editor = editor();
        editor.orbit(vec2(90.0, -30.0));
        let view = editor.camera;
        let index = add(&mut editor);
        let camera = editor.document.objects[index].as_camera();
        assert!(camera.position.distance(view.position) < 1e-4);
        assert!(camera.forward().distance(view.forward()) < 1e-4);
    }

    #[test]
    fn an_example_is_not_seen_through_the_cameras_of_the_scene_before_it() {
        let mut editor = editor();
        let usual = editor.camera.slopes(1.0);
        let index = add(&mut editor);
        editor.document.objects[index].focal_length = 100.0;
        run(&mut editor, Command::Pin(index));
        run(&mut editor, Command::Pilot(Some(index)));
        editor.run_for_tool(Command::OpenExample("demo"));
        assert_eq!(editor.piloted(), None);
        assert!(editor.pinned.is_empty());
        assert_eq!(editor.camera.slopes(1.0), usual);
    }

    #[test]
    fn a_camera_is_not_in_the_picture() {
        let mut editor = editor();
        let before = editor.scene().objects.len();
        add(&mut editor);
        assert_eq!(editor.scene().objects.len(), before);
    }

    #[test]
    fn a_lens_sees_what_its_numbers_say() {
        let mut camera = Object::new(Shape::Camera);
        assert!((camera.field_of_view() - 37.5).abs() < 0.1);
        camera.filmback = Filmback::FullFrame;
        camera.focal_length = 18.0;
        assert!((camera.field_of_view() - 90.0).abs() < 1e-3);
        let slopes = camera.as_camera().slopes(camera.aspect());
        assert!((slopes.x - 1.0).abs() < 1e-5);
        assert_eq!(camera.picture_height(1920), 1280);
    }

    #[test]
    fn piloting_moves_the_camera_and_can_be_undone() {
        let mut editor = editor();
        let index = add(&mut editor);
        let start = editor.document.objects[index].clone();
        run(&mut editor, Command::Pilot(Some(index)));
        editor.finish_frame(false);
        assert_eq!(
            editor.document.objects[index], start,
            "looking changes nothing"
        );
        editor.pan(vec2(50.0, 0.0));
        editor.finish_frame(true);
        editor.zoom(1.5);
        editor.finish_frame(true);
        let moved = editor.document.objects[index].clone();
        assert!(moved.position.distance(start.position) > 0.1);
        editor.pilot.moved = None;
        editor.finish_frame(false);
        run(&mut editor, Command::Undo);
        assert_eq!(editor.document.objects[index], start);
        assert!(editor.camera.position.distance(start.position) < 1e-4);
        assert_eq!(editor.piloted(), Some(index));
        // Afterwards the view is free again, and moving it leaves the camera alone.
        run(&mut editor, Command::Pilot(None));
        editor.pan(vec2(50.0, 0.0));
        editor.finish_frame(false);
        assert_eq!(editor.document.objects[index], start);
    }

    #[test]
    fn the_same_camera_is_piloted_after_others_are_deleted() {
        let mut editor = editor();
        let first = add(&mut editor);
        let second = add(&mut editor);
        editor.pinned = vec![first, second];
        run(&mut editor, Command::Pilot(Some(second)));
        run(&mut editor, Command::Select(Some(first)));
        run(&mut editor, Command::Delete);
        assert_eq!(editor.piloted(), Some(first));
        assert_eq!(editor.pinned, [first]);
        run(&mut editor, Command::Undo);
        assert_eq!(editor.piloted(), Some(second));
        run(&mut editor, Command::Select(Some(second)));
        run(&mut editor, Command::Delete);
        assert_eq!(editor.piloted(), None);
    }

    #[test]
    fn a_leaning_camera_keeps_its_turn() {
        let mut camera = Object::new(Shape::Camera);
        camera.rotation = Vec3::new(20.0, -130.0, 15.0);
        let seen = camera.as_camera();
        let expected = camera.turn() * Vec3::Y;
        assert!(seen.sides()[1].distance(expected) < 1e-4);
        assert!(seen.forward().distance(camera.turn() * Vec3::NEG_Z) < 1e-4);
        let mut other = Object::new(Shape::Camera);
        other.place_like(&seen);
        assert!(other.rotation.distance(camera.rotation) < 1e-2);
    }

    #[test]
    fn a_camera_far_away_can_be_clicked() {
        let mut editor = editor();
        let index = add(&mut editor);
        editor.document.objects[index].position = Vec3::new(0.0, 6.0, -60.0);
        let transform = editor.shown_transform(&editor.document.objects[index]);
        let place = transform.transform_point3(Vec3::Z * 0.6);
        let point = editor.viewport.project(place).unwrap();
        assert_eq!(editor.pick(point), Some(index));
    }
}
