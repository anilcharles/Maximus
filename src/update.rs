//! Finds new versions of Maximus, downloads them and checks that they are genuine.
//!
//! Every release has a file that lists its downloads with their checksums, and is signed with a
//! key that only the release workflow has. The other half of that key is in the program. Nothing
//! that was downloaded runs or replaces something before both were checked. install.rs does the
//! rest, and update_ui.rs shows it.

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use aws_lc_rs::{digest, signature};
use base64::{Engine as _, engine::general_purpose::STANDARD};

use serde::Deserialize;

use crate::{
    install::{self, After, Order, Plan, Program},
    preferences::Preferences,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Where the releases are. Another place and key can only be chosen when Maximus is built, to
/// test updates.
const RELEASES: &str = match option_env!("MAXIMUS_UPDATE_FROM") {
    Some(place) => place,
    None => "https://github.com/anilcharles/Maximus/releases",
};
/// The public keys, one in each line. During a change of keys there are two.
const KEYS: &str = match option_env!("MAXIMUS_UPDATE_KEY") {
    Some(key) => key,
    None => include_str!("../assets/update-key.pub"),
};
/// The list of a release. .github/update_list.py writes it.
const LIST: &str = "maximus-update.txt";
/// What a signature is for, so that one for something else is not taken.
const PURPOSE: &str = "maximus-update";
const DAY: u64 = 24 * 60 * 60;

/// The name of the download for this computer.
const DOWNLOAD: Option<&str> = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("macos-arm64")
} else if cfg!(all(windows, target_arch = "x86_64")) {
    Some("windows-x64")
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("linux-x64")
} else {
    None
};

/// What is new, under a title such as "New" or "Fixed".
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct Notes {
    pub title: String,
    pub items: Vec<String>,
}

#[derive(Clone, PartialEq, Debug, Deserialize)]
struct Package {
    name: String,
    size: u64,
    sha256: String,
}

/// A version that can be installed.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct Release {
    pub version: String,
    /// Such as 28 December 2026.
    pub date: String,
    pub notes: Vec<Notes>,
    /// The newest version of scene files that it writes.
    pub scenes: u32,
    files: HashMap<String, Package>,
}

impl Release {
    fn package(&self) -> Option<&Package> {
        self.files.get(DOWNLOAD?)
    }

    pub fn size(&self) -> u64 {
        self.package().map_or(0, |package| package.size)
    }

    pub fn page(&self) -> String {
        format!("{RELEASES}/tag/v{}", self.version)
    }
}

/// Why an update stopped. The installed version is never changed by any of these.
#[derive(Clone, PartialEq, Debug)]
pub enum Problem {
    /// The list of the newest release can't be read.
    Offline,
    /// The list is not signed by Maximus.
    UnknownList,
    /// The download broke off.
    Stopped,
    /// The download is not what the list says.
    NotGenuine,
    NotAllowed(PathBuf),
    NoSpace,
    /// The new version doesn't run on this computer.
    DoesNotRun,
    Other(String),
}

