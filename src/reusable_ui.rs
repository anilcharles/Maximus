//! Reusable objects in the editor: their tiles in the assets, what the inspector says about them, and
//! their menus. reusable.rs has what they are.

use std::sync::Arc;

use egui::{
    Align, Align2, Color32, Id, Layout, Mesh, Painter, Pos2, Rect, Response, Stroke, Ui, pos2, vec2,
};
use glam::{Quat, Vec3};

use crate::{
    code_editor::CodeAct,
    document::Object,
    editor::{Below, Command, Editor},
    editor_ui::{COMMAND, REUSABLE_FOLDER, count, label_at, shape_icon, shape_picture, tile},
    material_editor::Asset,
    material_ui::asset_name,
    reusable::{Reusable, ReuseAct},
    scripts::Start,
    solid::Solid,
    widgets::*,
};

/// A tile draws no mesh with more faces than this. It would take long, and nobody could see them.
const MOST_FACES: usize = 3000;

impl Editor {
    pub fn reuse_act(&mut self, act: ReuseAct) {
        self.commands.push(Command::Reuse(act));
    }

    /// Does something for the person, and shows them if it went wrong.
    pub fn run_reuse_act(&mut self, act: ReuseAct) {
        if let Err(error) = self.reuse_act_now(act) {
            self.fail(error);
        }
    }

    fn reuse_act_now(&mut self, act: ReuseAct) -> Result<(), String> {
        match act {
            ReuseAct::Save(index) => {
                let folder = self.seen_asset_folder();
                let id = self.document.save_reusable(index)?;
                self.document.reusable_mut(id)?.folder = folder;
                // The object stays selected. Its section in the inspector says what it is now.
                self.reveal_reusable(id);
            }
            ReuseAct::Place(id, point) => {
                let mut object = self.document.one_of(id, Vec3::ZERO)?;
                if let Some(normal) = point.and_then(|point| self.surface_at(point))
                    && object.shape == crate::document::Shape::Decal
                {
                    object.lie_on(normal);
                }
                object.position = self.free_place(&object, point);
                self.show_viewport();
                self.add(vec![object]);
                self.materials.asset = None;
            }
            ReuseAct::Variant(id) => {
                let folder = self.document.asset_folder(Asset::Reusable(id));
                let folder = folder.map(String::from);
                let id = self.document.add_variant(id)?;
                self.document.reusable_mut(id)?.folder = folder;
                self.show_reusable(id);
            }
            ReuseAct::Duplicate(id) => {
                let known = self.document.reusable_mut(id)?.clone();
                let copy = (self.document).add_reusable(&known.name, &known.object, known.base);
                self.document.reusable_mut(copy)?.folder = known.folder;
                self.show_reusable(copy);
            }
            ReuseAct::SaveVariant(index) => {
                let id = self.document.save_variant(index)?;
                self.reveal_reusable(id);
            }
            ReuseAct::Update(index) => {
                self.document.update_reusable(index)?;
            }
            ReuseAct::Reset(objects, only) => {
                self.editing = None;
                // Others can be selected too.
                let follows = |index: &usize| {
                    let object = self.document.objects.get(*index);
                    object.is_some_and(|object| object.reusable.is_some())
                };
                let objects: Vec<_> = objects.into_iter().filter(follows).collect();
                for index in objects {
                    self.document.reset_object(index, only)?;
                }
            }
            ReuseAct::Unlink(objects) => {
                for index in objects {
                    if let Some(object) = self.document.objects.get_mut(index) {
                        object.reusable = None;
                    }
                }
            }
            ReuseAct::Rename(id, name) => self.document.rename_reusable(id, &name)?,
            ReuseAct::Delete(id) => {
                self.document.delete_reusable(id)?;
                self.materials.check(&self.document);
            }
            ReuseAct::SelectAll(id) => {
                let all: Vec<usize> = self.document.followers(id).collect();
                self.show_viewport();
                self.run_now(Command::Select(None));
                self.run_now(Command::AddSelected(all));
                self.materials.asset = None;
            }
        }
        Ok(())
    }

    /// Shows a new one in the assets and in the inspector.
    pub fn show_reusable(&mut self, id: u32) {
        self.choose(Asset::Reusable(id));
        self.open_below(Below::Assets);
        self.searches[1].clear();
    }

