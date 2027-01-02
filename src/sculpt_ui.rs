//! Shaping terrain with the mouse. sculpt.rs has the brushes.

use egui::{DragValue, Key, Modifiers, PointerButton, Pos2, Response, Ui};
use glam::{IVec2, Mat4, Vec2, Vec3, vec2, vec3};

use crate::{
    editor::{Command, Editor},
    sculpt::{Brush, RADIUS, Stroke, Tool},
    terrain::SharedTerrain,
    widgets::{GAP, OUTLINE, number_field, property, soft, tight_choices, wide_number},
};

/// How many straight parts the ring around the mouse has.
const RING: usize = 64;
/// How much faster or slower a stroke gets a second, at full strength, in parts of the radius.
const SPEED: f32 = 0.5;
/// The room for the names of a brush.
const NAME: f32 = 84.0;

/// What the mouse does to the selected terrain.
#[derive(Default)]
pub struct Sculpting {
    /// If it shapes now instead of selecting and turning.
    pub is_on: bool,
    pub brush: Brush,
    held: Option<Held>,
    /// How many times it rained so far.
    rains: u64,
}

impl Sculpting {
    /// So that no two strokes have their rain in the same places.
    pub fn next_rain(&mut self) -> u64 {
        self.rains += 1;
        self.rains
    }
}

/// A stroke while the button is down.
struct Held {
    /// The terrain's place among the objects.
    index: usize,
    /// What it was before.
    original: SharedTerrain,
    /// Where it began, from the middle of the terrain.
    first: Vec3,
    /// Where the mouse was last.
    last: Vec3,
    /// The height for `Tool::Flatten`.
    level: f32,
    /// The box of points that it changed so far.
    changed: Option<[IVec2; 2]>,
}

/// The selected terrain in the scene.
struct Ground {
    index: usize,
    terrain: SharedTerrain,
    /// From the terrain to the scene.
    to_scene: Mat4,
}

impl Ground {
    /// Where a ray hits it, from its own middle.
    fn hit(&self, from: Vec3, along: Vec3) -> Option<Vec3> {
        let back = self.to_scene.inverse();
        let (from, along) = (back.transform_point3(from), back.transform_vector3(along));
        let far = self.terrain.hit(from, along)?;
        Some(from + along * far)
    }

    /// How much larger it is in the scene, level and upright.
    fn scale(&self) -> Vec2 {
        let axis = |index: usize| self.to_scene.col(index).truncate().length().max(1e-6);
        vec2((axis(0) * axis(2)).sqrt(), axis(1))
    }
}

impl Editor {
    /// If the mouse shapes terrain now.
    pub fn sculpts(&self) -> bool {
        self.sculpting.is_on && self.can_sculpt()
    }

    pub fn can_sculpt(&self) -> bool {
        self.can_edit()
            && self.editing.is_none()
            && self.selected.len() == 1
            && (self.selected_object()).is_some_and(|object| object.ground().is_some())
    }

    /// If a stroke isn't finished yet.
    pub fn is_sculpting(&self) -> bool {
        self.sculpting.held.is_some()
    }

    fn selected_ground(&self) -> Option<Ground> {
        let index = *self.selected.last()?;
        let object = self.document.objects.get(index)?;
        Some(Ground {
            index,
            terrain: object.ground()?.clone(),
            to_scene: self.shown(object).transform(),
        })
    }

    /// Shapes the terrain while the button is down. Returns true if the mouse belongs to the brush.
    pub fn sculpt_with_mouse(&mut self, ui: &Ui, response: &Response) -> bool {
        if !self.sculpts() {
            self.end_stroke(true);
            return false;
        }
        let (pointer, modifiers, time) =
            ui.input(|input| (input.pointer.clone(), input.modifiers, input.stable_dt));
        // Not if it is on a button that lies over the scene.
        if response.is_pointer_button_down_on()
            && pointer.button_pressed(PointerButton::Primary)
            && !modifiers.alt
            && !self.flying
            && let Some(point) = pointer.interact_pos()
        {
            self.begin_stroke(point, modifiers);
        }
        if !self.is_sculpting() {
            // With Alt, the mouse turns the camera as always.
            return !modifiers.alt;
        }
        if let Some(point) = pointer.latest_pos() {
            self.go_on_stroke(point, time.min(0.1), modifiers);
        }
        if !pointer.primary_down() {
            self.end_stroke(true);
        }
        // It goes on while the mouse rests.
        ui.request_repaint();
        true
    }