impl Problem {
    pub fn of(error: &io::Error, folder: &Path) -> Self {
        match error.kind() {
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                Self::NotAllowed(folder.into())
            }
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::NoSpace,
            _ => Self::Other(error.to_string()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// Nothing newer is known.
    Newest,
    /// A new version is out.
    Out,
    Loading,
    Checking,
    /// It only has to be put in place.
    Ready,
    /// The person chose to have it installed when they quit.
    WhenQuit,
}

/// What another thread tells.
enum Event {
    Found(Option<Box<Release>>, String),
    NotFound(Problem),
    Checking,
    Ready,
    Failed(Problem),
}

/// The window about updates.
#[derive(Clone, PartialEq, Debug)]
pub enum Window {
    /// The new version, and how far it is.
    Update,
    Asking,
    Newest,
    /// What is new in the version that was just installed.
    News,
    DidNotStart(String),
    GoBack(String),
    /// A scene needs a newer Maximus.
    NewerScene(String),
}

/// A small message in the corner.
#[derive(Clone, PartialEq, Debug)]
pub enum Message {
    Updated,
    WentBack,
    /// A scene was saved in a new format, and its file from before is kept.
    Kept {
        scene: String,
        copy: PathBuf,
    },
}

pub struct Updates {
    pub state: State,
    pub release: Option<Release>,
    pub problem: Option<Problem>,
    pub window: Option<Window>,
    pub message: Option<Message>,
    /// The person has looked at the new version.
    pub seen: bool,
    /// A check that was asked for is running.
    pub asking: bool,
    /// What a check in the settings found, if that is not a new version.
    pub result: Option<&'static str>,
    /// Remembered for the next time.
    pub automatic: bool,
    pub skipped: Option<String>,
    pub last_check: Option<u64>,
    /// The release of this version, for its news.
    pub news: Option<Release>,
    /// The version that can be gone back to.
    pub before: Option<String>,
    /// What to do once the window is closed.
    pub order: Option<Order>,
    program: Option<Program>,
    /// Where downloads and the last list are. Nothing works without it.
    folder: Option<PathBuf>,
    loaded: Arc<AtomicU64>,
    /// Tells a download that nobody waits for it.
    given_up: Arc<AtomicBool>,
    events: Option<mpsc::Receiver<Event>>,
    /// When the last check that nobody asked for failed, not to try again all the time.
    failed_check: Option<u64>,
    drawn: u32,
}

impl Updates {
    /// `preferences_file` is what Maximus remembers. Tests have none, and never ask for updates.
    pub fn new(preferences: &Preferences, preferences_file: Option<&Path>) -> Self {
        let folder = preferences_file.and_then(Path::parent);
        let folder = folder.map(|folder| folder.join("updates"));
        let known = folder.as_deref().and_then(known_release);
        let news = known.clone().filter(|release| release.version == VERSION);
        let mut updates = Self {
            state: State::Newest,
            release: None,
            problem: None,
            window: None,
            message: None,
            seen: false,
            asking: false,
            result: None,
            automatic: !preferences.no_update_checks,
            skipped: preferences.skipped_version.clone(),
            last_check: preferences.last_update_check,
            news,
            before: None,
            order: None,
            program: folder.as_ref().and_then(|_| Program::this()),
            folder,
            loaded: Arc::default(),
            given_up: Arc::default(),
            events: None,
            failed_check: None,
            drawn: 0,
        };
        updates.found(known);
        if let Some(program) = &updates.program {
            program.clean_up();
            updates.before = program.version_before().filter(|_| is_release());
        }
        match After::this_start().filter(|_| updates.folder.is_some()) {
            Some(After::DidNotStart(version)) => {
                updates.window = Some(Window::DidNotStart(version));
            }
            Some(After::CouldNotReplace) => {
                let folder = updates.program.as_ref().map(|program| program.folder());
                updates.problem = Some(Problem::NotAllowed(folder.unwrap_or(Path::new("")).into()));
                updates.window = Some(Window::Update);
            }
            Some(After::WentBack) => updates.message = Some(Message::WentBack),
            None => {}
        }
        updates
    }

    fn found(&mut self, release: Option<Release>) {
        self.release = release.filter(|release| {
            let is_mine = DOWNLOAD.is_none() || release.package().is_some();
            is_mine && is_newer(&release.version, VERSION)
        });
        self.state = match self.release {
            Some(_) => State::Out,
            None => State::Newest,
        };
    }

    pub fn is_skipped(&self) -> bool {
        let release = self.release.as_ref();
        release.is_some_and(|release| self.skipped.as_deref() == Some(release.version.as_str()))
    }

    /// The part of the download that is here, in bytes.
    pub fn loaded(&self) -> u64 {
        self.loaded.load(Ordering::Relaxed)
    }

    /// The new version, or nothing.
    pub fn version(&self) -> &str {
        self.release.as_ref().map_or("", |release| &release.version)
    }

    /// Call once for each frame, with whether it could be drawn. Returns what the console should
    /// say.
    pub fn go_on(&mut self, works: bool) -> Option<String> {
        self.drawn = self.drawn.saturating_add(works.into());
        // The first ones may still wait for the graphics card.
        if works
            && self.drawn == 3
            && is_release()
            && let (Some(folder), Some(program)) = (&self.folder, &self.program)
            && let Some(from) = install::started(program, folder, VERSION)
        {
            delete_downloads(folder, None);
            self.message = Some(Message::Updated);
            return Some(format!("Updated from {from} to {VERSION}"));
        }
        if self.is_check_due() {
            self.ask();
        }
        let event = match self.events.as_ref()?.try_recv() {
            Ok(event) => event,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.events = None;
                return None;
            }
        };
        self.handle(event)
    }

    fn is_check_due(&self) -> bool {
        let long_ago = |time: Option<u64>| {
            // Also after the clock was set back.
            time.is_none_or(|time| now().abs_diff(time) >= DAY)
        };
        self.automatic
            && self.folder.is_some()
            && self.events.is_none()
            && matches!(self.state, State::Newest | State::Out)
            && self.problem.is_none()
            && long_ago(self.last_check)
            && long_ago(self.failed_check)
    }

    fn handle(&mut self, event: Event) -> Option<String> {
        let version = self.version().to_string();
        match event {
            Event::Found(release, text) => {
                self.last_check = Some(now());
                let was = version;
                // The newest release has no list while its files are still made. One that was found
                // before is still there.
                let listed = release.is_some();
                if listed {
                    self.found(release.map(|release| *release));
                }
                if let (Some(folder), Some(_), true) = (&self.folder, &self.release, listed) {
                    // To say it at the next start too, without asking again.
                    let saved = fs::create_dir_all(folder);
                    let saved = saved.and_then(|()| fs::write(folder.join(LIST), text));
                    if let Err(error) = saved {
                        log::warn!("could not remember the new version: {error}");
                    }
                }
                let asked = std::mem::take(&mut self.asking);
                if asked {
                    self.skipped = None;
                    self.result = self.release.is_none().then_some("Maximus is up to date.");
                }
                if self.window == Some(Window::Asking) {
                    self.window = Some(match self.release {
                        Some(_) => Window::Update,
                        None => Window::Newest,
                    });
                    self.seen = true;
                    self.result = None;
                }
                let new = self.version();
                (!new.is_empty() && new != was).then(|| format!("Maximus {new} is out"))
            }
            Event::NotFound(problem) => {
                self.failed_check = Some(now());
                log::info!("could not look for a new version: {problem:?}");
                let asked = std::mem::take(&mut self.asking);
                if self.window == Some(Window::Asking) {
                    self.problem = Some(problem);
                    self.window = Some(Window::Update);
                } else if asked {
                    self.result = Some(match problem {
                        Problem::UnknownList => "The list of versions is not genuine.",
                        _ => "GitHub can't be reached.",
                    });
                }
                None
            }
            Event::Checking => {
                self.state = State::Checking;
                None
            }
            Event::Ready => {
                self.state = State::Ready;
                self.seen = self.window == Some(Window::Update);
                Some(format!("Maximus {version} is downloaded and genuine"))
            }
            Event::Failed(problem) => {
                self.state = State::Out;
                let text = format!("The update to {version} stopped: {problem:?}");
                self.problem = Some(problem);
                Some(text)
            }
        }
    }

    /// Looks for a new version, in another thread.
    fn ask(&mut self) {
        let (sender, events) = mpsc::channel();
        self.events = Some(events);
        std::thread::spawn(move || {
            let _ = sender.send(match newest() {
                Ok(Some((release, text))) => Event::Found(Some(Box::new(release)), text),
                Ok(None) => Event::Found(None, String::new()),
                Err(problem) => Event::NotFound(problem),
            });
        });
    }

    /// Looks for a new version because the person wants to know.
    pub fn check(&mut self, in_settings: bool) {
        let is_busy = !matches!(self.state, State::Newest | State::Out);
        if is_busy || self.problem.is_some() {
            self.window = Some(Window::Update);
            return;
        }
        if !in_settings {
            self.window = Some(Window::Asking);
        }
        self.result = None;
        self.asking = true;
        self.ask();
    }

    /// Downloads the new version, or goes on where the last try stopped.
    pub fn load(&mut self) {
        let release = self.release.clone();
        let (Some(folder), Some(program)) = (self.folder.clone(), self.program.clone()) else {
            return;
        };
        let Some((release, package)) = release.and_then(|release| {
            let package = release.package()?.clone();
            Some((release, package))
        }) else {
            return;
        };
        self.problem = None;
        self.window = Some(Window::Update);
        if let Err(error) = program.check_folder() {
            self.problem = Some(Problem::of(&error, program.folder()));
            return;
        }
        self.state = State::Loading;
        let (sender, events) = mpsc::channel();
        self.events = Some(events);
        self.given_up = Arc::default();
        self.loaded = Arc::default();
        let task = Task {
            url: file_of_release(&format!("v{}", release.version), &package.name),
            file: folder.join(format!("{}-{}", release.version, package.name)),
            version: release.version,
            package,
            program,
            loaded: self.loaded.clone(),
            given_up: self.given_up.clone(),
        };
        std::thread::spawn(move || {
            let result = task.load().and_then(|()| {
                let _ = sender.send(Event::Checking);
                task.check()
            });
            let _ = sender.send(match result {
                Ok(()) => Event::Ready,
                Err(problem) => Event::Failed(problem),
            });
        });
    }

    /// Forgets the download. What is there stays for the next time.
    pub fn cancel(&mut self) {
        self.given_up.store(true, Ordering::Relaxed);
        self.events = None;
        self.asking = false;
        self.problem = None;
        self.window = None;
        self.state = match self.release {
            Some(_) => State::Out,
            None => State::Newest,
        };
        if let Some(program) = &self.program {
            let _ = fs::remove_dir_all(program.new_folder());
        }
    }

    pub fn skip(&mut self) {
        self.cancel();
        self.skipped = self.release.as_ref().map(|release| release.version.clone());
    }

    /// Closes the window. The rest goes on.
    pub fn close(&mut self) {
        if self.window == Some(Window::Asking) {
            self.events = None;
            self.asking = false;
        }
        if self.state != State::Ready || self.window == Some(Window::Update) {
            self.seen = true;
        }
        // The others have to be solved, so the notice goes on to show them.
        let passes = matches!(self.problem, Some(Problem::Offline | Problem::UnknownList));
        if passes || self.release.is_none() {
            self.problem = None;
        }
        self.window = None;
    }

    /// Decides what happens once the window is closed.
    pub fn prepare(&mut self, plan: Plan, arguments: Vec<std::ffi::OsString>) {
        let to = match plan {
            Plan::GoBack => self.before.clone(),
            _ => self.release.as_ref().map(|release| release.version.clone()),
        };
        if let (Some(program), Some(folder), Some(to)) = (&self.program, &self.folder, to) {
            self.order = Some(Order {
                plan,
                program: program.clone(),
                folder: folder.clone(),
                from: VERSION.into(),
                to,
                arguments,
            });
        }
    }

    /// Installs the new version if that was chosen for when Maximus quits.
    pub fn install_if_chosen(&mut self) {
        if self.state == State::WhenQuit && self.order.is_none() {
            self.prepare(Plan::Install, Vec::new());
            self.state = State::Out;
            if let Some(order) = self.order.take() {
                order.carry_out();
            }
        }
    }

    /// Where the program is.
    pub fn place(&self) -> Option<&Path> {
        self.program.as_ref().map(|program| program.place.as_path())
    }
}

/// Before a window opens. True if this version should end, because the one before is starting.
pub fn recover() -> bool {
    let folder = Preferences::file().map(|file| file.with_file_name("updates"));
    let (Some(folder), Some(program)) = (folder, Program::this()) else {
        return false;
    };
    is_release() && install::recover(&program, &folder, VERSION)
}

/// Whether this is a download of a release. One that was built from source can't be replaced.
pub fn is_release() -> bool {
    option_env!("MAXIMUS_RELEASE").is_some() && DOWNLOAD.is_some()
}

fn now() -> u64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.map_or(0, |time| time.as_secs())
}