    /// Shows a new one in the assets, and leaves selected what is.
    fn reveal_reusable(&mut self, id: u32) {
        self.materials.reveal = Some(Asset::Reusable(id));
        if self.folder != 0 && self.seen_asset_folder().is_none() {
            self.folder = REUSABLE_FOLDER;
        }
        self.open_below(Below::Assets);
        self.searches[1].clear();
        if let Some(known) = self.document.reusable(id) {
            let text = format!("{} is in the assets now, for all scenes", known.name);
            self.say(crate::editor::Level::Info, text);
        }
    }

    /// What can be done with the selected object as a reusable one, in its menu.
    pub fn reuse_menu(&mut self, ui: &mut Ui, editable: bool) {
        let index = self.selected.last().copied();
        let object = index.and_then(|index| self.document.objects.get(index));
        let follows = object.is_some_and(|object| self.document.source_of(object).is_some());
        let index = index.unwrap_or(0);
        if !follows {
            let enabled = editable && object.is_some_and(|object| object.can_be_reused());
            let save = Command::Reuse(ReuseAct::Save(index));
            self.item(ui, "Save as Reusable Object", "", enabled, save);
            return;
        }
        let selected = self.selected.clone();
        let update = Command::Reuse(ReuseAct::Update(index));
        self.item(ui, "Update Everywhere", "", editable, update);
        let reset = Command::Reuse(ReuseAct::Reset(selected.clone(), None));
        self.item(ui, "Reset to Reusable Object", "", editable, reset);
        let variant = Command::Reuse(ReuseAct::SaveVariant(index));
        self.item(ui, "Save as Variant", "", editable, variant);
        let unlink = Command::Reuse(ReuseAct::Unlink(selected));
        self.item(ui, "Unlink from Reusable Object", "", editable, unlink);
    }

    /// The part of the inspector for an object that follows a reusable one.
    pub fn reuse_section(&mut self, ui: &mut Ui, index: usize) {
        let Some(object) = self.document.objects.get(index) else {
            return;
        };
        let Some(source) = self.document.source_of(object).cloned() else {
            return;
        };
        let differences: Vec<_> = object.differences(&source.object).collect();
        let selected = self.selected.clone();
        section(ui, "Reusable Object", |ui| {
            property(ui, "Follows", false, |ui| {
                let hint = "Shows it in the assets";
                if ui.button(&source.name).on_hover_text(hint).clicked() {
                    self.reveal_reusable(source.id);
                }
            });
            for part in &differences {
                let reset = property(ui, part.label, true, |ui| {
                    ui.label(soft("Only here"));
                });
                if reset {
                    self.reuse_act(ReuseAct::Reset(selected.clone(), Some(part.name)));
                }
            }
            if differences.is_empty() {
                ui.label(soft(
                    "It is like all others. What you change here stays only here, until you press Update \
                     Everywhere.",
                ));
            }
            let any = !differences.is_empty();
            ui.horizontal(|ui| {
                ui.add_enabled_ui(any, |ui| {
                    let hint = "Gives these changes to all that follow it, in every scene";
                    let update = ui.button("Update Everywhere").on_hover_text(hint);
                    if update.clicked() {
                        self.reuse_act(ReuseAct::Update(index));
                    }
                    let hint = "Takes back what is different here";
                    if ui.button("Reset").on_hover_text(hint).clicked() {
                        self.reuse_act(ReuseAct::Reset(selected.clone(), None));
                    }
                });
            });
            ui.horizontal(|ui| {
                let hint = "Makes another reusable object with these changes. What it doesn't change \
                            still follows this one";
                if ui.button("Save as Variant").on_hover_text(hint).clicked() {
                    self.reuse_act(ReuseAct::SaveVariant(index));
                }
                let hint = "Makes it an object of its own, which follows nothing";
                if ui.button("Unlink").on_hover_text(hint).clicked() {
                    self.reuse_act(ReuseAct::Unlink(selected.clone()));
                }
            });
        });
    }