    fn begin_stroke(&mut self, point: Pos2, modifiers: Modifiers) {
        let Some(ground) = self.selected_ground() else {
            return;
        };
        let (from, along) = (self.camera.position, self.viewport.ray(point));
        if let Some(place) = ground.hit(from, along) {
            let brush = &mut self.sculpting.brush;
            if brush.tool == Tool::Flatten && modifiers.command {
                brush.height = Some(ground.to_scene.transform_point3(place).y);
                return;
            }
            let back = ground.to_scene.inverse();
            let level = brush.height.filter(|_| brush.tool == Tool::Flatten);
            let level = level.map(|height| back.transform_point3(vec3(0.0, height, 0.0)).y);
            // Finding new places for a whole wood in each frame would take too long.
            self.library.made.rest(true);
            self.sculpting.held = Some(Held {
                index: ground.index,
                original: ground.terrain,
                first: place,
                last: place,
                level: level.unwrap_or(place.y),
                changed: None,
            });
        }
    }

    fn go_on_stroke(&mut self, point: Pos2, seconds: f32, modifiers: Modifiers) {
        let Some(mut ground) = self.selected_ground() else {
            return self.end_stroke(true);
        };
        let (from, along) = (self.camera.position, self.viewport.ray(point));
        let brush = self.sculpting.brush;
        let seed = self.sculpting.next_rain();
        let is_ramp = self.sculpting.brush.tool == Tool::Ramp;
        if let Some(held) = &self.sculpting.held
            && is_ramp
        {
            // It is made anew until the mouse is let go.
            ground.terrain = held.original.clone();
        }
        let (Some(place), Some(held)) = (ground.hit(from, along), &mut self.sculpting.held) else {
            return;
        };
        let tool = match brush.tool {
            _ if modifiers.shift && !is_ramp => Tool::Smooth,
            Tool::Raise if modifiers.command => Tool::Lower,
            Tool::Lower if modifiers.command => Tool::Raise,
            tool => tool,
        };
        let scale = ground.scale();
        let rate = brush.strength * seconds;
        let amount = match tool {
            Tool::Raise | Tool::Lower => rate * brush.radius * SPEED / scale.y,
            Tool::Noise => rate * brush.radius * SPEED * 0.5 / scale.y,
            Tool::Smooth | Tool::Flatten => 1.0 - (-8.0 * rate).exp(),
            Tool::Ramp => 1.0,
            Tool::Erode => (rate * 2.0).min(1.0),
        };
        let level = |place: Vec3| vec3(place.x, held.level, place.z);
        let stroke = Stroke {
            tool,
            path: match is_ramp {
                true => vec![held.first, place],
                false => vec![level(held.last), level(place)],
            },
            radius: brush.radius / scale.x,
            softness: brush.softness,
            amount,
            seed,
        };
        held.last = place;
        if let Some((terrain, [low, high])) = ground.terrain.sculpt(&[stroke], true) {
            held.changed = Some(match held.changed {
                Some(known) if !is_ramp => [known[0].min(low), known[1].max(high)],
                _ => [low, high],
            });
            self.document.objects[ground.index].terrain = Some(terrain);
        }
    }

    /// Ends a stroke, and takes it back if it isn't to be kept.
    pub fn end_stroke(&mut self, keep: bool) {
        let Some(held) = self.sculpting.held.take() else {
            return;
        };
        self.library.made.rest(false);
        let object = self.document.objects.get_mut(held.index);
        let Some(terrain) = object.and_then(|object| object.terrain.as_mut()) else {
            return;
        };
        if !keep {
            *terrain = held.original;
        } else if let Some(changed) = held.changed {
            *terrain = terrain.finished(changed);
        }
        // What is drawn can differ even where the numbers are the same.
        self.changed = true;
    }

