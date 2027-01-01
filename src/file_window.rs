//! The system's windows to choose a file. The editor goes on drawing while one is open.

use std::{
    future::Future,
    path::PathBuf,
    pin::Pin,
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

use rfd::{AsyncFileDialog, FileHandle};

use crate::{
    code_editor::{CODE_FILES, CodeAct},
    editor::{Command, Editor, Request},
    editor_windows::short,
    file_assets::FileKind,
    material_editor::{Act, IMAGE_FILES},
    pictures::{clean, full_path},
    project_file::{ENDING, OLD_ENDING, with_ending},
    sound_editor::SoundAct,
    sounds::SOUND_FILES,
};

/// Names and endings of files.
const SCENES: (&str, &[&str]) = ("Maximus project", &[ENDING, OLD_ENDING]);
const MODELS: (&str, &[&str]) = ("3D model", &["gltf", "glb", "fbx"]);
const PICTURES: (&str, &[&str]) = ("PNG picture", &["png"]);
const SKIES: (&str, &[&str]) = ("HDRI", &["hdr", "exr"]);

/// What the file is for.
#[derive(Clone, PartialEq, Debug)]
pub enum Purpose {
    Open,
    /// Something for the assets.
    Import(FileKind),
    /// Animations for the selected characters.
    Animations,
    /// An HDRI for the sky.
    Hdri,
    /// And what comes after saving, if it was asked for because of unsaved changes.
    Save(Option<Box<Command>>),
    /// The folder for pictures.
    Folder,
    /// The folder for a new project.
    ProjectFolder,
    /// Another copy of this picture.
    Copy(PathBuf),
    /// An image for the materials, and the node that asked for it.
    Image(Option<(u32, u32)>),
    /// A file with code.
    Code,
    /// A sound, and the objects that should play it.
    Sound(Vec<usize>),
}

pub struct FileWindow {
    purpose: Purpose,
    answer: Pin<Box<dyn Future<Output = Option<PathBuf>>>>,
    opened: Instant,
    /// How long it was open when it was looked at last.
    known: Duration,
}

impl FileWindow {
    pub fn title(&self) -> &'static str {
        match self.purpose {
            Purpose::Folder | Purpose::ProjectFolder => "Choose a folder",
            _ => "Choose a file",
        }
    }
}

impl Editor {
    /// Shows the system's window to choose a file. `check_file_window` goes on when it closes.
    pub fn ask_for_file(&mut self, purpose: Purpose) {
        let (name, endings) = match purpose {
            Purpose::Import(FileKind::Model) | Purpose::Animations => MODELS,
            Purpose::Import(FileKind::Hdri) | Purpose::Hdri => SKIES,
            Purpose::Copy(_) => PICTURES,
            Purpose::Image(_) => IMAGE_FILES,
            Purpose::Code => CODE_FILES,
            Purpose::Sound(_) => SOUND_FILES,
            Purpose::Open | Purpose::Save(_) => SCENES,
            Purpose::Folder | Purpose::ProjectFolder => SCENES,
        };
        let mut dialog = AsyncFileDialog::new();
        if !matches!(purpose, Purpose::Folder | Purpose::ProjectFolder) {
            dialog = dialog.add_filter(name, endings);
        }
        if let Some(window) = &self.window {
            dialog = dialog.set_parent(window);
        }
        let path = |file: Option<FileHandle>| file.map(|file| file.path().to_path_buf());
        match &purpose {
            Purpose::Open
            | Purpose::Import(_)
            | Purpose::Animations
            | Purpose::Hdri
            | Purpose::Image(_)
            | Purpose::Code
            | Purpose::Sound(_) => {
                let answer = dialog.pick_file();
                self.wait_for_file(purpose, async move { path(answer.await) });
            }
            Purpose::Save(_) => {
                let name = clean(&self.name());
                let answer = dialog.set_file_name(format!("{name}.{ENDING}")).save_file();
                self.wait_for_file(purpose, async move { path(answer.await) });
            }
            Purpose::Folder | Purpose::ProjectFolder => {
                let typed = self.new_project.as_ref().map(|new| full_path(&new.folder));
                let start = match typed {
                    Some(typed) if purpose == Purpose::ProjectFolder => typed,
                    _ => self.pictures.output.folder(),
                };
                if start.is_dir() {
                    dialog = dialog.set_directory(start);
                }
                let answer = dialog.pick_folder();
                self.wait_for_file(purpose, async move { path(answer.await) });
            }
            Purpose::Copy(picture) => {
                let name = picture.file_name().unwrap_or_default().to_string_lossy();
                let answer = dialog.set_file_name(name).save_file();
                self.wait_for_file(purpose, async move { path(answer.await) });
            }
        }
    }

    fn wait_for_file(
        &mut self,
        purpose: Purpose,
        answer: impl Future<Output = Option<PathBuf>> + 'static,
    ) {
        self.file_window = Some(FileWindow {
            purpose,
            answer: Box::pin(answer),
            opened: Instant::now(),
            known: Duration::ZERO,
        });
    }

