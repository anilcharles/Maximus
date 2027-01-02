//! The 3D models and HDRIs of a scene. Like its images, they are in the assets before anything can use
//! them: a scene with a file that is not among them doesn't open.

use std::{
    collections::HashSet,
    path::{Path, PathBuf, absolute},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use crate::{
    document::{Document, Object},
    editor::{Below, Editor, Level},
    material_editor::{Asset, free_name, image_name},
};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    /// A glTF or FBX file. It can also have nothing but animations.
    Model,
    /// A picture of the whole sky.
    Hdri,
}

impl FileKind {
    /// What a file is, going by its ending.
    pub fn of(path: &Path) -> Self {
        let ending = path.extension().unwrap_or_default();
        let is_sky = ["hdr", "exr"]
            .iter()
            .any(|sky| ending.eq_ignore_ascii_case(sky));
        if is_sky { Self::Hdri } else { Self::Model }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Model => "3D Model",
            Self::Hdri => "HDRI",
        }
    }
}

/// A 3D model or an HDRI that the scene can use.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct FileAsset {
    /// Never 0.
    pub id: u32,
    pub kind: FileKind,
    pub name: String,
    pub file: PathBuf,
    /// Which of `Document::asset_folders` it is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// The path of a file from the top. One that is complete stays as it is, so that it is still the one
/// that the assets have: on Windows, `absolute` would take out every `..`.
pub fn full_path(path: &Path) -> Result<PathBuf, String> {
    match path.is_absolute() {
        true => Ok(path.into()),
        false => absolute(path).map_err(|error| error.to_string()),
    }
}

/// The files that an object can't be without.
fn files_of(object: &Object) -> impl Iterator<Item = (FileKind, &PathBuf)> {
    let models = object.models().into_iter().chain(object.animation_files());
    let sky = object.sky.as_ref().and_then(|sky| sky.file.as_ref());
    let models = models.map(|file| (FileKind::Model, file));
    models.chain(sky.map(|file| (FileKind::Hdri, file)))
}

impl Document {
    pub fn file(&self, id: u32) -> Option<&Arc<FileAsset>> {
        self.files.iter().find(|known| known.id == id)
    }

    pub fn file_mut(&mut self, id: u32) -> Result<&mut FileAsset, String> {
        let known = self.files.iter_mut().find(|known| known.id == id);
        Ok(Arc::make_mut(known.ok_or("There is no such file.")?))
    }

    pub fn files_of_kind(&self, kind: FileKind) -> impl Iterator<Item = &Arc<FileAsset>> {
        self.files.iter().filter(move |known| known.kind == kind)
    }

    /// Puts a file into the assets, unless it is there. Returns its id.
    pub fn add_file(&mut self, kind: FileKind, file: &Path) -> u32 {
        let is_it = |known: &&Arc<FileAsset>| known.kind == kind && known.file == file;
        if let Some(known) = self.files.iter().find(is_it) {
            return known.id;
        }
        let id = self.files.iter().map(|known| known.id).max();
        let id = id.unwrap_or(0) + 1;
        let taken: Vec<_> = self.files.iter().map(|known| known.name.as_str()).collect();
        self.files.push(Arc::new(FileAsset {
            id,
            kind,
            name: free_name(&image_name(file), &taken),
            file: file.into(),
            folder: None,
        }));
        id
    }

    /// The names of the objects that use a file, also if they only place it or have its animations.
    pub fn file_users(&self, id: u32) -> Vec<&str> {
        let Some(asset) = self.file(id) else {
            return Vec::new();
        };
        let wanted = (asset.kind, &asset.file);
        let objects = self.all_objects();
        let users = objects.filter(|object| files_of(object).any(|file| file == wanted));
        users.map(|object| object.name.as_str()).collect()
    }

    /// Puts all files that the scene uses into the assets, for scenes from before they had to be there.
    pub fn register_files(&mut self) {
        let mut seen = HashSet::new();
        let used = self.all_objects().flat_map(files_of);
        let used = used.filter(|used| seen.insert(*used));
        let used: Vec<_> = used.map(|(kind, file)| (kind, file.clone())).collect();
        for (kind, file) in used {
            self.add_file(kind, &file);
        }
    }