    /// A key while the brush is out. Returns true if it was for the brush.
    pub fn sculpt_key(&mut self, key: Key) -> bool {
        if !self.sculpts() {
            return false;
        }
        let is_sculpting = self.is_sculpting();
        let radius = &mut self.sculpting.brush.radius;
        match key {
            Key::Escape if is_sculpting => self.end_stroke(false),
            Key::Escape => self.sculpting.is_on = false,
            Key::OpenBracket => *radius = (*radius / 1.25).max(RADIUS[0]),
            Key::CloseBracket => *radius = (*radius * 1.25).min(RADIUS[1]),
            // Undoing in the middle of a stroke would mix the two.
            _ => return is_sculpting,
        }
        true
    }

    /// Two rings on the ground: as far as the brush reaches, and where it begins to get weaker.
    pub fn paint_brush(&self, ui: &Ui, response: &Response) {
        let pointer = response.hover_pos().filter(|_| !self.flying);
        let (Some(point), Some(ground)) = (pointer, self.selected_ground()) else {
            return;
        };
        let (from, along) = (self.camera.position, self.viewport.ray(point));
        let Some(middle) = ground.hit(from, along) else {
            return;
        };
        let brush = self.sculpting.brush;
        let radius = brush.radius / ground.scale().x;
        let half = ground.terrain.size / 2.0;
        let painter = ui.painter_at(self.viewport.rect);
        let parts = [(1.0, 2.0), (1.0 - brush.softness, 1.0)];
        for (part, width) in parts.into_iter().filter(|(part, _)| *part > 0.01) {
            let places = (0..=RING).map(|number| {
                let angle = number as f32 / RING as f32 * std::f32::consts::TAU;
                vec2(middle.x, middle.z) + Vec2::from_angle(angle) * radius * part
            });
            let places: Vec<_> = places.collect();
            let heights = ground.terrain.heights_at(&places);
            let points = places.iter().zip(heights).map(|(place, height)| {
                let inside = place.abs().max_element() <= half;
                let point = vec3(place.x, height, place.y);
                inside.then(|| ground.to_scene.transform_point3(point))
            });
            let points: Vec<_> = points.collect();
            for ends in points.windows(2) {
                if let [Some(from), Some(to)] = ends
                    && let Some(line) = self.viewport.line(*from, *to)
                {
                    painter.line_segment(line, egui::Stroke::new(width + 2.0, GAP));
                    painter.line_segment(line, egui::Stroke::new(width, OUTLINE));
                }
            }
        }
    }

    /// The rows for the brush in the inspector's section of a terrain. Returns true if what was shaped is to
    /// be taken away.
    pub fn sculpt_rows(&mut self, ui: &mut Ui, is_shaped: bool) -> bool {
        let mut clears = false;
        let usual = Brush::default();
        let can_sculpt = self.can_sculpt();
        property(ui, "Sculpt", false, |ui| {
            let (name, about) = match self.sculpting.is_on {
                true => ("Done", "Select and turn with the mouse again  Esc"),
                false => ("Start", "Shape the ground with the mouse"),
            };
            let button = ui.add_enabled(can_sculpt, egui::Button::new(name));
            if button.on_hover_text(about).clicked() {
                self.commands.push(Command::Sculpt);
            }
            if is_shaped {
                let hint = "Take away everything that was shaped by hand";
                clears = ui.button("Clear").on_hover_text(hint).clicked();
            }
        });
        if !self.sculpting.is_on {
            return clears;
        }
        let brush = &mut self.sculpting.brush;
        for tools in Tool::ALL.chunks(4) {
            let names: Vec<_> = tools.iter().map(|(name, ..)| *name).collect();
            let chosen = tools.iter().position(|(_, tool, _)| *tool == brush.tool);
            if let Some(new) = tight_choices(ui, &names, chosen) {
                brush.tool = tools[new].1;
            }
        }
        let about = Tool::ALL.iter().find(|(_, tool, _)| *tool == brush.tool);
        let about = about.map_or("", |(_, _, about)| about);
        ui.label(soft(format!(
            "{about}. Shift smooths, [ and ] change the size."
        )));
        if brush.tool == Tool::Flatten {
            let about = "How high the ground gets. Without it, as high as where a stroke begins. \
                         Cmd or Ctrl + click takes the height of a place";
            let reset = property(ui, "Height", brush.height.is_some(), |ui| {
                let mut height = brush.height.unwrap_or(0.0);
                let text = match brush.height {
                    Some(_) => DragValue::new(&mut height).speed(0.1).suffix(" m"),
                    None => DragValue::new(&mut height)
                        .custom_formatter(|_, _| "Where it begins".into()),
                };
                let width = ui.available_width();
                let field = number_field(ui, None, width, text.range(-1e5..=1e5));
                if field.on_hover_text(about).changed() {
                    brush.height = Some(height);
                }
            });
            if reset {
                brush.height = None;
            }
        }
        for (name, value, usual, range, fine) in [
            ("Brush Size", &mut brush.radius, usual.radius, RADIUS, true),
            (
                "Strength",
                &mut brush.strength,
                usual.strength,
                [0.0, 1.0],
                false,
            ),
            (
                "Softness",
                &mut brush.softness,
                usual.softness,
                [0.0, 1.0],
                false,
            ),
        ] {
            wide_number(ui, name, NAME, value, usual, range[0]..=range[1], fine);
        }
        clears
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        document::{Document, Object, Shape},
        scenery_tools::{change_terrain, sculpt_terrain},
        terrain::Terrain,
        tools::Outcome,
    };
    use egui::{Rect, pos2};
    use serde_json::{Value, json};

