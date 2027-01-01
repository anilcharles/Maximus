//! How folders look in the hierarchy and the assets.

use egui::{Key, Rect, Response, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2, vec2};

use crate::{
    editor::{Command, Editor},
    folders::{FolderAct, Kind},
    icons,
    material_editor::Asset,
    widgets::*,
};

/// Objects that are dragged in the hierarchy.
pub struct Dragged(pub Vec<usize>);

/// A folder whose name is being typed.
pub struct Renaming {
    pub kind: Kind,
    pub old: String,
    pub new: String,
    pub focus: bool,
}

impl Editor {
    fn folder_act(&mut self, act: FolderAct) {
        self.commands.push(Command::Folder(act));
    }

    /// Makes a folder for the person, who can type its name at once.
    pub fn new_folder_item(&mut self, ui: &mut Ui, name: &str, act: FolderAct, enabled: bool) {
        if menu_item(ui, name, "", false, enabled)
            && let FolderAct::New(kind, _) = act
        {
            self.name_new_folder = Some(kind);
            self.folder_act(act);
        }
    }

    /// Starts typing the name of a folder that was just made.
    pub fn name_the_new_folder(&mut self) {
        let Some(kind) = self.name_new_folder else {
            return;
        };
        // The command that makes it may still be waiting.
        let waits = |command: &Command| matches!(command, Command::Folder(FolderAct::New(..)));
        if self.commands.iter().any(waits) {
            return;
        }
        self.name_new_folder = None;
        if let Some(name) = self.document.folders(kind).last().cloned() {
            if kind == Kind::Objects {
                self.closed_folders.remove(&name);
            }
            self.rename_folder(kind, name);
        }
    }

    pub fn rename_folder(&mut self, kind: Kind, name: String) {
        self.renaming = Some(Renaming {
            kind,
            old: name.clone(),
            new: name,
            focus: true,
        });
    }