    /// The files that reusable objects from another scene of the project need, as they are there.
    pub fn take_files(&mut self, from: &Self) {
        let used = from.reusables.iter();
        let used: HashSet<_> = used.flat_map(|known| files_of(&known.object)).collect();
        for file in from
            .files
            .iter()
            .filter(|known| used.contains(&(known.kind, &known.file)))
        {
            let count = self.files.len();
            let id = self.add_file(file.kind, &file.file);
            if self.files.len() == count {
                continue;
            }
            let others = self.files.iter().filter(|known| known.id != id);
            let others: Vec<_> = others.map(|known| known.name.as_str()).collect();
            let name = free_name(&file.name, &others);
            if let Ok(known) = self.file_mut(id) {
                known.name = name;
                known.folder.clone_from(&file.folder);
            }
        }
    }

    /// Says what is wrong if the scene uses a file that is not in its assets.
    pub fn check_files(&self) -> Result<(), String> {
        let mut ids = HashSet::from([0]);
        if let Some(twice) = self.files.iter().find(|known| !ids.insert(known.id)) {
            return Err(format!("the file {:?} has the id of another", twice.name));
        }
        let known: HashSet<_> = (self.files.iter())
            .map(|known| (known.kind, &known.file))
            .collect();
        for object in self.all_objects() {
            if let Some((kind, file)) = files_of(object).find(|file| !known.contains(file)) {
                return Err(format!(
                    "{:?} uses the {} {}, which is not in the assets of the scene. Files have to be \
                     imported in Maximus before something can use them",
                    object.name,
                    kind.name(),
                    file.display()
                ));
            }
        }
        Ok(())
    }

    /// Takes a file out of the assets, if nothing uses it.
    pub fn delete_file(&mut self, id: u32) -> Result<(), String> {
        let known = self.file(id).ok_or("There is no such file.")?;
        if let Some(object) = self.file_users(id).first() {
            return Err(format!(
                "{} can't be deleted: {object} uses it.",
                known.name
            ));
        }
        self.files.retain(|known| known.id != id);
        Ok(())
    }

    pub fn rename_file(&mut self, id: u32, name: &str) -> Result<(), String> {
        let others = self.files.iter().filter(|known| known.id != id);
        let others: Vec<_> = others.map(|known| known.name.as_str()).collect();
        let name = free_name(name, &others);
        self.file_mut(id)?.name = name;
        Ok(())
    }
}

/// What can be done with models and HDRIs in the assets. They are named by their id.
#[derive(Clone, PartialEq, Debug)]
pub enum FileAct {
    /// Asks for a file.
    Import(FileKind),
    /// Puts a model into the scene, at a point of the window or in the middle of the view. Gives
    /// its animations to a character, if it has nothing else. Lights the scene with an HDRI.
    Place(u32, Option<egui::Pos2>),
    Rename(u32, String),
    Delete(u32),
}

impl Editor {
    /// Puts a model or an HDRI into the assets, without using it. Returns its id.
    pub fn import_file(&mut self, path: &Path) -> Result<u32, String> {
        let path = full_path(path)?;
        let kind = FileKind::of(&path);
        match kind {
            FileKind::Model => {
                let notes = self.library.read_asset(&path)?.notes.clone();
                for note in notes {
                    self.say(Level::Warning, note);
                }
                self.changed |= self.library.reload(&path)?;
                self.load_used_models();
            }
            FileKind::Hdri => {
                self.library.load_environment(&path)?;
                self.changed |= self.sky_file().as_ref() == Some(&path);
            }
        }
        let id = self.document.add_file(kind, &path);
        self.say(Level::Info, format!("Imported {}", path.display()));
        Ok(id)
    }

    /// The same for the person, who sees it in the assets.
    pub fn import(&mut self, path: &Path) {
        let count = self.document.files.len();
        match self.import_file(path) {
            Ok(id) => {
                let folder = self.seen_asset_folder();
                if self.document.files.len() > count
                    && let Ok(file) = self.document.file_mut(id)
                {
                    file.folder = folder;
                }
                self.below = Below::Assets;
                self.choose(Asset::File(id));
            }
            Err(error) => self.fail(error),
        }
    }

