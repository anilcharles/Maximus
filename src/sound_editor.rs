//! What the editor does with sounds: importing them, giving them to objects, and attenuations that
//! several of them share. sound_ui.rs shows them.

use std::{
    collections::HashMap,
    path::{Path, PathBuf, absolute},
    sync::Arc,
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime},
};

use egui::Pos2;
use glam::Vec3;

use crate::{
    document::{Document, Object, Shape},
    editor::{Command, Editor, Level},
    file_window::Purpose,
    material_editor::{Asset, free_name, image_name},
    sounds::{Attenuation, AttenuationAsset, ObjectSound, SoundAsset},
    speakers::{self, Facts},
};

/// Longer sounds are not kept in memory, in seconds.
const LONG: f32 = 20.0;

/// How many files are read at the same time for their pictures.
const AT_ONCE: usize = 2;

/// How often a file that is known is looked at, to notice when it is exported again. The editor asks for
/// each several times in every frame.
const LOOKS: Duration = Duration::from_secs(1);

/// What a menu, a button or a key can do with sounds.
#[derive(Clone, PartialEq, Debug)]
pub enum SoundAct {
    /// Asks for a file, for these objects.
    Import(Vec<usize>),
    ImportFile(PathBuf, Vec<usize>),
    /// Puts this in the place of the sound with the same id.
    Change(Box<SoundAsset>),
    Duplicate(u32),
    Delete(u32),
    /// Makes a Sound Cue, without opening it. It plays one of these sounds each time.
    NewCue(Vec<u32>),
    /// The same for a synth and for music.
    NewSynth,
    NewMusic,
    /// Shows a cue, a synth or music in a tab, or closes its tab.
    OpenCue(u32),
    CloseCue(u32),
    /// Plays it in the editor, or stops it.
    Listen(u32),
    /// Lets objects play a sound.
    Give(Vec<usize>, Option<u32>),
    /// Adds an object that only plays this sound, at a point in the window or in the view.
    Place(u32, Option<Pos2>),
    /// Takes the sound off objects.
    Remove(Vec<usize>),
    /// A new one. Objects that it is made for use it, and it starts with what the first of them has.
    NewAttenuation(Vec<usize>),
    ChangeAttenuation(Box<AttenuationAsset>),
    DuplicateAttenuation(u32),
    DeleteAttenuation(u32),
    /// Lets objects use one, or what they have themselves.
    Share(Vec<usize>, Option<u32>),
}

/// What is known about the files of sounds. They are read on other threads.
#[derive(Default)]
pub struct SoundFacts {
    files: HashMap<PathBuf, File>,
}

struct File {
    changed: Option<SystemTime>,
    looked: Instant,
    known: Known,
}

enum Known {
    Reading(JoinHandle<Result<Facts, String>>),
    Read(Result<Arc<Facts>, String>),
}

impl SoundFacts {
    /// Nothing while the file is being read.
    pub fn get(&mut self, path: &Path) -> Option<&Result<Arc<Facts>, String>> {
        let is_fresh = self.files.get(path).is_some_and(|file| {
            matches!(file.known, Known::Read(_)) && file.looked.elapsed() < LOOKS
        });
        if !is_fresh {
            self.look(path);
        }
        match &self.files.get(path)?.known {
            Known::Read(facts) => Some(facts),
            Known::Reading(_) => None,
        }
    }

    /// Starts to read a file that is new or has changed, and takes what was read.
    fn look(&mut self, path: &Path) {
        let changed = path.metadata().and_then(|data| data.modified()).ok();
        let known = self.files.remove(path);
        let known = known.filter(|file| file.changed == changed);
        let reading = self.files.values();
        let reading = reading.filter(|file| match &file.known {
            Known::Reading(thread) => !thread.is_finished(),
            Known::Read(_) => false,
        });
        let known = match known.map(|file| file.known) {
            // Not all at once.
            None if reading.count() >= AT_ONCE => return,
            None => {
                let path = path.to_path_buf();
                Known::Reading(std::thread::spawn(move || Facts::read(&path)))
            }
            Some(Known::Reading(thread)) if thread.is_finished() => {
                let facts = thread.join().unwrap_or(Err("The file is broken".into()));
                Known::Read(facts.map(Arc::new))
            }
            Some(known) => known,
        };
        let file = File {
            changed,
            looked: Instant::now(),
            known,
        };
        self.files.insert(path.into(), file);
    }
}