    /// Does what the file was chosen for, once it is. Call for every frame.
    pub fn check_file_window(&mut self) -> Option<Request> {
        let window = self.file_window.as_mut()?;
        // Nothing has to wake the editor, because it looks again in the next frame.
        let context = &mut Context::from_waker(Waker::noop());
        let Poll::Ready(path) = window.answer.as_mut().poll(context) else {
            window.known = window.opened.elapsed();
            return None;
        };
        // On Linux it comes from another program, and a missing one looks like a "no". Nobody
        // says no this fast, and the first try takes the longest, about 300 ms.
        let missing = path.is_none() && window.known < Duration::from_millis(400);
        let purpose = self.file_window.take()?.purpose;
        if cfg!(target_os = "linux") && missing {
            let text = "The window to choose a file could not be opened. Install zenity, or \
                        xdg-desktop-portal with the part for your desktop, and try again.";
            self.fail(text.into());
        }
        let path = path?;
        match purpose {
            Purpose::Open => self.run_now(Command::OpenFile(path)),
            Purpose::Import(_) => self.run_now(Command::ImportFile(path)),
            Purpose::Animations => self.run_now(Command::AddAnimations(path)),
            Purpose::Hdri => self.run_now(Command::SetHdri(path)),
            Purpose::Image(node) => self.run_now(Command::Material(Act::ImportChosen(path, node))),
            Purpose::Code => self.run_now(Command::Code(CodeAct::ImportFile(path))),
            Purpose::Sound(objects) => {
                self.run_now(Command::Sound(SoundAct::ImportFile(path, objects)))
            }
            Purpose::Folder => {
                self.pictures.output.folder = short(&path);
                None
            }
            Purpose::ProjectFolder => {
                if let Some(new) = &mut self.new_project {
                    new.folder = short(&path);
                    new.focus = true;
                }
                None
            }
            Purpose::Copy(picture) => {
                self.save_copy(&picture, &path);
                None
            }
            Purpose::Save(next) => {
                let chosen = path;
                let path = with_ending(&chosen);
                // The system only asked about replacing the name that was typed.
                if path != chosen && path.exists() {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let text = format!(
                        "{name} already exists, so nothing was saved. To replace it, choose it \
                         with its full name."
                    );
                    self.fail(text);
                    return None;
                }
                self.save_or_say(path).then_some(())?;
                self.run_now(*next?)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Shape;
    use std::future::{pending, ready};

    fn changed_editor() -> Editor {
        let mut editor = Editor::new(None, None);
        editor.show_start = false;
        editor.commands.push(Command::Add(Shape::Cube, None));
        editor.run_commands();
        editor.finish_frame(false);
        editor
    }

    #[test]
    fn nothing_changes_while_a_file_window_is_open() {
        let mut editor = changed_editor();
        editor.wait_for_file(Purpose::Open, pending());
        assert!(editor.check_file_window().is_none() && editor.is_asking());
        let before = editor.document.clone();
        editor.commands.push(Command::Undo);
        editor.commands.push(Command::Quit);
        assert!(editor.run_commands().is_empty());
        assert!(editor.document == before && editor.waiting.is_none());
        // It can be given up.
        editor.file_window = None;
        editor.commands.push(Command::Undo);
        editor.run_commands();
        assert!(editor.document != before);
    }

    #[test]
    fn a_picture_is_copied_and_a_folder_chosen() {
        let mut editor = changed_editor();
        let folder = std::env::temp_dir().join(format!("maximus-copy-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (from, to) = (folder.join("a.png"), folder.join("b.png"));
        std::fs::write(&from, "picture").unwrap();
        editor.wait_for_file(Purpose::Copy(from), ready(Some(to.clone())));
        assert!(editor.check_file_window().is_none());
        assert_eq!(std::fs::read(&to).unwrap(), b"picture");
        editor.wait_for_file(Purpose::Folder, ready(Some(folder.clone())));
        editor.check_file_window();
        assert_eq!(editor.pictures.output.folder(), folder);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_new_scene_is_saved_before_it_is_left() {
        let folder = std::env::temp_dir().join(format!("maximus-file-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("level.maximus");
        let mut editor = changed_editor();
        let quit = || Purpose::Save(Some(Box::new(Command::Quit)));
        // Without a file, it stays open.
        editor.wait_for_file(quit(), ready(None));
        assert!(editor.check_file_window().is_none() && editor.is_unsaved());
        editor.alert = None;
        // The ending is added, and then it quits.
        editor.wait_for_file(quit(), ready(Some(folder.join("level"))));
        assert!(matches!(editor.check_file_window(), Some(Request::Quit)));
        assert!(path.exists() && !editor.is_unsaved() && !editor.is_asking());
        // It never replaces a file that the system didn't ask about.
        editor.wait_for_file(quit(), ready(Some(folder.join("level"))));
        assert!(editor.check_file_window().is_none() && editor.alert.is_some());
        editor.alert = None;
        editor.wait_for_file(Purpose::Open, ready(Some(path)));
        editor.check_file_window();
        assert!(editor.alert.is_none() && editor.name() == "level");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
