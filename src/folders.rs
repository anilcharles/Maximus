//! Folders that sort the objects in the hierarchy, and what is in the assets.
//!
//! They only sort: a folder has no place in the scene, and deleting one keeps what is in it. Each
//! object and asset says which folder it is in, by name.

use std::sync::Arc;

use crate::{document::Document, material_editor::Asset};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Objects,
    Assets,
}

/// Everything that can be done with folders.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FolderAct {
    /// Makes a folder, and puts these objects into it.
    New(Kind, Vec<usize>),
    /// Makes a folder with this name, or one like it if it is taken.
    Add(Kind, String),
    Rename(Kind, String, String),
    /// What is in it stays, outside any folder.
    Delete(Kind, String),
    /// Objects by their place in the list. Without a folder, they leave theirs.
    MoveObjects(Vec<usize>, Option<String>),
    /// Anything in the assets that isn't a shape.
    MoveAsset(Asset, Option<String>),
}

impl Document {
    pub fn folders(&self, kind: Kind) -> &[String] {
        match kind {
            Kind::Objects => &self.object_folders,
            Kind::Assets => &self.asset_folders,
        }
    }

    fn folders_mut(&mut self, kind: Kind) -> &mut Vec<String> {
        match kind {
            Kind::Objects => &mut self.object_folders,
            Kind::Assets => &mut self.asset_folders,
        }
    }

    /// Changes folders. Returns the name of the folder that was made or renamed.
    pub fn change_folders(&mut self, act: &FolderAct) -> Result<Option<String>, String> {
        let unknown = |name: &str| format!("There is no folder {name:?}.");
        let known = |document: &Self, kind, folder: &Option<String>| match folder {
            Some(name) if !document.folders(kind).contains(name) => Err(unknown(name)),
            _ => Ok(()),
        };
        match act {
            FolderAct::New(kind, objects) => {
                let name = self.add_folder(*kind, "New Folder");
                for &index in objects {
                    if let Some(object) = self.objects.get_mut(index) {
                        object.folder = Some(name.clone());
                    }
                }
                return Ok(Some(name));
            }
            FolderAct::Add(kind, name) => return Ok(Some(self.add_folder(*kind, name))),
            FolderAct::Rename(kind, old, new) => {
                known(self, *kind, &Some(old.clone()))?;
                if new.trim().is_empty() || new.trim() == old {
                    return Ok(Some(old.clone()));
                }
                let folders = self.folders_mut(*kind);
                let place = folders.iter().position(|name| name == old);
                let place = place.ok_or_else(|| unknown(old))?;
                folders.remove(place);
                let new = free(folders, new);
                folders.insert(place, new.clone());
                self.refile(*kind, old, Some(&new));
                return Ok(Some(new));
            }
            FolderAct::Delete(kind, name) => {
                known(self, *kind, &Some(name.clone()))?;
                self.folders_mut(*kind).retain(|known| known != name);
                self.refile(*kind, name, None);
            }
            FolderAct::MoveObjects(objects, folder) => {
                known(self, Kind::Objects, folder)?;
                for &index in objects {
                    if let Some(object) = self.objects.get_mut(index) {
                        object.folder.clone_from(folder);
                    }
                }
            }
            FolderAct::MoveAsset(asset, folder) => {
                known(self, Kind::Assets, folder)?;
                match *asset {
                    Asset::Material(id) => self.material_mut(id)?.folder.clone_from(folder),
                    Asset::Image(id) => {
                        let image = self.images.iter_mut().find(|image| image.id == id);
                        let image = image.ok_or("There is no such image.")?;
                        Arc::make_mut(image).folder.clone_from(folder);
                    }
                    Asset::Code(id) => self.script_mut(id)?.folder.clone_from(folder),
                    Asset::Sound(id) => self.sound_mut(id)?.folder.clone_from(folder),
                    Asset::Attenuation(id) => {
                        self.attenuation_mut(id)?.folder.clone_from(folder);
                    }
                    Asset::Reusable(id) => self.reusable_mut(id)?.folder.clone_from(folder),
                    Asset::File(id) => self.file_mut(id)?.folder.clone_from(folder),
                    Asset::Shape(_) | Asset::Group(_) => {
                        let text = "Shapes and groups of the Mixer don't go into folders.";
                        return Err(text.into());
                    }
                }
            }
        }
        Ok(None)
    }

    /// The folder of something in the assets.
    pub fn asset_folder(&self, asset: Asset) -> Option<&str> {
        match asset {
            Asset::Material(id) => self.material(id)?.folder.as_deref(),
            Asset::Image(id) => self.image(id)?.folder.as_deref(),
            Asset::Code(id) => self.script(id)?.folder.as_deref(),
            Asset::Sound(id) => self.sound(id)?.folder.as_deref(),
            Asset::Attenuation(id) => self.attenuation(id)?.folder.as_deref(),
            Asset::Reusable(id) => self.reusable(id)?.folder.as_deref(),
            Asset::File(id) => self.file(id)?.folder.as_deref(),
            Asset::Shape(_) | Asset::Group(_) => None,
        }
    }

    fn add_folder(&mut self, kind: Kind, name: &str) -> String {
        let name = free(self.folders(kind), name);
        self.folders_mut(kind).push(name.clone());
        name
    }

    /// Moves everything in one folder to another, or out of it.
    fn refile(&mut self, kind: Kind, from: &str, to: Option<&String>) {
        let is_in = |folder: &Option<String>| folder.as_deref() == Some(from);
        match kind {
            Kind::Objects => {
                for object in &mut self.objects {
                    if is_in(&object.folder) {
                        object.folder = to.cloned();
                    }
                }
            }
            Kind::Assets => {
                for material in &mut self.materials {
                    if is_in(&material.folder) {
                        Arc::make_mut(material).folder = to.cloned();
                    }
                }
                for image in &mut self.images {
                    if is_in(&image.folder) {
                        Arc::make_mut(image).folder = to.cloned();
                    }
                }
                for known in &mut self.reusables {
                    if is_in(&known.folder) {
                        Arc::make_mut(known).folder = to.cloned();
                    }
                }
                for file in &mut self.files {
                    if is_in(&file.folder) {
                        Arc::make_mut(file).folder = to.cloned();
                    }
                }
                for script in &mut self.scripts {
                    if is_in(&script.folder) {
                        Arc::make_mut(script).folder = to.cloned();
                    }
                }
                for sound in &mut self.sounds {
                    if is_in(&sound.folder) {
                        Arc::make_mut(sound).folder = to.cloned();
                    }
                }
                for known in &mut self.attenuations {
                    if is_in(&known.folder) {
                        Arc::make_mut(known).folder = to.cloned();
                    }
                }
            }
        }
    }
}

/// The name, or the name with a number if a folder has it.
fn free(taken: &[String], name: &str) -> String {
    let name = match name.trim() {
        "" => "New Folder",
        name => name,
    };
    let mut free = name.to_string();
    let mut number = 1;
    while taken.contains(&free) {
        number += 1;
        free = format!("{name} {number}");
    }
    free
}