impl Editor {
    pub fn sound_act(&mut self, act: SoundAct) {
        self.commands.push(Command::Sound(act));
    }

    /// Does something for the person, and shows them if it went wrong.
    pub fn run_sound_act(&mut self, act: SoundAct) {
        if let Err(error) = self.sound_act_now(act) {
            self.fail(error);
        }
    }

    /// The same for an AI tool, which leaves alone what the person looks at.
    pub fn sound_act_quietly(&mut self, act: SoundAct) -> Result<Option<u32>, String> {
        self.materials.quiet = true;
        let result = self.sound_act_now(act);
        self.materials.quiet = false;
        result
    }

    /// Returns the id of what was made, if anything was.
    pub fn sound_act_now(&mut self, act: SoundAct) -> Result<Option<u32>, String> {
        match act {
            SoundAct::Import(objects) => self.ask_for_file(Purpose::Sound(objects)),
            SoundAct::ImportFile(path, objects) => {
                let id = self.import_sound(&path)?;
                if objects.is_empty() {
                    self.show_sound(Asset::Sound(id));
                } else {
                    self.give_sound(&objects, Some(id))?;
                }
                return Ok(Some(id));
            }
            SoundAct::Change(new) => {
                let mut new = *new;
                let others = self.document.sounds.iter();
                let others = others.filter(|known| known.id != new.id);
                let others: Vec<_> = others.map(|known| known.name.as_str()).collect();
                new.name = free_name(&new.name, &others);
                let (id, is_cue) = (new.id, !new.has_file());
                let known = std::mem::replace(self.document.sound_mut(id)?, new);
                if is_cue && let Err(error) = self.document.check_cues_with(id) {
                    let text = format!("{} can't be like this: {error}.", known.name);
                    *self.document.sound_mut(id)? = known;
                    return Err(text);
                }
            }
            SoundAct::NewCue(sounds) => return self.new_cue(&sounds).map(Some),
            SoundAct::NewSynth => return Ok(Some(self.new_synth())),
            SoundAct::NewMusic => return Ok(Some(self.new_music())),
            SoundAct::OpenCue(id) => self.open_cue(id)?,
            SoundAct::CloseCue(id) => self.close_cue(id)?,
            SoundAct::Duplicate(id) => {
                let known = self.document.sound(id).ok_or("There is no such sound.")?;
                let id = self.add_sound((**known).clone());
                self.show_sound(Asset::Sound(id));
                return Ok(Some(id));
            }
            SoundAct::Delete(id) => {
                let known = self.document.sound(id).ok_or("There is no such sound.")?;
                if let Some(object) = self.document.players(id).next() {
                    let name = &known.name;
                    return Err(format!("{name} can't be deleted: {object} plays it."));
                }
                if let Some(cue) = self.document.cues_with(id).next() {
                    let name = &known.name;
                    return Err(format!("{name} can't be deleted: {cue} plays it."));
                }
                if let Some(screen) = self.document.screens_with_sound(id).next() {
                    let name = &known.name;
                    return Err(format!("{name} can't be deleted: {screen} plays it."));
                }
                let uses = |scene: &Document| {
                    let mut sounds = scene.objects.iter().flat_map(Object::sounds);
                    sounds.any(|sound| sound == id)
                };
                if let Some(scene) = self.scenes.others().find(|scene| uses(scene)) {
                    let (name, scene) = (&known.name, &scene.name);
                    return Err(format!(
                        "{name} can't be deleted: the scene {scene} plays it."
                    ));
                }
                self.document.sounds.retain(|sound| sound.id != id);
                self.materials.check(&self.document);
                self.cues.check(&self.document);
            }
            SoundAct::Listen(id) => {
                let plays = self.hearing.previews(id);
                // Otherwise Loop would take it for one that came to its end.
                self.cues.played = None;
                self.hearing.preview((!plays).then_some(id));
            }
            SoundAct::Give(objects, sound) => self.give_sound(&objects, sound)?,
            SoundAct::Place(id, point) => {
                let known = self.document.sound(id).ok_or("There is no such sound.")?;
                let mut object = Object {
                    name: known.name.clone(),
                    ..Object::new(Shape::Sound)
                };
                object.sound = Some(ObjectSound {
                    sound: Some(id),
                    shared: known.attenuation,
                    ..ObjectSound::default()
                });
                object.position = self.free_place(&object, point);
                self.add(vec![object]);
            }
            SoundAct::Remove(objects) => {
                for index in objects {
                    let object = self.document.objects.get_mut(index);
                    if let Some(object) = object.filter(|object| object.shape != Shape::Sound) {
                        object.sound = None;
                    }
                }
            }
            SoundAct::NewAttenuation(objects) => {
                let first = objects.first();
                let first = first.and_then(|index| self.document.objects.get(*index));
                let own = first.and_then(|object| object.sound.as_ref());
                // Also if what it has is a shared one.
                let settings = own.map(|own| {
                    let shared = own.shared.and_then(|id| self.document.attenuation(id));
                    shared.map_or(&own.attenuation, |shared| &shared.settings)
                });
                let settings = settings.cloned().unwrap_or_default();
                let id = self.add_attenuation("Attenuation", settings);
                if objects.is_empty() {
                    self.show_sound(Asset::Attenuation(id));
                } else {
                    self.share_attenuation(&objects, Some(id))?;
                }
                return Ok(Some(id));
            }
            SoundAct::ChangeAttenuation(new) => {
                let mut new = *new;
                new.settings
                    .check()
                    .map_err(|error| format!("{} {error}.", new.name))?;
                let others = self.document.attenuations.iter();
                let others = others.filter(|known| known.id != new.id);
                let others: Vec<_> = others.map(|known| known.name.as_str()).collect();
                new.name = free_name(&new.name, &others);
                let id = new.id;
                *self.document.attenuation_mut(id)? = new;
            }
            SoundAct::DuplicateAttenuation(id) => {
                let known = self.document.attenuation(id);
                let known = known.ok_or("There is no such attenuation.")?.clone();
                let id = self.add_attenuation(&known.name, known.settings.clone());
                self.document
                    .attenuation_mut(id)?
                    .folder
                    .clone_from(&known.folder);
                self.show_sound(Asset::Attenuation(id));
                return Ok(Some(id));
            }
            SoundAct::DeleteAttenuation(id) => {
                let known = self.document.attenuation(id);
                let known = known.ok_or("There is no such attenuation.")?;
                if let Some(user) = self.document.attenuated(id).next() {
                    let name = &known.name;
                    return Err(format!("{name} can't be deleted: {user} uses it."));
                }
                let uses = |scene: &Document| {
                    let objects = scene.objects.iter();
                    let mut sounds = objects.filter_map(|object| object.sound.as_ref());
                    sounds.any(|own| own.shared == Some(id))
                };
                if let Some(scene) = self.scenes.others().find(|scene| uses(scene)) {
                    let (name, scene) = (&known.name, &scene.name);
                    return Err(format!(
                        "{name} can't be deleted: the scene {scene} uses it."
                    ));
                }
                self.document.attenuations.retain(|known| known.id != id);
                self.materials.check(&self.document);
            }
            SoundAct::Share(objects, id) => self.share_attenuation(&objects, id)?,
        }
        Ok(None)
    }