    /// One that was chosen in the assets, in the inspector.
    pub fn reusable_inspector(&mut self, ui: &mut Ui, id: u32, rename: bool) {
        let Some(known) = self.document.reusable(id).cloned() else {
            return;
        };
        let field = Id::unique(("reusable name", id));
        let icon = shape_icon(known.object.shape);
        let name = asset_name(ui, icon, &known.name, "Reusable", field, rename);
        if let Some(name) = name {
            self.reuse_act(ReuseAct::Rename(id, name));
        }
        let size = vec2(ui.available_width(), 132.0);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let square = Rect::from_center_size(rect.center(), egui::Vec2::splat(120.0));
        ui.painter().rect_filled(square, 3.0, FIELD);
        paint_object(ui, square.shrink(6.0), &known.object);
        let editable = self.can_edit();
        section(ui, "Reusable Object", |ui| {
            let base = known.base.and_then(|base| self.document.reusable(base));
            if let Some(base) = base.cloned() {
                property(ui, "Variant Of", false, |ui| {
                    if ui.button(&base.name).clicked() {
                        self.show_reusable(base.id);
                    }
                });
                let parts = known.object.differences(&base.object);
                let parts: Vec<_> = parts.map(|part| part.label).collect();
                property(ui, "Different", false, |ui| {
                    let text = match parts.is_empty() {
                        true => "Nothing yet".into(),
                        false => parts.join(", "),
                    };
                    ui.add(egui::Label::new(soft(text)).wrap());
                });
            }
            ui.horizontal(|ui| {
                ui.add_enabled_ui(editable, |ui| {
                    if ui.button("Add to Scene").clicked() {
                        self.reuse_act(ReuseAct::Place(id, None));
                    }
                    let hint = "Another one that follows this one, for what it doesn't change";
                    if ui.button("New Variant").on_hover_text(hint).clicked() {
                        self.reuse_act(ReuseAct::Variant(id));
                    }
                });
            });
            ui.label(soft(
                "To change it, add it to a scene, change that one, and press Update Everywhere.",
            ));
        });
        section(ui, "Used By", |ui| {
            let number = self.document.followers(id).count();
            ui.horizontal(|ui| {
                ui.label(soft(format!("{} in this scene", count(number, "object"))));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(number > 0, |ui| {
                        if ui.button("Select All").clicked() {
                            self.reuse_act(ReuseAct::SelectAll(id));
                        }
                    });
                });
            });
            let variants: Vec<_> = self.document.variants(id).cloned().collect();
            for variant in variants {
                property(ui, "Variant", false, |ui| {
                    if ui.button(&variant.name).clicked() {
                        self.show_reusable(variant.id);
                    }
                });
            }
        });
    }

    pub fn reusable_tiles(&mut self, ui: &mut Ui, found: &dyn Fn(&str) -> bool) {
        if self.example.is_some() {
            return;
        }
        let own = self.seen_asset_folder();
        if !matches!(self.folder, 0 | REUSABLE_FOLDER) && own.is_none() {
            return;
        }
        let editable = self.can_edit();
        let mut all = self.document.reusables.clone();
        all.retain(|known| own.is_none() || known.folder == own);
        all.sort_by_cached_key(|known| known.name.to_lowercase());
        for known in all.iter().filter(|known| found(&known.name)) {
            self.reusable_tile(ui, known, editable);
        }
        if all.is_empty() && self.folder == REUSABLE_FOLDER {
            ui.label(soft(
                "Right click an object and choose Save as Reusable Object. Then every scene can have it, \
                 as often as needed.",
            ));
        }
    }

    fn reusable_tile(&mut self, ui: &mut Ui, known: &Arc<Reusable>, editable: bool) {
        let (id, asset) = (known.id, Asset::Reusable(known.id));
        let response = tile(ui, &known.name, None, true);
        let area = response.rect.with_max_y(response.rect.bottom() - 22.0);
        paint_object(ui, area, &known.object);
        if known.base.is_some() {
            let corner = response.rect.right_top() - vec2(28.0, 0.0);
            let badge = Rect::from_min_size(corner, vec2(28.0, 17.0));
            ui.painter().rect_filled(badge, 2.0, BAR);
            text_in(ui, badge, Align::Center, "Var", font(11.0), TEXT);
        }
        self.tile_of(ui, &response, asset);
        if response.dragged()
            && let Some(point) = ui.ctx().pointer_latest_pos()
        {
            let layer = egui::LayerId::new(egui::Order::Tooltip, response.id);
            ui.scope_builder(egui::UiBuilder::new().layer_id(layer), |ui| {
                ui.set_clip_rect(ui.ctx().content_rect());
                let place = Rect::from_center_size(point, vec2(82.0, 54.0));
                paint_object(ui, place, &known.object);
            });
        }
        if response.double_clicked() && editable {
            self.reuse_act(ReuseAct::Place(id, None));
        }
        response.context_menu(|ui| {
            let mut item = |ui: &mut Ui, name, keys: &str, act| {
                self.item(ui, name, keys, editable, Command::Reuse(act));
            };
            item(ui, "Add to Scene", "", ReuseAct::Place(id, None));
            item(ui, "New Variant", "", ReuseAct::Variant(id));
            item(ui, "Select All in Scene", "", ReuseAct::SelectAll(id));
            menu_line(ui);
            let keys = format!("{COMMAND}D");
            item(ui, "Duplicate", &keys, ReuseAct::Duplicate(id));
            self.item(ui, "Rename", "F2", editable, Command::Rename);
            self.asset_folder_menu(ui, asset, editable);
            let delete = Command::Reuse(ReuseAct::Delete(id));
            self.item(ui, "Delete", "Delete", editable, delete);
        });
        let hint = "Double click to add it, or drag it into the scene";
        response.on_hover_text(format!("{}\n{hint}", known.name));
    }

    /// Lets go of a reusable object over the scene. Returns true if it was one.
    pub fn drop_reusable(&mut self, ui: &Ui, response: &Response, point: Pos2) -> bool {
        let is_one = |asset: Option<Arc<Asset>>| match asset.as_deref() {
            Some(Asset::Reusable(id)) => Some(*id),
            _ => None,
        };
        let Some(id) = is_one(response.dnd_hover_payload::<Asset>()) else {
            return false;
        };
        let stroke = Stroke::new(2.0, FOCUS);
        let inside = egui::StrokeKind::Inside;
        ui.painter().rect_stroke(response.rect, 0.0, stroke, inside);
        if let Some(known) = self.document.reusable(id) {
            let text = format!("Add {}", known.name);
            label_at(ui, point + vec2(44.0, 14.0), Align2::LEFT_TOP, &text);
        }
        if is_one(response.dnd_release_payload::<Asset>()).is_some() {
            self.reuse_act(ReuseAct::Place(id, Some(point)));
        }
        true
    }

    /// The kinds of objects that come with code, in the Game menu and in others.
    pub fn kind_items(&mut self, ui: &mut Ui, editable: bool) {
        for kind in Start::KINDS {
            let name = format!("Add {}", kind.label());
            let command = Command::Code(CodeAct::Add(kind));
            let before = ui.cursor();
            self.item(ui, &name, "", editable, command);
            explain(ui, before, kind.about());
        }
    }

    /// New code files for kinds of objects.
    pub fn new_kind_items(&mut self, ui: &mut Ui, editable: bool) {
        for kind in Start::KINDS {
            let name = format!("New {} Script", kind.label());
            let command = Command::Code(CodeAct::New(Vec::new(), kind));
            let before = ui.cursor();
            self.item(ui, &name, "", editable, command);
            explain(ui, before, kind.about());
        }
    }
}