    /// Looks down at a terrain that is twice as large as it says and off the middle.
    fn editor() -> Editor {
        let mut object = Object::new(Shape::Terrain);
        object.name = "Hills".into();
        object.scale = vec3(2.0, 2.0, 2.0);
        object.position = vec3(10.0, 3.0, 0.0);
        let hills = Terrain {
            size: 200.0,
            detail: 1.0,
            ..Terrain::default()
        };
        object.terrain = Some(hills.into());
        let mut editor = Editor::new(None, None);
        editor.document = Document::default();
        editor.document.objects = vec![object];
        editor.selected = vec![0];
        editor.look_from(vec3(10.0, 300.0, 1.0), vec3(10.0, 0.0, 0.0));
        editor.set_viewport(Rect::from_min_size(
            pos2(0.0, 0.0),
            egui::vec2(800.0, 600.0),
        ));
        editor.sculpting.is_on = true;
        editor.finish_frame(false);
        editor.undo.clear();
        editor
    }

    fn height(editor: &Editor) -> f32 {
        let ground = editor.selected_ground().unwrap();
        let hit = ground.hit(vec3(10.0, 300.0, 0.0), Vec3::NEG_Y).unwrap();
        ground.to_scene.transform_point3(hit).y
    }

    #[test]
    fn a_stroke_is_one_step_to_undo_and_esc_takes_it_back() {
        let mut editor = editor();
        assert!(editor.sculpts());
        let before = height(&editor);
        let middle = editor.viewport.rect.center();
        for keep in [false, true] {
            editor.begin_stroke(middle, Modifiers::NONE);
            for _ in 0..30 {
                editor.go_on_stroke(middle, 1.0 / 30.0, Modifiers::NONE);
                editor.finish_frame(false);
            }
            // Half the strength of 10 m a second.
            assert!(
                (height(&editor) - before - 5.0).abs() < 0.3,
                "{}",
                height(&editor) - before
            );
            assert!(editor.undo.is_empty());
            match keep {
                true => editor.end_stroke(true),
                false => assert!(editor.sculpt_key(Key::Escape)),
            }
            editor.finish_frame(false);
            assert_eq!(editor.undo.len(), usize::from(keep));
        }
        assert!((height(&editor) - before - 5.0).abs() < 0.3);
        assert!(editor.undo[0].points_changed_in(&editor.document) > 0);
        editor.begin_stroke(middle, Modifiers::NONE);
        editor.go_on_stroke(middle, 0.5, Modifiers::COMMAND);
        editor.end_stroke(true);
        assert!((height(&editor) - before - 2.5).abs() < 0.3);
        // A ramp goes from where it begins to where it ends, whatever was between.
        let place = |editor: &Editor, x: f32| {
            let ground = editor.selected_ground().unwrap();
            let hit = ground.hit(vec3(x, 300.0, 0.0), Vec3::NEG_Y).unwrap();
            ground.to_scene.transform_point3(hit)
        };
        let before = editor.document.clone();
        editor.sculpting.brush.tool = Tool::Ramp;
        let ends = [10.0, 70.0].map(|x| place(&editor, x));
        let [from, to] = ends.map(|end| editor.viewport.project(end).unwrap());
        editor.begin_stroke(from, Modifiers::NONE);
        for part in [0.3, 1.5, 1.0] {
            editor.go_on_stroke(from.lerp(to, part), 0.1, Modifiers::NONE);
        }
        editor.end_stroke(true);
        let middle_height = place(&editor, 40.0).y;
        assert!(
            (middle_height - (ends[0].y + ends[1].y) / 2.0).abs() < 0.3,
            "{middle_height}"
        );
        editor.document = before;
        // The height of another place.
        editor.sculpting.brush.tool = Tool::Flatten;
        editor.begin_stroke(to, Modifiers::COMMAND);
        assert!(!editor.is_sculpting());
        editor.begin_stroke(from, Modifiers::NONE);
        for _ in 0..40 {
            editor.go_on_stroke(from, 0.1, Modifiers::NONE);
        }
        editor.end_drag(true);
        assert!(
            (height(&editor) - ends[1].y).abs() < 0.2,
            "{}",
            height(&editor)
        );
        assert!(editor.sculpt_key(Key::CloseBracket));
        assert_eq!(editor.sculpting.brush.radius, 25.0);
        assert!(editor.sculpt_key(Key::Escape) && !editor.sculpts());
    }