    /// Shows what was just made, as with any other file.
    fn show_sound(&mut self, asset: Asset) {
        if !self.materials.quiet {
            self.choose(asset);
        }
    }

    fn import_sound(&mut self, path: &Path) -> Result<u32, String> {
        let path = absolute(path).map_err(|error| error.to_string())?;
        let length = speakers::open(&path)?.duration().as_secs_f32();
        if let Some(known) = self.document.sounds.iter().find(|known| known.file == path) {
            return Ok(known.id);
        }
        self.say(Level::Info, format!("Imported {}", path.display()));
        let folder = self.seen_asset_folder();
        let folder = folder.filter(|_| !self.materials.quiet);
        let mut new = SoundAsset::of_file(image_name(&path), path, folder);
        new.streams = length > LONG;
        Ok(self.add_sound(new))
    }

    /// Gives it an id and a name of its own.
    pub fn add_sound(&mut self, mut sound: SoundAsset) -> u32 {
        let ids = self.document.sounds.iter().map(|known| known.id);
        sound.id = ids.max().unwrap_or(0) + 1;
        let taken = self.document.sounds.iter().map(|known| known.name.as_str());
        sound.name = free_name(&sound.name, &taken.collect::<Vec<_>>());
        let id = sound.id;
        self.document.sounds.push(Arc::new(sound));
        id
    }