/// Versions are three numbers. Anything else is never newer.
fn is_newer(version: &str, than: &str) -> bool {
    let numbers = |text: &str| -> Option<Vec<u32>> {
        let numbers: Option<Vec<_>> = text.split('.').map(|part| part.parse().ok()).collect();
        numbers.filter(|numbers| numbers.len() == 3)
    };
    match (numbers(version), numbers(than)) {
        (Some(version), Some(than)) => version > than,
        _ => false,
    }
}

/// The release that the last check found, if it is still genuine.
fn known_release(folder: &Path) -> Option<Release> {
    let text = fs::read_to_string(folder.join(LIST)).ok()?;
    read_list(&text, KEYS).ok()
}

/// The parts of a list: what was signed, and the signature.
fn read_list(text: &str, keys: &str) -> Result<Release, Problem> {
    // Something else that answers, such as the page of a hotel's Wi-Fi, has no signature.
    let start = text.find("-----BEGIN SSH SIGNATURE-----");
    let (list, signature) = text.split_at(start.ok_or(Problem::Offline)?);
    if !is_signed(list.as_bytes(), signature, keys) {
        return Err(Problem::UnknownList);
    }
    serde_json::from_str(list).map_err(|error| Problem::Other(error.to_string()))
}

/// Checks a signature that `ssh-keygen -Y sign` made with an Ed25519 key.
fn is_signed(text: &[u8], signature: &str, keys: &str) -> bool {
    let lines = signature.lines().filter(|line| !line.starts_with("-----"));
    let Ok(signature) = STANDARD.decode(lines.collect::<String>()) else {
        return false;
    };
    // The signature itself is at the end.
    let Some(signature) = signature.last_chunk::<64>() else {
        return false;
    };
    let mut signed = b"SSHSIG".to_vec();
    let hash = digest::digest(&digest::SHA512, text);
    for part in [PURPOSE.as_bytes(), b"", b"sha512", hash.as_ref()] {
        signed.extend((part.len() as u32).to_be_bytes());
        signed.extend(part);
    }
    keys.lines().any(|line| {
        let mut words = line.split_whitespace();
        let (Some("ssh-ed25519"), Some(key)) = (words.next(), words.next()) else {
            return false;
        };
        let Ok(key) = STANDARD.decode(key) else {
            return false;
        };
        key.last_chunk::<32>().is_some_and(|key| {
            let key = signature::UnparsedPublicKey::new(&signature::ED25519, key);
            key.verify(&signed, signature).is_ok()
        })
    })
}