    pub fn file_act(&mut self, act: FileAct) {
        let done = match act {
            FileAct::Import(kind) => {
                self.ask_for_file(crate::file_window::Purpose::Import(kind));
                Ok(())
            }
            FileAct::Place(id, point) => self.place_file(id, point),
            FileAct::Rename(id, name) => self.document.rename_file(id, &name),
            FileAct::Delete(id) => self.document.delete_file(id),
        };
        if let Err(error) = done {
            self.fail(error);
        }
        self.materials.check(&self.document);
    }

    fn place_file(&mut self, id: u32, point: Option<egui::Pos2>) -> Result<(), String> {
        let asset = self.document.file(id).ok_or("There is no such file.")?;
        let file = asset.file.clone();
        if asset.kind == FileKind::Hdri {
            self.set_hdri(&file);
            return Ok(());
        }
        if self.library.is_only_animations(&file) {
            let under = point.and_then(|point| self.pick(point));
            let characters = match point {
                Some(_) => Vec::from_iter(under),
                None => self.selected_characters(),
            };
            if characters.is_empty() {
                return Err(crate::characters::only_animations(&file));
            }
            self.give_animations(&characters, &file);
            return Ok(());
        }
        let (objects, _) = self.placed_model(&file, None, point)?;
        self.add(objects);
        Ok(())
    }

    /// The objects that a model in the assets becomes, if it was read.
    pub fn pieces_of(&self, asset: &FileAsset) -> Vec<Object> {
        let read = self.library.asset(&asset.file);
        read.map_or_else(Vec::new, |read| read.objects(&asset.file))
    }

    /// The models that generators can place without one of them being in the scene.
    pub fn models_to_place(&self) -> Vec<Object> {
        let models = self.document.files_of_kind(FileKind::Model);
        let pieces = models.flat_map(|model| self.pieces_of(model));
        pieces.filter(crate::procedural::Thing::can_be).collect()
    }