/// Says more about the entry of a menu that was just drawn.
pub fn explain(ui: &Ui, before: Rect, text: &str) {
    if is_listing(ui) {
        return;
    }
    let row = Rect::from_min_max(before.min, pos2(before.left() + 245.0, ui.cursor().top()));
    let id = ui.scope_id().with(("about", text));
    ui.interact(row, id, egui::Sense::hover())
        .on_hover_text(text);
}

/// A small picture of an object. Does nothing where it can't be seen, because a mesh takes a while.
fn paint_object(ui: &Ui, area: Rect, object: &Object) {
    if !ui.is_rect_visible(area) {
        return;
    }
    let solid = object.mesh.as_deref();
    if let Some(solid) = solid.filter(|solid| solid.faces.len() <= MOST_FACES) {
        paint_solid(ui.painter(), area.shrink(5.0), solid, object);
        return;
    }
    let is_plain = object.mesh.is_none() && object.model.is_none();
    match is_plain.then(|| shape_picture(ui, object.shape)).flatten() {
        Some(picture) => {
            // The pictures of shapes have no color.
            let size = vec2(area.height() * 82.0 / 54.0, area.height());
            let size = size * (area.width() / size.x).min(1.0);
            let place = Rect::from_center_size(area.center(), size);
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            let color = seen_color(object.color, 1.6);
            ui.painter().image(picture.id(), place, whole, color);
        }
        None => {
            let square = Rect::from_center_size(area.center(), egui::Vec2::splat(28.0));
            shape_icon(object.shape).paint(ui.painter(), square, TEXT);
        }
    }
}

