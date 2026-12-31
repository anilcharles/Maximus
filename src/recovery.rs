//! Copies of unsaved work, so that it isn't lost if Maximus or the computer stops.
//!
//! Each running Maximus writes to a file of its own, and holds a lock on the file next to it. The
//! system lets go of the lock however the program ends, so a copy that nobody holds is left over.

use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime},
};

use crate::document::Document;

/// How much work can be lost.
const EVERY: Duration = Duration::from_secs(20);

/// Work that was not saved when an earlier Maximus stopped.
pub struct Leftover {
    /// A scene like any other.
    pub scene: PathBuf,
    /// The file that it was opened from or saved in before.
    pub path: Option<PathBuf>,
    pub changed: SystemTime,
    /// Held, so that no other Maximus offers it too.
    lock: File,
}

impl Leftover {
    pub fn name(&self) -> String {
        let name = self.path.as_deref().and_then(Path::file_stem);
        name.map_or("Untitled".into(), |name| name.to_string_lossy().into())
    }

    /// The scene's own file, unless it is gone or was saved again since.
    pub fn home(&self) -> Option<PathBuf> {
        let path = self.path.as_ref()?;
        let saved = path.metadata().and_then(|file| file.modified()).ok()?;
        (saved <= self.changed).then(|| path.clone())
    }

    fn remove(self) {
        remove_all(&self.scene, self.lock);
    }
}

pub struct Recovery {
    /// Nothing if this computer has no place for it.
    folder: Option<PathBuf>,
    pub found: Vec<Leftover>,
    /// The file for this Maximus, and its lock.
    own: Option<(PathBuf, File)>,
    /// What the file has, or will have soon.
    written: Option<Document>,
    writing: Option<JoinHandle<Result<(), String>>>,
    next: Instant,
    has_failed: bool,
    /// The person has decided about everything, and Maximus closes.
    is_over: bool,
}

impl Recovery {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            found: folder.as_deref().map(leftovers).unwrap_or_default(),
            folder,
            own: None,
            written: None,
            writing: None,
            next: Instant::now() + EVERY,
            has_failed: false,
            is_over: false,
        }
    }

    /// Whether it is time to look for changes again.
    pub fn is_due(&mut self) -> bool {
        let is_free = self.writing.as_ref().is_none_or(JoinHandle::is_finished);
        let is_due =
            !self.is_over && self.folder.is_some() && is_free && Instant::now() >= self.next;
        if is_due {
            self.next = Instant::now() + EVERY;
        }
        is_due
    }

    /// Writes a copy while the editor goes on. `scene` has to have its view. Returns what went wrong
    /// the last time, but only once.
    pub fn write(&mut self, scene: Document, path: Option<&Path>) -> Result<(), String> {
        let before = self.finish();
        // Turning the view alone is not worth a new copy.
        let is_same = |old: &Document| {
            let mut old = old.clone();
            old.view = scene.view;
            old == scene
        };
        let begun = match &self.written {
            Some(written) if is_same(written) => Ok(()),
            _ => self.begin(scene, path),
        };
        let result = before.and(begun);
        let is_new = result.is_err() && !self.has_failed;
        self.has_failed = result.is_err();
        if is_new { result } else { Ok(()) }
    }

    fn begin(&mut self, scene: Document, path: Option<&Path>) -> Result<(), String> {
        let Some(folder) = &self.folder else {
            return Ok(());
        };
        let failed = |error: std::io::Error| error.to_string();
        if self.own.is_none() {
            fs::create_dir_all(folder).map_err(failed)?;
            let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
            let now = now.map_or(0, |passed| passed.as_nanos());
            let file = folder.join(format!("{}-{now}.json", std::process::id()));
            let lock = open_lock(&file.with_extension("lock"), true).map_err(failed)?;
            if let Err(error) = lock.try_lock() {
                drop(lock);
                remove(&file.with_extension("lock"));
                return Err(error.to_string());
            }
            self.own = Some((file, lock));
        }
        if let Some((file, lock)) = &mut self.own {
            let path = path.map(|path| std::path::absolute(path).unwrap_or_else(|_| path.into()));
            let text = serde_json::to_string(&path).map_err(|error| error.to_string())?;
            lock.set_len(0)
                .and_then(|()| lock.rewind())
                .and_then(|()| lock.write_all(text.as_bytes()))
                .map_err(failed)?;
            self.written = Some(scene.clone());
            let file = file.clone();
            // A large scene takes longer than a frame.
            let write = move || scene.save(&file).map(|_| ());
            self.writing = Some(std::thread::spawn(write));
        }
        Ok(())
    }

    /// Waits until the copy is written.
    pub fn finish(&mut self) -> Result<(), String> {
        let Some(writing) = self.writing.take() else {
            return Ok(());
        };
        let result = writing
            .join()
            .unwrap_or_else(|_| Err("it stopped unexpectedly".into()));
        if result.is_err() {
            // Or it would seem to be there.
            self.written = None;
        }
        result
    }

    /// The work was saved, or the person doesn't want it.
    pub fn forget(&mut self) {
        // It would write the file again.
        let _ = self.finish();
        self.written = None;
        if let Some((file, lock)) = self.own.take() {
            remove_all(&file, lock);
        }
    }

    /// The same when Maximus closes. Nothing is written after that.
    pub fn close(&mut self) {
        self.forget();
        self.is_over = true;
    }

    pub fn is_over(&self) -> bool {
        self.is_over
    }

    pub fn has_copy(&self) -> bool {
        // Also an older one, if the last could not be written.
        self.own.is_some()
    }

    pub fn leftover(&self, scene: &Path) -> Option<&Leftover> {
        self.found.iter().find(|found| found.scene == scene)
    }

    /// Deletes work from before.
    pub fn remove(&mut self, scene: &Path) {
        if let Some(index) = self.found.iter().position(|found| found.scene == scene) {
            self.found.remove(index).remove();
        }
    }
}