    /// Loads the models and animations that the scene uses and that so far are only in the assets, such as
    /// those that a generator got from there, or whose file was missing before.
    pub fn load_used_models(&mut self) {
        let objects = self.document.all_objects();
        let models: HashSet<_> = objects.flat_map(Object::models).collect();
        let objects = self.document.all_objects();
        let animations: HashSet<_> = objects.flat_map(Object::animation_files).collect();
        let waits = |file: &&PathBuf| self.library.can_load(file);
        let models = models.into_iter().filter(waits);
        let models = models.filter(|file| !self.library.has_model(file));
        let models: Vec<_> = models.cloned().collect();
        let animations = animations.into_iter().filter(waits);
        let animations = animations.filter(|file| !self.library.has_animations(file));
        let animations: Vec<_> = animations.cloned().collect();
        let models = models
            .iter()
            .map(|file| self.library.load_used(file, false));
        let mut errors: Vec<_> = models.collect();
        let animations = animations.iter();
        errors.extend(animations.map(|file| self.library.load_used(file, true)));
        self.changed |= !errors.is_empty();
        for error in errors.into_iter().filter_map(Result::err) {
            self.fail(error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        document::{Shape, VERSION, WITH_FILES},
        editor::Command,
        model::tests::{write_pillar, write_square},
    };

    fn run(editor: &mut Editor, command: Command) {
        editor.commands.push(command);
        editor.run_commands();
    }

    #[test]
    fn a_model_is_imported_first_and_placed_then() {
        let path = write_square("assets-first", [0, 1, 2, 0, 2, 3]);
        let mut editor = Editor::new(None, None);
        editor.show_start = false;
        let count = editor.document.objects.len();
        run(&mut editor, Command::ImportFile(path.clone()));
        assert_eq!(editor.document.objects.len(), count);
        let [asset] = &editor.document.files[..] else {
            panic!("{:?}", editor.document.files);
        };
        assert_eq!(
            (asset.kind, asset.name.as_str()),
            (FileKind::Model, "Square")
        );
        let id = asset.id;
        assert_eq!(editor.materials.asset, Some(Asset::File(id)));
        // Again, it is still only there once.
        run(&mut editor, Command::ImportFile(path.clone()));
        assert_eq!(editor.document.files.len(), 1);

        run(&mut editor, Command::File(FileAct::Place(id, None)));
        assert_eq!(editor.document.objects.len(), count + 1);
        assert_eq!(editor.document.file_users(id), ["square"]);
        run(&mut editor, Command::File(FileAct::Delete(id)));
        assert!(editor.alert.is_some() && editor.document.files.len() == 1);
        run(
            &mut editor,
            Command::File(FileAct::Rename(id, "Sign".into())),
        );
        assert_eq!(editor.document.files[0].name, "Sign");
        run(&mut editor, Command::Select(Some(count)));
        run(&mut editor, Command::Delete);
        let read = editor.library.asset(&path).unwrap().clone();
        let pictures = &mut editor.materials.model_pictures;
        pictures.insert(path.clone(), (read, None));
        run(&mut editor, Command::File(FileAct::Delete(id)));
        assert!(editor.document.files.is_empty());
        // Its picture would keep the model in memory.
        assert!(editor.materials.model_pictures.is_empty());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_scene_refuses_files_that_are_not_assets() {
        let with = |version: u32, files: &str| {
            Document::parse(&format!(
                r#"{{"version": {version}, "files": [{files}], "objects": [
                    {{"name": "Fir", "shape": "model", "model": "fir/fir.gltf"}},
                    {{"shape": "model", "model": "fir/fir.gltf", "piece": 1,
                      "animator": {{"files": ["wave.fbx"]}}}},
                    {{"shape": "sky", "sky": {{"source": "hdri", "file": "noon.hdr"}}}}]}}"#
            ))
        };
        // Older scenes get what they use as assets.
        let old = with(WITH_FILES - 1, "").unwrap();
        let names: Vec<_> = old.files.iter().map(|known| known.name.as_str()).collect();
        assert_eq!(names, ["Fir", "Wave", "Noon"]);
        assert_eq!(old.files[2].kind, FileKind::Hdri);
        // They stay there.
        let text = serde_json::to_string(&old).unwrap();
        assert_eq!(Document::parse(&text).unwrap(), old);

        let error = with(VERSION, "").unwrap_err();
        assert!(
            error.contains("Fir") && error.contains("not in the assets"),
            "{error}"
        );
        let file = |id: u32, kind: &str, file: &str| {
            format!(r#"{{"id": {id}, "kind": "{kind}", "name": "A", "file": "{file}"}}"#)
        };
        let [fir, wave] = [
            file(1, "model", "fir/fir.gltf"),
            file(2, "model", "wave.fbx"),
        ];
        assert!(with(VERSION, &format!("{fir}, {wave}")).is_err());
        let noon = file(3, "hdri", "noon.hdr");
        assert!(with(VERSION, &format!("{fir}, {wave}, {noon}")).is_ok());
        let noon = file(2, "hdri", "noon.hdr");
        assert!(with(VERSION, &format!("{fir}, {wave}, {noon}")).is_err());
    }

    #[test]
    fn every_scene_of_a_project_is_checked() {
        let scene = r#""objects": [{"shape": "model", "model": "a.glb"}]"#;
        let text = |version: u32| {
            format!(r#"{{"version": {VERSION}, "others": [{{"version": {version}, {scene}}}]}}"#)
        };
        assert!(Document::parse(&text(VERSION)).is_err());
        let old = Document::parse(&text(WITH_FILES - 1)).unwrap();
        assert_eq!(old.others[0].files.len(), 1);
    }

    #[test]
    fn the_file_of_a_reusable_object_is_an_asset_of_every_scene() {
        let model = |name: &str| Object {
            name: name.into(),
            model: Some(format!("/models/{name}.glb").into()),
            ..Object::new(Shape::Model)
        };
        let mut document = Document::default();
        document.objects = vec![model("fir")];
        let fir = document.add_file(FileKind::Model, "/models/fir.glb".as_ref());
        document.rename_file(fir, "Old Fir").unwrap();
        document.save_reusable(0).unwrap();
        document.objects.clear();
        assert_eq!(document.file_users(fir), ["fir"]);
        assert!(document.delete_file(fir).is_err());
        assert_eq!(document.check_files(), Ok(()));

        // The other scene has another file with that number.
        let mut other = Document::default();
        other.objects = vec![model("rock")];
        other.add_file(FileKind::Model, "/models/rock.glb".as_ref());
        assert!(other.take_shared(&document));
        let names: Vec<_> = other.files.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["Rock", "Old Fir"]);
        other
            .objects
            .push(other.one_of(1, glam::Vec3::ZERO).unwrap());

        document.others = vec![other];
        let path = Path::new("/scenes/forest.json");
        let text = serde_json::to_string(&document.for_file(path)).unwrap();
        let read = Document::parse(&text).unwrap();
        assert_eq!(read.others[0].objects.len(), 2);
        // A file from before there were files in the assets gets them in both scenes.
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
        for scene in ["", "/others/0"] {
            let scene = value.pointer_mut(scene).unwrap();
            scene["version"] = (WITH_FILES - 1).into();
            scene.as_object_mut().unwrap().remove("files");
        }
        let old = Document::parse(&value.to_string()).unwrap();
        assert_eq!((old.files.len(), old.others[0].files.len()), (1, 2));
    }

    #[test]
    fn animations_go_to_the_character_that_they_are_dropped_on() {
        let file = write_pillar("assets-wave");
        let wave = file.with_file_name("wave.gltf");
        let mut editor = Editor::new(None, None);
        editor.show_start = false;
        editor.document.objects.clear();
        run(&mut editor, Command::ImportFile(file.clone()));
        run(&mut editor, Command::ImportFile(wave.clone()));
        let [pillar, wave] = [0, 1].map(|index| editor.document.files[index].id);
        run(&mut editor, Command::File(FileAct::Place(wave, None)));
        assert!(editor.alert.take().is_some() && editor.document.objects.is_empty());
        run(&mut editor, Command::File(FileAct::Place(pillar, None)));
        run(&mut editor, Command::File(FileAct::Place(wave, None)));
        assert_eq!(editor.document.objects.len(), 1);
        assert_eq!(editor.document.objects[0].animation_files().len(), 1);
        assert_eq!(editor.document.file_users(wave).len(), 1);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_generator_places_what_is_only_in_the_assets() {
        let path = write_square("assets-generator", [0, 1, 2, 0, 2, 3]);
        let mut editor = Editor::new(None, None);
        editor.show_start = false;
        run(&mut editor, Command::ImportFile(path.clone()));
        run(&mut editor, Command::Add(Shape::Generator, None));
        let [piece] = &editor.models_to_place()[..] else {
            panic!("one piece");
        };
        let thing = crate::procedural::Thing::new(piece).unwrap();
        let object = editor.document.objects.last_mut().unwrap();
        object.generation.as_mut().unwrap().layers[0].things = vec![thing];
        assert!(!editor.library.has_model(&path));
        editor.load_used_models();
        assert!(editor.library.has_model(&path));
        assert_eq!(editor.document.check_files(), Ok(()));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_missing_model_is_back_once_it_is_imported_again() {
        let path = write_square("assets-missing", [0, 1, 2, 0, 2, 3]);
        let folder = path.parent().unwrap();
        let mut editor = Editor::new(None, None);
        editor.show_start = false;
        run(&mut editor, Command::ImportFile(path.clone()));
        let id = editor.document.files[0].id;
        run(&mut editor, Command::File(FileAct::Place(id, None)));
        let scene = folder.join("scene.json");
        editor.save_file(scene.clone()).unwrap();
        let away = folder.join("away.gltf");
        std::fs::rename(&path, &away).unwrap();
        editor.library.forget_others();
        let mut editor = Editor::new(None, None);
        editor.show_start = false;
        run(&mut editor, Command::OpenFile(scene));
        assert!(editor.alert.take().is_some() && !editor.library.has_model(&path));
        editor.take_changed_scene();
        assert!(editor.alert.is_none());
        std::fs::rename(&away, &path).unwrap();
        run(&mut editor, Command::ImportFile(path.clone()));
        assert!(editor.library.has_model(&path) && editor.take_changed_scene().is_some());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