    fn add_attenuation(&mut self, name: &str, settings: Attenuation) -> u32 {
        let all = &self.document.attenuations;
        let id = all.iter().map(|known| known.id).max().unwrap_or(0) + 1;
        let taken: Vec<_> = all.iter().map(|known| known.name.as_str()).collect();
        let folder = self.seen_asset_folder().filter(|_| !self.materials.quiet);
        let new = AttenuationAsset {
            id,
            name: free_name(name, &taken),
            settings,
            folder,
        };
        self.document.attenuations.push(Arc::new(new));
        id
    }

    fn give_sound(&mut self, objects: &[usize], sound: Option<u32>) -> Result<(), String> {
        let known = sound.map(|id| self.document.sound(id).ok_or("There is no such sound."));
        let usual = known.transpose()?.and_then(|sound| sound.attenuation);
        let can = |index: &&usize| {
            let object = self.document.objects.get(**index);
            object.is_some_and(|object| object.shape.can_sound())
        };
        let able: Vec<_> = objects.iter().filter(can).copied().collect();
        if able.is_empty() {
            return Err("The sun, the sky, generators and volumes can't play a sound.".into());
        }
        for index in able {
            let object = &mut self.document.objects[index];
            let own = object.sound.get_or_insert_with(|| ObjectSound {
                shared: usual,
                ..ObjectSound::default()
            });
            own.sound = sound;
        }
        Ok(())
    }

    fn share_attenuation(&mut self, objects: &[usize], id: Option<u32>) -> Result<(), String> {
        if id.is_some_and(|id| self.document.attenuation(id).is_none()) {
            return Err("There is no such attenuation.".into());
        }
        let mut found = false;
        for &index in objects {
            let object = self.document.objects.get_mut(index);
            if let Some(own) = object.and_then(|object| object.sound.as_mut()) {
                own.shared = id;
                found = true;
            }
        }
        found
            .then_some(())
            .ok_or("This object has no sound yet.".into())
    }

    /// The places of the icons of sounds and of lamps that aren't seen in the window, the closest ones last.
    pub fn sound_icons(&self) -> Vec<(usize, Pos2)> {
        let objects = self.document.objects.iter().enumerate();
        let sounds = objects.filter(|(index, object)| {
            let has_icon =
                object.shape == Shape::Sound || object.shape == Shape::Lamp && !object.lamp_visible;
            self.example.is_none() && has_icon && self.is_shown(*index)
        });
        let places = sounds.filter_map(|(index, object)| {
            let place: Vec3 = self.shown_transform(object).w_axis.truncate();
            let far = place.distance(self.camera.position);
            Some((far, (index, self.viewport.project(place)?)))
        });
        let mut places: Vec<_> = places.collect();
        places.sort_by(|(a, _), (b, _)| b.total_cmp(a));
        places.into_iter().map(|(_, icon)| icon).collect()
    }