fn open_lock(path: &Path, create: bool) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(create)
        .open(path)
}

/// A copy with its lock, and what is left of one that was never finished.
fn remove_all(scene: &Path, lock: File) {
    remove(scene);
    remove(&scene.with_extension("json.part"));
    drop(lock);
    remove(&scene.with_extension("lock"));
}

fn remove(path: &Path) {
    if let Err(error) = fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not delete {}: {error}", path.display());
    }
}

/// What nobody holds any more, the newest first.
fn leftovers(folder: &Path) -> Vec<Leftover> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let files = files.map(|file| file.path());
    let locks = files.filter(|path| path.extension().is_some_and(|ending| ending == "lock"));
    let mut found: Vec<_> = locks
        .filter_map(|path| {
            let mut lock = open_lock(&path, false).ok()?;
            lock.try_lock().ok()?;
            let scene = path.with_extension("json");
            let Ok(changed) = scene.metadata().and_then(|file| file.modified()) else {
                // It stopped before the first copy was finished. A new lock can be of one that is
                // just starting.
                let made = lock.metadata().and_then(|file| file.modified()).ok()?;
                if made.elapsed().is_ok_and(|passed| passed > EVERY) {
                    remove_all(&scene, lock);
                }
                return None;
            };
            let mut text = String::new();
            let read = lock.read_to_string(&mut text);
            let path = read.ok().and_then(|_| serde_json::from_str(&text).ok());
            Some(Leftover {
                scene,
                path: path.flatten(),
                changed,
                lock,
            })
        })
        .collect();
    found.sort_by_key(|found| std::cmp::Reverse(found.changed));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        document::{Object, Shape},
        editor::{Command, Editor},
    };

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("maximus-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn start(folder: &Path) -> Editor {
        Editor::new(None, Some(folder.join("preferences.json")))
    }

    fn change(editor: &mut Editor, name: &str) {
        let mut object = Object::new(Shape::Cube);
        object.name = name.into();
        editor.add(vec![object]);
        editor.keep_step();
    }

    #[test]
    fn unsaved_work_comes_back_after_a_crash() {
        let folder = folder("recovery");
        let file = folder.join("Castle.json");
        let mut editor = start(&folder);
        editor.save_file(file.clone()).unwrap();
        change(&mut editor, "Tower");
        editor.keep_before_exit();
        // Another Maximus is still using it.
        assert!(start(&folder).recovery.found.is_empty());
        let lost = editor.document.clone();
        drop(editor);

        let mut editor = start(&folder);
        let [found] = &editor.recovery.found[..] else {
            panic!("nothing was found");
        };
        assert_eq!(found.name(), "Castle");
        let scene = found.scene.clone();
        editor.commands.push(Command::Recover(scene.clone()));
        editor.run_commands();
        assert!(editor.document.looks_like(&lost) && editor.is_unsaved());
        assert_eq!(editor.path(), Some(&*file));
        assert!(editor.recovery.found.is_empty() && !scene.exists());
        // It is safe again before it is saved.
        drop(editor);
        let mut editor = start(&folder);
        let scene = editor.recovery.found[0].scene.clone();
        editor.recover(&scene).unwrap();
        editor.save_file(file).unwrap();
        drop(editor);
        assert!(start(&folder).recovery.found.is_empty());
        assert_eq!(fs::read_dir(folder.join("recovery")).unwrap().count(), 0);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_that_was_saved_since_is_not_replaced() {
        let folder = folder("recovery-newer");
        let file = folder.join("Castle.json");
        let mut editor = start(&folder);
        editor.save_file(file.clone()).unwrap();
        change(&mut editor, "Tower");
        editor.keep_before_exit();
        drop(editor);
        let later = SystemTime::now() + Duration::from_secs(60);
        let saved = File::options().write(true).open(&file).unwrap();
        saved.set_modified(later).unwrap();
        let mut editor = start(&folder);
        let scene = editor.recovery.found[0].scene.clone();
        editor.recover(&scene).unwrap();
        assert!(editor.path().is_none() && editor.is_unsaved());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_the_person_gives_up_is_not_offered() {
        let folder = folder("recovery-given-up");
        let mut editor = start(&folder);
        change(&mut editor, "Tower");
        editor.keep_before_exit();
        editor.commands.push(Command::Quit);
        editor.run_commands();
        editor.answer(false);
        // The window closes after that, and nothing is written on the way.
        editor.recovery.next = Instant::now();
        editor.keep_unsaved();
        editor.keep_before_exit();
        drop(editor);
        assert!(start(&folder).recovery.found.is_empty());

        let mut editor = start(&folder);
        change(&mut editor, "Tower");
        editor.keep_before_exit();
        drop(editor);
        let mut editor = start(&folder);
        editor.show_start = true;
        let scene = editor.recovery.found[0].scene.clone();
        editor.commands.push(Command::DropRecovered(scene));
        editor.run_commands();
        drop(editor);
        assert!(start(&folder).recovery.found.is_empty());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_broken_copy_is_kept() {
        let folder = folder("recovery-broken");
        let mut editor = start(&folder);
        change(&mut editor, "Tower");
        editor.keep_before_exit();
        drop(editor);
        let mut editor = start(&folder);
        let scene = editor.recovery.found[0].scene.clone();
        fs::write(&scene, "{").unwrap();
        assert!(editor.recover(&scene).is_err());
        assert!(scene.exists() && editor.recovery.found.len() == 1);
        fs::remove_dir_all(folder).unwrap();
    }
}