/// A linear color as it is seen, this much brighter.
fn seen_color(color: [f32; 3], light: f32) -> Color32 {
    let [red, green, blue] =
        color.map(|part| ((part * light).clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8);
    Color32::from_rgb(red, green, blue)
}

/// A mesh, seen from above its front corner.
fn paint_solid(painter: &Painter, area: Rect, solid: &Solid, object: &Object) {
    let turn = Quat::from_rotation_x(0.35) * Quat::from_rotation_y(-0.6);
    // The scripts of Maximus look along -z, so that side is turned to the front.
    let turn = turn * Quat::from_rotation_y(std::f32::consts::PI);
    let points: Vec<Vec3> = (solid.points.iter())
        .map(|point| turn * (*point * object.scale))
        .collect();
    let low = points.iter().copied().fold(Vec3::INFINITY, Vec3::min);
    let high = points.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max);
    let size = (high - low).max(Vec3::splat(1e-4));
    let scale = (area.width() / size.x).min(area.height() / size.y);
    let middle = (low + high) * 0.5;
    let place = |point: Vec3| {
        let from = (point - middle) * scale;
        area.center() + vec2(from.x, -from.y)
    };
    let light = Vec3::new(-0.4, 0.7, 0.6).normalize();
    let mut faces: Vec<(f32, f32, &Vec<u32>)> = (solid.faces.iter())
        .filter_map(|face| {
            let at = |corner: usize| points.get(*face.get(corner)? as usize).copied();
            let (a, b, c) = (at(0)?, at(1)?, at(2)?);
            let normal = (b - a).cross(c - a).normalize_or_zero();
            if normal.z <= 0.0 {
                return None;
            }
            let far = face.iter().filter_map(|point| points.get(*point as usize));
            let far = far.map(|point| point.z).sum::<f32>() / face.len() as f32;
            Some((far, normal.dot(light).max(0.0), face))
        })
        .collect();
    faces.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut mesh = Mesh::default();
    for (_, lit, face) in faces {
        let color = seen_color(object.color, 0.5 + 1.5 * lit);
        let first = mesh.vertices.len() as u32;
        for point in face {
            mesh.colored_vertex(place(points[*point as usize]), color);
        }
        for corner in 2..face.len() as u32 {
            mesh.add_triangle(first, first + corner - 1, first + corner);
        }
    }
    painter.add(mesh);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{document::Shape, editor_ui::tests::draw};

    fn editor() -> (Editor, egui::Context) {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        let context = egui::Context::default();
        crate::widgets::apply_style(&context);
        draw(&mut editor, &context, Vec::new());
        (editor, context)
    }

    fn texts(editor: &mut Editor, context: &egui::Context) -> Vec<String> {
        draw(editor, context, Vec::new());
        let texts = draw(editor, context, Vec::new());
        texts.into_iter().map(|(text, _)| text).collect()
    }

    #[test]
    fn a_reusable_object_is_in_the_assets_and_the_inspector() {
        let (mut editor, context) = editor();
        editor.run_now(Command::Add(Shape::Rock, None));
        let first = editor.document.objects.len() - 1;
        editor.run_now(Command::Reuse(ReuseAct::Save(first)));
        editor.folder = REUSABLE_FOLDER;
        let name = editor.document.reusables[0].name.clone();
        let seen = texts(&mut editor, &context);
        for wanted in [&name, "Reusable Object", "Save as Variant", "Unlink"] {
            assert!(seen.iter().any(|text| text == wanted), "{wanted}: {seen:?}");
        }
        editor.document.objects[first].glow = 1.0;
        let seen = texts(&mut editor, &context);
        assert!(seen.iter().any(|text| text == "Only here"), "{seen:?}");
        let id = editor.document.reusables[0].id;
        editor.choose(Asset::Reusable(id));
        let seen = texts(&mut editor, &context);
        for wanted in ["Add to Scene", "New Variant", "1 object in this scene"] {
            assert!(seen.iter().any(|text| text == wanted), "{wanted}: {seen:?}");
        }
    }

    #[test]
    fn every_kind_can_be_added_from_the_menu() {
        let (mut editor, context) = editor();
        for kind in Start::KINDS {
            editor.run_now(Command::Code(CodeAct::Add(kind)));
            editor.finish_frame(false);
            assert_eq!(editor.alert, None);
            texts(&mut editor, &context);
        }
        // What is shot, and what the spawner brings if there was no enemy before.
        let names: Vec<_> = editor
            .document
            .reusables
            .iter()
            .map(|known| &known.name)
            .collect();
        assert_eq!(names, ["Projectile"]);
        assert_eq!(editor.document.scripts.len(), Start::KINDS.len());
        let last = editor.document.objects.last().unwrap();
        assert_eq!(last.name, "Spawner");
        assert!((last.position.y - 0.9).abs() < 0.01, "{}", last.position);
        // Each is one step.
        for _ in Start::KINDS {
            editor.run_now(Command::Undo);
        }
        assert!(editor.document.scripts.is_empty() && editor.document.reusables.is_empty());
    }
}