/// Asks GitHub, and sends nothing but the version of Maximus.
fn agent() -> ureq::Agent {
    // The system's certificates, because some networks and virus scanners add their own.
    let certificates = ureq::tls::RootCerts::PlatformVerifier;
    let tls = ureq::tls::TlsConfig::builder().root_certs(certificates);
    let config = ureq::Agent::config_builder()
        .tls_config(tls.build())
        .https_only(RELEASES.starts_with("https://"))
        .http_status_as_error(false)
        .user_agent(concat!("Maximus/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)));
    config.build().new_agent()
}

/// The newest release and its list, or nothing if there is none, or its files are still missing.
fn newest() -> Result<Option<(Release, String)>, Problem> {
    let offline = |error: ureq::Error| {
        log::info!("could not ask for the newest version: {error}");
        Problem::Offline
    };
    let url = format!("{RELEASES}/latest/download/{LIST}");
    let mut answer = agent().get(url).call().map_err(offline)?;
    match answer.status().as_u16() {
        200 => {
            let text = answer.body_mut().with_config().limit(1 << 20);
            let text = text.read_to_string().map_err(offline)?;
            Ok(Some((read_list(&text, KEYS)?, text)))
        }
        404 => Ok(None),
        _ => Err(Problem::Offline),
    }
}

/// Downloads a file, or goes on where the last try stopped. What it holds is not checked.
pub fn download(
    url: &str,
    path: &Path,
    size: u64,
    loaded: &AtomicU64,
    given_up: &AtomicBool,
) -> Result<(), Problem> {
    let folder = path.parent().unwrap_or(Path::new("."));
    let failed = |error: io::Error| Problem::of(&error, folder);
    fs::create_dir_all(folder).map_err(failed)?;
    let mut there = path.metadata().map_or(0, |file| file.len());
    if there > size {
        fs::remove_file(path).map_err(failed)?;
        there = 0;
    }
    loaded.store(there, Ordering::Relaxed);
    if there == size {
        return Ok(());
    }
    let mut request = agent().get(url);
    if there > 0 {
        request = request.header("Range", format!("bytes={there}-"));
    }
    let stopped = |error: &dyn std::fmt::Display| {
        log::info!("the download stopped: {error}");
        Problem::Stopped
    };
    let answer = request.call().map_err(|error| stopped(&error))?;
    let mut options = OpenOptions::new();
    let mut file = match answer.status().as_u16() {
        206 => options.append(true).open(path),
        200 => {
            there = 0;
            File::create(path)
        }
        status => return Err(stopped(&status)),
    }
    .map_err(failed)?;
    let mut from = answer.into_body().into_reader();
    let mut part = vec![0; 64 * 1024];
    loop {
        let length = match from.read(&mut part) {
            Ok(0) => break,
            Ok(length) => length,
            Err(error) => return Err(stopped(&error)),
        };
        // By now, another try may write to the same file.
        if given_up.load(Ordering::Relaxed) {
            return Err(Problem::Stopped);
        }
        file.write_all(&part[..length]).map_err(failed)?;
        there += length as u64;
        loaded.store(there, Ordering::Relaxed);
        if there > size {
            break;
        }
    }
    if there < size {
        return Err(stopped(&"too short"));
    }
    Ok(())
}

/// A download, and what it has to become.
struct Task {
    url: String,
    /// Where it is saved.
    file: PathBuf,
    version: String,
    package: Package,
    program: Program,
    loaded: Arc<AtomicU64>,
    given_up: Arc<AtomicBool>,
}

impl Task {
    fn load(&self) -> Result<(), Problem> {
        // Other versions, which nobody needs any more.
        delete_downloads(
            self.file.parent().unwrap_or(Path::new(".")),
            Some(&self.file),
        );
        let size = self.package.size;
        download(&self.url, &self.file, size, &self.loaded, &self.given_up)
    }

    /// Unpacks the download next to the program, if it is what the release says.
    fn check(&self) -> Result<(), Problem> {
        let bytes = fs::read(&self.file)
            .map_err(|error| Problem::of(&error, self.file.parent().unwrap_or(&self.file)))?;
        if bytes.len() as u64 != self.package.size || sha256(&bytes) != self.package.sha256 {
            let _ = fs::remove_file(&self.file);
            return Err(Problem::NotGenuine);
        }
        let failed = |error: io::Error| Problem::of(&error, self.program.folder());
        // By now, another try may use the same folder.
        let go_on = || match self.given_up.load(Ordering::Relaxed) {
            true => Err(Problem::Stopped),
            false => Ok(()),
        };
        go_on()?;
        self.program.check_folder().map_err(failed)?;
        let folder = self.program.new_folder();
        let unpacked = folder.join("unpacked");
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(&bytes[..]));
        archive.unpack(&unpacked).map_err(failed)?;
        go_on()?;
        let name = if cfg!(target_os = "macos") {
            "Maximus.app"
        } else if cfg!(windows) {
            "maximus.exe"
        } else {
            "maximus"
        };
        let top = self.package.name.trim_end_matches(".tar.gz");
        // People can give the program another name, which it keeps.
        let own_name = self.program.place.file_name().unwrap_or_default();
        let place = folder.join(own_name);
        fs::rename(unpacked.join(top).join(name), &place).map_err(failed)?;
        // A Mac app has its libraries inside. Others only get those that they don't have yet, since
        // the system can't replace ones that are in use.
        for library in ["oidn", "cpu-renderer", "steam-audio"] {
            let (new, own) = (
                unpacked.join(top).join(library),
                self.program.folder().join(library),
            );
            if new.is_dir() && !own.exists() {
                fs::rename(new, own).map_err(failed)?;
            }
        }
        let _ = fs::remove_dir_all(&unpacked);
        if !install::says_version(&Program::executable(&place), &self.version) {
            return Err(Problem::DoesNotRun);
        }
        Ok(())
    }
}

/// Where a file of a release is.
pub fn file_of_release(release: &str, file: &str) -> String {
    format!("{RELEASES}/download/{release}/{file}")
}

fn delete_downloads(folder: &Path, except: Option<&Path>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.to_string_lossy().ends_with(".tar.gz") && Some(path.as_path()) != except {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn sha256(bytes: &[u8]) -> String {
    let hash = digest::digest(&digest::SHA256, bytes);
    hash.as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made with `ssh-keygen -t ed25519`, and thrown away.
    const KEY: &str = include_str!("../assets/test/update-key.pub");
    const SIGNED: &str = include_str!("../assets/test/maximus-update.txt");

    #[test]
    fn only_a_signed_list_is_read() {
        let release = read_list(SIGNED, KEY).unwrap();
        assert_eq!(release.version, "9.9.9");
        assert_eq!(release.date, "28 December 2026");
        assert_eq!(release.notes[0].title, "New");
        assert_eq!(release.notes[0].items[0], "Animate objects with keyframes");
        for download in ["macos-arm64", "windows-x64", "linux-x64"] {
            assert_eq!(release.files[download].sha256.len(), 64);
        }

        let changed = SIGNED.replacen("9.9.9", "9.9.8", 1);
        assert_eq!(read_list(&changed, KEY), Err(Problem::UnknownList));
        // The key of someone else, or none.
        let other = "ssh-ed25519 \
                     AAAAC3NzaC1lZDI1NTE5AAAAIOhAj5rqPnzUVPkMcxiAq4JEhTGHWO5nQVANB6CddA5Q";
        for keys in ["", other] {
            assert_eq!(read_list(SIGNED, keys), Err(Problem::UnknownList));
        }
        assert!(read_list(SIGNED, &format!("{other}\n{KEY}")).is_ok());
        assert_eq!(read_list("<html>Log in</html>", KEY), Err(Problem::Offline));
        let cut = &SIGNED[..SIGNED.len() - 60];
        assert_eq!(read_list(cut, KEY), Err(Problem::UnknownList));
    }

    #[test]
    fn versions_are_compared_by_number() {
        assert!(is_newer("0.10.0", "0.9.9") && is_newer("1.0.0", "0.10.0"));
        assert!(!is_newer("0.1.0", "0.1.0") && !is_newer("0.1.0", "0.1.1"));
        for odd in ["", "1", "2.0", "2.0.0-beta", "2.0.0.0"] {
            assert!(!is_newer(odd, "0.1.0"), "{odd}");
        }
    }

    #[test]
    fn a_wrong_download_is_deleted() {
        let folder = std::env::temp_dir().join(format!("maximus-wrong-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let program = Program {
            place: folder.join("maximus"),
        };
        let task = Task {
            url: String::new(),
            file: folder.join("9.9.9-maximus.tar.gz"),
            version: "9.9.9".into(),
            package: Package {
                name: "maximus.tar.gz".into(),
                size: 5,
                sha256: sha256(b"right"),
            },
            program: program.clone(),
            loaded: Arc::default(),
            given_up: Arc::default(),
        };
        fs::write(&task.file, b"wrong").unwrap();
        assert_eq!(task.check(), Err(Problem::NotGenuine));
        assert!(!task.file.exists() && !program.new_folder().exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    fn updates() -> Updates {
        let mut updates = Updates::new(&Preferences::default(), None);
        updates.found(Some(read_list(SIGNED, KEY).unwrap()));
        updates
    }

    #[test]
    fn a_check_that_nobody_asked_for_stays_quiet() {
        let mut updates = Updates::new(&Preferences::default(), None);
        updates.handle(Event::NotFound(Problem::Offline));
        assert!(updates.problem.is_none() && updates.window.is_none());
        let release = Box::new(read_list(SIGNED, KEY).unwrap());
        let said = updates.handle(Event::Found(Some(release.clone()), String::new()));
        assert_eq!(said.as_deref(), Some("Maximus 9.9.9 is out"));
        assert!(updates.state == State::Out && updates.window.is_none());
        // Once is enough.
        let said = updates.handle(Event::Found(Some(release), String::new()));
        assert_eq!(said, None);
        // A newer release without a list. The one that was remembered stays.
        let folder = std::env::temp_dir().join(format!("maximus-list-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(LIST), SIGNED).unwrap();
        updates.folder = Some(folder.clone());
        updates.handle(Event::Found(None, String::new()));
        assert_eq!(fs::read_to_string(folder.join(LIST)).unwrap(), SIGNED);
        fs::remove_dir_all(&folder).unwrap();
        updates.folder = None;
        assert!(updates.state == State::Out && updates.version() == "9.9.9");
        assert!(!updates.is_check_due());
    }

    #[test]
    fn a_skipped_version_comes_back_when_asked_for() {
        let mut updates = updates();
        updates.skip();
        assert!(updates.is_skipped());
        updates.window = Some(Window::Asking);
        updates.asking = true;
        let release = updates.release.clone().map(Box::new);
        updates.handle(Event::Found(release, String::new()));
        assert!(!updates.is_skipped() && updates.window == Some(Window::Update));
    }

    #[test]
    fn a_problem_stays_until_it_is_solved() {
        let mut updates = updates();
        updates.window = Some(Window::Update);
        updates.handle(Event::Failed(Problem::Stopped));
        updates.close();
        assert_eq!(updates.problem, Some(Problem::Stopped));
        updates.cancel();
        assert!(updates.problem.is_none() && updates.state == State::Out);

        updates.problem = Some(Problem::Offline);
        updates.close();
        assert!(updates.problem.is_none());
    }
}
