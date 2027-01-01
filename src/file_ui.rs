//! How 3D models and HDRIs look in the assets and the inspector.

use std::sync::Arc;

use egui::{Context, Id, Response, TextureId, Ui};

use crate::{
    editor::{Command, Editor},
    editor_ui::{MODEL_FOLDER, SKY_FOLDER, count},
    file_assets::{FileAct, FileKind},
    icons,
    material_editor::Asset,
    material_ui::{asset_name, big_picture},
    model_picture,
    widgets::*,
};

impl Editor {
    /// The models and HDRIs in the assets that fit the folder and what is searched for.
    pub fn file_tiles(&mut self, ui: &mut Ui, found: &dyn Fn(&str) -> bool) {
        if self.example.is_some() {
            return;
        }
        let editable = self.can_edit();
        let own = self.seen_asset_folder();
        for (kind, folder) in [
            (FileKind::Model, MODEL_FOLDER),
            (FileKind::Hdri, SKY_FOLDER),
        ] {
            if !(self.folder == 0 || self.folder == folder || own.is_some()) {
                continue;
            }
            let mut files: Vec<_> = self.document.files_of_kind(kind).cloned().collect();
            files.retain(|known| own.is_none() || known.folder == own);
            files.sort_by_key(|known| known.name.to_lowercase());
            for file in files.iter().filter(|known| found(&known.name)) {
                let asset = Asset::File(file.id);
                let picture = self.picture_of_model(ui.ctx(), file.id);
                let response = self.asset_tile(ui, &file.name, asset, picture);
                self.file_tile_menu(&response, file.id, kind, editable);
                let hint = match kind {
                    FileKind::Model => "Double click, or drag it into the scene, to place it",
                    FileKind::Hdri => {
                        "Double click, or drag it into the scene, to light it with this"
                    }
                };
                response.on_hover_text(format!("{}\n{hint}", file.name));
            }
            if self.folder == folder && found("Import…") {
                let response = tile_button(ui, editable);
                if response.clicked() {
                    self.commands.push(Command::File(FileAct::Import(kind)));
                }
            }
        }
    }

    fn file_tile_menu(&mut self, response: &Response, id: u32, kind: FileKind, editable: bool) {
        let place = Command::File(FileAct::Place(id, None));
        if response.double_clicked() && editable {
            self.commands.push(place.clone());
        }
        response.context_menu(|ui| {
            self.item(ui, place_text(kind), "", editable, place);
            menu_line(ui);
            self.item(ui, "Rename", "F2", editable, Command::Rename);
            self.asset_folder_menu(ui, Asset::File(id), editable);
            let delete = Command::File(FileAct::Delete(id));
            self.item(ui, "Delete", "Delete", editable, delete);
        });
    }

    /// The picture of a model, if it could be read. Only one is drawn in each frame.
    fn picture_of_model(&mut self, ctx: &Context, id: u32) -> Option<TextureId> {
        let file = &self.document.file(id)?.file;
        let read = self.library.asset(file)?;
        let tabs = &mut self.materials;
        let known = tabs.model_pictures.get(file);
        if let Some((known, picture)) = known
            && Arc::ptr_eq(known, read)
        {
            return picture.as_ref().map(|picture| picture.id());
        }
        let frame = ctx.cumulative_frame_nr();
        if tabs.drew_model == Some(frame) {
            ctx.request_repaint();
            return None;
        }
        tabs.drew_model = Some(frame);
        let picture = model_picture::draw(read).map(|picture| {
            let options =
                egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
            ctx.load_texture(format!("model {id}"), picture, options)
        });
        let texture = picture.as_ref().map(|picture| picture.id());
        (tabs.model_pictures).insert(file.clone(), (read.clone(), picture));
        texture
    }

    /// A model or an HDRI that was chosen in the assets, in the inspector.
    pub fn file_inspector(&mut self, ui: &mut Ui, id: u32, rename: bool) {
        let Some(file) = self.document.file(id).cloned() else {
            return;
        };
        let (kind, icon) = (file.kind, icon_of(file.kind));
        let field = Id::unique(("file name", id));
        if let Some(name) = asset_name(ui, icon, &file.name, kind.name(), field, rename) {
            self.commands.push(Command::File(FileAct::Rename(id, name)));
        }
        let picture = self.picture_of_model(ui.ctx(), id);
        if picture.is_some() {
            big_picture(ui, picture);
        }
        section(ui, kind.name(), |ui| {
            property(ui, "File", false, |ui| {
                let name = file.file.file_name().unwrap_or_default().to_string_lossy();
                let label = egui::Label::new(soft(name)).truncate();
                ui.add(label).on_hover_text(file.file.display().to_string());
            });
            if kind == FileKind::Model {
                match self.library.asset(&file.file) {
                    Some(read) => {
                        let triangles = read.shown().flat_map(|(_, piece)| &piece.look.meshes);
                        let triangles = triangles.map(|(mesh, _)| read.meshes[*mesh].indices.len());
                        let triangles: usize = triangles.sum::<usize>() / 3;
                        let lines = [
                            ("Objects", read.shown().count()),
                            ("Triangles", triangles),
                            ("Animations", read.animations.len()),
                        ];
                        for (name, number) in lines {
                            property(ui, name, false, |ui| {
                                ui.label(soft(number.to_string()));
                            });
                        }
                    }
                    None => {
                        ui.label(soft("The file could not be read."));
                    }
                }
            }
            if ui.button(place_text(kind)).clicked() {
                self.commands.push(Command::File(FileAct::Place(id, None)));
            }
        });
        section(ui, "Used By", |ui| {
            let users = self.document.file_users(id);
            ui.label(soft(count(users.len(), "object")));
            if users.is_empty() {
                ui.label(soft("Drag it from the assets into the scene to use it."));
            }
        });
    }
}

pub fn icon_of(kind: FileKind) -> icons::Icon {
    match kind {
        FileKind::Model => icons::CUBE,
        FileKind::Hdri => icons::SKY,
    }
}

fn place_text(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Model => "Place in Scene",
        FileKind::Hdri => "Use for the Sky",
    }
}

fn tile_button(ui: &mut Ui, enabled: bool) -> Response {
    crate::editor_ui::tile(ui, "Import…", Some(icons::PLUS), enabled)
}
