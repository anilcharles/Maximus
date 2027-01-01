//! Demos that are too large to come with Maximus. They are downloaded when a person wants to see
//! one, and kept for the next time.
//!
//! A demo is a folder with a scene, its models and its images, packed into one file of a release
//! that has nothing else. The checksum is in the program, so nothing else is ever unpacked.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
};

use crate::update::{self, Problem};

/// The scene in the folder of a demo.
const SCENE: &str = "v8.json";

/// The demo. A changed one gets a new release, because older versions of Maximus know this one.
pub const V8: Demo = Demo {
    id: "v8",
    about: "An engine in a photo studio",
    release: "demo-v8-1",
    file: "maximus-demo-v8.tar.gz",
    size: 111_262_066,
    sha256: "ea3b8cd19a8f8dfaca780feb5b32a203ca7edbffb6ac77ff0feae2daa056124d",
};

/// A demo, and where it is downloaded from.
pub struct Demo {
    pub id: &'static str,
    pub about: &'static str,
    release: &'static str,
    file: &'static str,
    /// Of the download, in bytes.
    pub size: u64,
    sha256: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Absent,
    Loading,
    /// It is compared with its checksum and unpacked.
    Checking,
    Here,
}

enum Event {
    Checking,
    Done(Result<(), Problem>),
}

/// The demo on this computer.
pub struct Demos {
    pub state: State,
    /// Where demos are kept. Nothing can be downloaded without it.
    folder: Option<PathBuf>,
    loaded: Arc<AtomicU64>,
    given_up: Arc<AtomicBool>,
    /// Held while a try unpacks. One that was given up can take seconds to notice, and the next must
    /// not unpack to the same folder before it is done.
    unpacking: Arc<Mutex<()>>,
    events: Option<mpsc::Receiver<Event>>,
}

impl Demos {
    /// `preferences_file` is what Maximus remembers. Tests have none.
    pub fn new(preferences_file: Option<&Path>) -> Self {
        let folder = preferences_file.and_then(Path::parent);
        let mut demos = Self {
            state: State::Absent,
            folder: folder.map(|folder| folder.join("demos")),
            loaded: Arc::default(),
            given_up: Arc::default(),
            unpacking: Arc::default(),
            events: None,
        };
        if demos.scene().is_some() {
            demos.state = State::Here;
        }
        demos
    }

    /// The file of its scene, if it was downloaded.
    pub fn scene(&self) -> Option<PathBuf> {
        let scene = self.folder.as_ref()?.join(V8.release).join(SCENE);
        scene.is_file().then_some(scene)
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.state, State::Loading | State::Checking)
    }

    /// How much of the download is here, from 0 to 1.
    pub fn part(&self) -> f32 {
        self.loaded.load(Ordering::Relaxed) as f32 / V8.size as f32
    }

    /// Downloads it, or goes on where the last try stopped.
    pub fn load(&mut self) -> Result<(), &'static str> {
        let folder = self.folder.clone();
        let folder = folder.ok_or("This computer has no place to keep the demo.")?;
        let (sender, events) = mpsc::channel();
        self.events = Some(events);
        self.state = State::Loading;
        // Another try that was given up must not notice this one.
        self.given_up = Arc::default();
        self.loaded = Arc::default();
        let (loaded, given_up) = (self.loaded.clone(), self.given_up.clone());
        let unpacking = self.unpacking.clone();
        std::thread::spawn(move || {
            let url = update::file_of_release(V8.release, V8.file);
            let file = folder.join(format!("{}.tar.gz", V8.release));
            let result = update::download(&url, &file, V8.size, &loaded, &given_up);
            let result = result.and_then(|()| {
                let _ = sender.send(Event::Checking);
                let _only = unpacking.lock().unwrap_or_else(PoisonError::into_inner);
                unpack(&V8, &file, &folder, &given_up)
            });
            let _ = sender.send(Event::Done(result));
        });
        Ok(())
    }

    /// Stops the download. What is there stays for the next time.
    pub fn cancel(&mut self) {
        self.given_up.store(true, Ordering::Relaxed);
        self.events = None;
        self.state = State::Absent;
    }

    /// Call once for each frame. Returns how a download ended.
    pub fn go_on(&mut self) -> Option<Result<(), String>> {
        match self.events.as_ref()?.try_recv() {
            Ok(Event::Checking) => {
                self.state = State::Checking;
                None
            }
            Ok(Event::Done(result)) => {
                self.events = None;
                self.state = match result {
                    Ok(()) => State::Here,
                    Err(_) => State::Absent,
                };
                Some(result.map_err(|problem| explain(&problem)))
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.cancel();
                Some(Err("The download of the demo stopped.".into()))
            }
        }
    }
}