    /// The sound or lamp whose icon is at a point of the window.
    pub fn sound_at(&self, point: Pos2) -> Option<usize> {
        let icons = self.sound_icons();
        let mut icons = icons.into_iter().rev();
        let found = icons.find(|(_, place)| place.distance(point) < 13.0);
        found.map(|(index, _)| index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speakers::tests::write_tone;

    fn run(editor: &mut Editor, act: SoundAct) {
        editor.commands.push(Command::Sound(act));
        editor.run_commands();
        editor.finish_frame(false);
    }

    #[test]
    fn a_sound_is_imported_given_to_objects_and_kept() {
        let file = write_tone("door_bell.wav", 0.1);
        let mut editor = Editor::new(None, None);
        run(&mut editor, SoundAct::ImportFile(file.clone(), Vec::new()));
        let sound = editor.document.sounds[0].clone();
        assert!(sound.name.ends_with("Door Bell") && !sound.streams);
        assert_eq!(editor.materials.asset, Some(Asset::Sound(sound.id)));
        // The same file is no second sound.
        run(&mut editor, SoundAct::ImportFile(file.clone(), vec![1]));
        assert_eq!(editor.document.sounds.len(), 1);
        let own = editor.document.objects[1].sound.clone().unwrap();
        assert_eq!(own.sound, Some(sound.id));
        run(&mut editor, SoundAct::Delete(sound.id));
        assert!(editor.alert.take().unwrap().contains("Cube plays it"));
        // A shared attenuation starts as it is now.
        let object = editor.document.objects[1].sound.as_mut().unwrap();
        object.attenuation.falloff = 7.0;
        run(&mut editor, SoundAct::NewAttenuation(vec![1]));
        let shared = editor.document.attenuations[0].clone();
        assert_eq!(shared.settings.falloff, 7.0);
        let own = editor.document.objects[1].sound.as_ref().unwrap();
        assert_eq!(own.shared, Some(shared.id));
        run(&mut editor, SoundAct::DeleteAttenuation(shared.id));
        assert!(editor.alert.take().is_some());
        // All of it is in the file, and comes back with undo.
        let text = serde_json::to_string(&editor.document).unwrap();
        assert!(crate::document::Document::parse(&text).unwrap() == editor.document);
        run(&mut editor, SoundAct::Remove(vec![1]));
        run(&mut editor, SoundAct::Delete(sound.id));
        assert!(editor.document.sounds.is_empty());
        editor.commands.push(Command::Undo);
        editor.run_commands();
        assert_eq!(editor.document.sounds.len(), 1);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn several_selected_objects_keep_what_only_one_has() {
        let sound = |volume| {
            let own = ObjectSound {
                volume,
                ..ObjectSound::default()
            };
            Object {
                sound: Some(own),
                ..Object::default()
            }
        };
        let (before, after) = (sound(1.0), sound(0.5));
        let mut without = Object::default();
        without.take_changes(&before, &after);
        assert!(without.sound.is_none());
        // Giving one to all of them leaves out what can't have one.
        without.take_changes(&Object::default(), &after);
        assert_eq!(without.sound, after.sound);
        let mut sun = Object::new(Shape::Sun);
        sun.take_changes(&Object::default(), &after);
        assert!(sun.sound.is_none());
        let mut editor = Editor::new(None, None);
        let file = write_tone("several.wav", 0.1);
        run(&mut editor, SoundAct::ImportFile(file.clone(), vec![1]));
        run(&mut editor, SoundAct::NewAttenuation(vec![0, 1]));
        assert!(editor.alert.is_none());
        // Another one starts with what the shared one has.
        let shared = editor.document.attenuation_mut(1).unwrap();
        shared.settings.falloff = 9.0;
        run(&mut editor, SoundAct::NewAttenuation(vec![1]));
        assert_eq!(editor.document.attenuations[1].settings.falloff, 9.0);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_file_that_is_no_sound_is_refused() {
        let mut editor = Editor::new(None, None);
        run(
            &mut editor,
            SoundAct::ImportFile("nowhere.ogg".into(), Vec::new()),
        );
        assert!(editor.alert.take().unwrap().contains("nowhere.ogg"));
        assert!(editor.document.sounds.is_empty());
    }

    #[test]
    fn the_waveform_is_read_beside_the_editor() {
        let file = write_tone("facts.wav", 0.5);
        let mut facts = SoundFacts::default();
        let known = loop {
            if let Some(known) = facts.get(&file) {
                break known.clone().unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        assert!((known.length - 0.5).abs() < 1e-3);
        assert!(known.peaks.iter().all(|peak| (peak - 0.5).abs() < 0.02));
        // It is read again once it has changed, but not looked at in every frame.
        std::fs::write(&file, "no sound any more").unwrap();
        let later = SystemTime::now() + Duration::from_secs(60);
        let changed = std::fs::File::options().write(true).open(&file).unwrap();
        changed.set_modified(later).unwrap();
        assert!(facts.get(&file).unwrap().is_ok());
        let wait = || std::thread::sleep(Duration::from_millis(1));
        facts.files.get_mut(&file).unwrap().looked -= LOOKS;
        while facts.get(&file).is_none() {
            wait();
        }
        assert!(facts.get(&file).unwrap().is_err());
        std::fs::remove_file(file).unwrap();
    }
}