    #[test]
    fn ai_tools_shape_in_the_scene() {
        let mut editor = editor();
        let mut sculpt = |given: Value| match sculpt_terrain(
            &mut editor,
            serde_json::from_value(given).unwrap(),
        ) {
            Ok(Outcome::Done(_, answer)) => Ok(answer["heights_at_points"].clone()),
            Ok(_) => panic!("it is done at once"),
            Err(error) => Err(error),
        };
        let level = json!({"object": "Hills", "tool": "flatten", "points": [[10, 0]], "height": 40, "softness": 0.2});
        let heights = sculpt(level).unwrap();
        assert!(
            (heights[0].as_f64().unwrap() - 40.0).abs() < 0.1,
            "{heights}"
        );
        let lower = json!({"object": "Hills", "tool": "lower", "points": [[10, 0]], "amount": 8});
        let heights = sculpt(lower).unwrap();
        assert!(
            (heights[0].as_f64().unwrap() - 32.0).abs() < 0.2,
            "{heights}"
        );
        // A road from there to where it is higher or lower rises evenly.
        let road = json!({"object": "Hills", "tool": "ramp", "points": [[10, 0], [60, 0], [110, 0]], "radius": 10});
        let heights = sculpt(road).unwrap();
        let [a, b, c] = [0, 1, 2].map(|index| heights[index].as_f64().unwrap());
        assert!(((a + c) / 2.0 - b).abs() < 0.5, "{heights}");
        for wrong in [
            json!({"object": "Hills", "tool": "raise", "points": []}),
            json!({"object": "Hills", "tool": "raise", "points": [[5000, 0]]}),
            json!({"object": "Hills", "tool": "smooth", "points": [[0, 0]], "amount": 5}),
            json!({"object": "Hills", "tool": "raise", "points": [[0, 0]], "height": 5}),
        ] {
            assert!(sculpt(wrong).is_err());
        }
        let clear = json!({"object": "Hills", "clear_sculpting": true});
        let clear = change_terrain(&mut editor, serde_json::from_value(clear).unwrap());
        let Ok(Outcome::Done(_, answer)) = clear else {
            panic!("it is cleared");
        };
        assert_eq!(answer["sculpted"], json!(false));
        assert!(
            editor.document.objects[0]
                .ground()
                .unwrap()
                .sculpted
                .is_empty()
        );
    }
}