fn explain(problem: &Problem) -> String {
    let why = match problem {
        Problem::NotGenuine => "it is not the file that it should be. Try again",
        Problem::NoSpace => "the disk is full",
        Problem::NotAllowed(folder) => {
            return format!("Maximus may not write to {}.", folder.display());
        }
        Problem::Other(error) => error,
        _ => "the download broke off. Click it again to go on",
    };
    format!("The demo could not be downloaded: {why}.")
}

/// Puts the demo in its folder, if the download is what it should be.
fn unpack(demo: &Demo, file: &Path, folder: &Path, given_up: &AtomicBool) -> Result<(), Problem> {
    let failed = |error: io::Error| Problem::of(&error, folder);
    // It may have been given up while it waited for an earlier try.
    if given_up.load(Ordering::Relaxed) {
        return Err(Problem::Stopped);
    }
    let place = folder.join(demo.release);
    let bytes = match fs::read(file) {
        // An earlier try was stopped too late, and has put it there.
        Err(error) if error.kind() == io::ErrorKind::NotFound && place.join(SCENE).exists() => {
            return Ok(());
        }
        bytes => bytes.map_err(failed)?,
    };
    if bytes.len() as u64 != demo.size || update::sha256(&bytes) != demo.sha256 {
        let _ = fs::remove_file(file);
        return Err(Problem::NotGenuine);
    }
    let part = folder.join(format!("{}.part", demo.release));
    if part.exists() {
        fs::remove_dir_all(&part).map_err(failed)?;
    }
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(&bytes[..]));
    archive.unpack(&part).map_err(failed)?;
    if given_up.load(Ordering::Relaxed) {
        return Err(Problem::Stopped);
    }
    // Never leaves half a demo behind.
    if place.exists() {
        fs::remove_dir_all(&place).map_err(failed)?;
    }
    fs::rename(&part, &place).map_err(failed)?;
    let _ = fs::remove_file(file);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A demo with an empty scene, and the file that it would be downloaded as.
    fn packed(folder: &Path) -> (Demo, PathBuf) {
        let mut archive = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        let mut header = tar::Header::new_ustar();
        header.set_size(2);
        header.set_mode(0o644);
        archive.append_data(&mut header, SCENE, &b"{}"[..]).unwrap();
        let bytes = archive.into_inner().unwrap().finish().unwrap();
        let file = folder.join("demo.tar.gz");
        fs::write(&file, &bytes).unwrap();
        let sha256 = update::sha256(&bytes).leak();
        let size = bytes.len() as u64;
        (Demo { size, sha256, ..V8 }, file)
    }

    #[test]
    fn a_download_becomes_a_scene() {
        let home = std::env::temp_dir().join(format!("maximus-demo-{}", std::process::id()));
        let preferences = home.join("preferences.json");
        let mut demos = Demos::new(Some(&preferences));
        let folder = demos.folder.clone().unwrap();
        fs::create_dir_all(&folder).unwrap();
        assert!(demos.state == State::Absent && demos.scene().is_none());

        // Something else is thrown away, and nothing of it is unpacked.
        let (demo, file) = packed(&folder);
        fs::write(&file, "something else").unwrap();
        let go_on = AtomicBool::new(false);
        let result = unpack(&demo, &file, &folder, &go_on);
        assert_eq!(result, Err(Problem::NotGenuine));
        assert!(!file.exists() && demos.scene().is_none());

        // One that was given up before its turn leaves everything to the next.
        let (demo, file) = packed(&folder);
        let part = folder.join(format!("{}.part", demo.release));
        let result = unpack(&demo, &file, &folder, &AtomicBool::new(true));
        assert_eq!(result, Err(Problem::Stopped));
        assert!(file.exists() && !part.exists());

        unpack(&demo, &file, &folder, &go_on).unwrap();
        assert!(!file.exists() && demos.scene().is_some());
        // The next try waited until this one was done.
        unpack(&demo, &file, &folder, &go_on).unwrap();
        demos = Demos::new(Some(&preferences));
        assert_eq!(demos.state, State::Here);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn nothing_is_downloaded_without_a_place_for_it() {
        let mut demos = Demos::new(None);
        assert!(demos.load().is_err() && !demos.is_busy());
    }
}