    /// The field for the name, in place of the folder's row. Returns false if this folder isn't
    /// being renamed.
    pub fn folder_name_field(&mut self, ui: &mut Ui, kind: Kind, name: &str) -> bool {
        let Some(renaming) = &mut self.renaming else {
            return false;
        };
        if renaming.kind != kind || renaming.old != name {
            return false;
        }
        let field = TextEdit::singleline(&mut renaming.new)
            .font(font(NORMAL))
            .desired_width(ui.available_width());
        let output = field.show(ui);
        let response = output.response;
        if std::mem::take(&mut renaming.focus) {
            response.request_focus();
            // What is typed takes the place of the name.
            let mut state = output.state;
            let all = egui::text::CCursorRange::select_all(&output.galley);
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), response.id);
        } else if !response.has_focus() {
            let renaming = self.renaming.take();
            if let Some(Renaming { old, new, .. }) = renaming
                && !ui.input(|input| input.key_pressed(Key::Escape))
            {
                self.folder_act(FolderAct::Rename(kind, old, new));
            }
        }
        true
    }

    /// The menu of a folder.
    pub fn folder_menu(&mut self, ui: &mut Ui, kind: Kind, name: &str, editable: bool) {
        if menu_item(ui, "Rename", "", false, editable) {
            self.rename_folder(kind, name.into());
        }
        let delete = Command::Folder(FolderAct::Delete(kind, name.into()));
        self.item(ui, "Delete Folder", "", editable, delete);
    }

    /// A folder in the hierarchy, with how many objects it has.
    pub fn folder_row(&mut self, ui: &mut Ui, name: &str, editable: bool) {
        if self.folder_name_field(ui, Kind::Objects, name) {
            return;
        }
        let inside = |editor: &Self| {
            let objects = editor.document.objects.iter().enumerate();
            let inside = objects.filter(|(_, object)| object.folder.as_deref() == Some(name));
            inside.map(|(index, _)| index).collect::<Vec<_>>()
        };
        let number = inside(self).len().to_string();
        let row = Row {
            icon: Some(icons::FOLDER),
            text: name,
            right: &number,
            selected: false,
            dim: false,
            indent: 0.0,
        };
        let response = row.show(ui, 22.0, 34.0);
        let open = !self.closed_folders.contains(name);
        let arrow = if open { icons::DOWN } else { icons::CLOSED };
        let middle = response.rect.right_center() - vec2(17.0, 0.0);
        let square = Rect::from_center_size(middle, Vec2::splat(12.0));
        arrow.paint(ui.painter(), square, SOFT);
        if response.double_clicked() && editable {
            self.rename_folder(Kind::Objects, name.into());
        } else if response.clicked() && !self.closed_folders.remove(name) {
            self.closed_folders.insert(name.into());
        }
        if response.dnd_hover_payload::<Dragged>().is_some() {
            let stroke = Stroke::new(1.5, FOCUS);
            ui.painter()
                .rect_stroke(response.rect, 0.0, stroke, StrokeKind::Inside);
        }
        if let Some(dragged) = response.dnd_release_payload::<Dragged>() {
            let folder = Some(name.to_string());
            self.folder_act(FolderAct::MoveObjects(dragged.0.clone(), folder));
        }
        response.context_menu(|ui| {
            let all = inside(self);
            let any = !all.is_empty();
            if menu_item(ui, "Select Contents", "", false, any) {
                self.commands.push(Command::Select(None));
                self.commands.push(Command::AddSelected(all));
            }
            menu_line(ui);
            self.folder_menu(ui, Kind::Objects, name, editable);
        });
    }

    /// Lets an object be dragged into a folder, or out of it by dropping it on one that has none.
    pub fn drag_object(&mut self, response: &Response, index: usize, editable: bool) {
        if !editable {
            return;
        }
        let response = response.interact(Sense::click_and_drag());
        if response.drag_started() {
            let objects = match self.selected.contains(&index) {
                true => self.selected.clone(),
                false => vec![index],
            };
            response.dnd_set_drag_payload(Dragged(objects));
        }
        if response.dragged()
            && let Some(point) = response.ctx.pointer_latest_pos()
        {
            let number = match self.selected.contains(&index) {
                true => self.selected.len(),
                false => 1,
            };
            let text = match (number, self.document.objects.get(index)) {
                (1, Some(object)) => object.name.clone(),
                _ => format!("{number} objects"),
            };
            let layer = egui::LayerId::new(egui::Order::Tooltip, response.id);
            let painter = response.ctx.layer_painter(layer);
            let place = point + vec2(12.0, 0.0);
            painter.text(place, egui::Align2::LEFT_CENTER, text, font(NORMAL), BRIGHT);
        }
        if let Some(dragged) = response.dnd_release_payload::<Dragged>()
            // Let go on itself, nothing moves.
            && !dragged.0.contains(&index)
        {
            let object = self.document.objects.get(index);
            let folder = object.and_then(|object| object.folder.clone());
            self.folder_act(FolderAct::MoveObjects(dragged.0.clone(), folder));
        }
    }

    /// The entries of an object's menu that are about folders.
    pub fn object_folder_menu(&mut self, ui: &mut Ui, editable: bool) {
        let selected = self.selected.clone();
        let any = editable && !selected.is_empty();
        let act = FolderAct::New(Kind::Objects, selected.clone());
        self.new_folder_item(ui, "New Folder with Selection", act, any);
        let folders = self.document.object_folders.clone();
        ui.add_enabled_ui(any && !folders.is_empty(), |ui| {
            sub_menu(ui, "Move to Folder", |ui| {
                for folder in folders {
                    let act = FolderAct::MoveObjects(selected.clone(), Some(folder.clone()));
                    self.item(ui, &folder, "", true, Command::Folder(act));
                }
                menu_line(ui);
                let act = FolderAct::MoveObjects(selected.clone(), None);
                self.item(ui, "No Folder", "", true, Command::Folder(act));
            });
        });
    }

    /// The same for what is in the assets.
    pub fn asset_folder_menu(&mut self, ui: &mut Ui, asset: Asset, editable: bool) {
        let folders = self.document.asset_folders.clone();
        ui.add_enabled_ui(editable && !folders.is_empty(), |ui| {
            sub_menu(ui, "Move to Folder", |ui| {
                for folder in folders {
                    let act = FolderAct::MoveAsset(asset, Some(folder.clone()));
                    self.item(ui, &folder, "", true, Command::Folder(act));
                }
                menu_line(ui);
                let act = FolderAct::MoveAsset(asset, None);
                self.item(ui, "No Folder", "", true, Command::Folder(act));
            });
        });
    }

    /// The folders of the assets that the person made.
    pub fn asset_folder_rows(&mut self, ui: &mut Ui, first: usize, editable: bool) {
        if self.example.is_some() {
            return;
        }
        for (place, name) in self.document.asset_folders.clone().iter().enumerate() {
            if self.folder_name_field(ui, Kind::Assets, name) {
                continue;
            }
            let materials = self.document.materials.iter();
            let materials = materials.filter(|known| known.folder.as_ref() == Some(name));
            let images = self.document.images.iter();
            let images = images.filter(|known| known.folder.as_ref() == Some(name));
            let codes = self.document.scripts.iter();
            let codes = codes.filter(|known| known.folder.as_ref() == Some(name));
            let reusables = self.document.reusables.iter();
            let reusables = reusables.filter(|known| known.folder.as_ref() == Some(name));
            let files = self.document.files.iter();
            let files = files.filter(|known| known.folder.as_ref() == Some(name));
            let sounds = self.document.sounds.iter();
            let sounds = sounds.filter(|known| known.folder.as_ref() == Some(name));
            let others = self.document.attenuations.iter();
            let others = others.filter(|known| known.folder.as_ref() == Some(name));
            let number = materials.count() + images.count() + codes.count();
            let number =
                number + reusables.count() + files.count() + sounds.count() + others.count();
            let number = number.to_string();
            let row = Row {
                icon: Some(icons::FOLDER),
                text: name,
                right: &number,
                selected: self.folder == first + place,
                dim: false,
                indent: 12.0,
            };
            let response = row.show(ui, 22.0, 10.0);
            if response.clicked() {
                self.folder = first + place;
            }
            if response.double_clicked() && editable {
                self.rename_folder(Kind::Assets, name.clone());
            }
            self.drop_asset(&response, Some(name.clone()), editable);
            response.context_menu(|ui| {
                self.folder_menu(ui, Kind::Assets, name, editable);
                menu_line(ui);
                self.create_menu(ui, editable);
            });
        }
    }

    /// Moves an asset that is let go on a folder.
    pub fn drop_asset(&mut self, response: &Response, folder: Option<String>, editable: bool) {
        let dragged = response.dnd_hover_payload::<Asset>();
        let fits = matches!(
            dragged.as_deref(),
            Some(
                Asset::Material(_)
                    | Asset::Image(_)
                    | Asset::Code(_)
                    | Asset::File(_)
                    | Asset::Reusable(_)
                    | Asset::Sound(_)
                    | Asset::Attenuation(_)
            )
        );
        if fits
            && editable
            && let Some(asset) = response.dnd_release_payload::<Asset>()
        {
            self.folder_act(FolderAct::MoveAsset(*asset, folder));
        }
    }

    /// The name of the folder of the assets that is seen, if it is one of the person's own.
    pub fn seen_asset_folder(&self) -> Option<String> {
        let place = self
            .folder
            .checked_sub(crate::editor_ui::ASSET_FOLDERS.len())?;
        self.document.asset_folders.get(place).cloned()
    }

    /// Does something that may change the list of folders, and goes on showing the same one.
    pub fn keeping_folder<T>(&mut self, change: impl FnOnce(&mut Self) -> T) -> T {
        let seen = self.seen_asset_folder();
        let before = self.document.asset_folders.clone();
        let result = change(self);
        let after = &self.document.asset_folders;
        // With as many as before, a name that is gone was changed, and has its place still.
        let renamed = after.len() == before.len();
        if let Some(seen) = seen.filter(|seen| !renamed || after.contains(seen)) {
            let place = |name: &String| *name == seen;
            let place = self.document.asset_folders.iter().position(place);
            let first = crate::editor_ui::ASSET_FOLDERS.len();
            self.folder = place.map_or(0, |place| first + place);
        }
        result
    }

    /// What stands above the tiles.
    pub fn asset_folder_title(&self) -> String {
        let fixed = crate::editor_ui::ASSET_FOLDERS.get(self.folder);
        let own = self.seen_asset_folder();
        own.unwrap_or_else(|| fixed.copied().unwrap_or("All").into())
    }

    /// The lines of the hierarchy when there are folders.
    pub fn hierarchy_lines(&self, found: &[usize], searching: bool) -> Vec<Line> {
        let mut lines = Vec::new();
        let objects = &self.document.objects;
        for name in &self.document.object_folders {
            let of = |index: &&usize| objects[**index].folder.as_ref() == Some(name);
            let inside: Vec<_> = found.iter().filter(of).collect();
            if searching && inside.is_empty() {
                continue;
            }
            lines.push(Line::Folder(name.clone()));
            if searching || !self.closed_folders.contains(name) {
                lines.extend(inside.into_iter().map(|&index| Line::Object(index, true)));
            }
        }
        let loose = found.iter().filter(|&&index| {
            let folder = objects[index].folder.as_ref();
            folder.is_none_or(|name| !self.document.object_folders.contains(name))
        });
        // The sun and the sky stay at the top, where they are always found.
        let (far, near): (Vec<usize>, Vec<usize>) =
            loose.partition(|&&index| objects[index].shape.is_far());
        let far = far.into_iter().map(|index| Line::Object(index, false));
        let near = near.into_iter().map(|index| Line::Object(index, false));
        far.chain(lines).chain(near).collect()
    }
}

pub enum Line {
    Folder(String),
    /// An object by its place in the list, and whether it is in a folder.
    Object(usize, bool),
}
