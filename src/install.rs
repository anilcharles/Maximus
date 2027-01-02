//! Puts another version of Maximus in the place of this one, and the one before back if the new
//! one doesn't start.
//!
//! A program can't be replaced while its window is open, so the last thing that Maximus does is to
//! make the swap, start the new version and wait until that says that it draws. Everything stays
//! in the folder of the program, where moving a file is one step that can't be left half done.

use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

/// Tells the version that is started what happened before. Versions that don't know a word of it
/// go on as usual, which an option on the command line would not allow.
const AFTER: &str = "MAXIMUS_AFTER_UPDATE";
/// Set for a program that an update starts.
pub const STARTS: &str = "MAXIMUS_STARTED_BY_UPDATE";
/// How long a new version may take until it draws. The first start can be slow, and so can a large
/// scene that it opens again.
const PATIENCE: Duration = Duration::from_secs(300);
/// The second start may be a second window that was opened at the same time as the first.
const MOST_TRIES: u32 = 2;

/// Finds a library that comes with the program, in a folder with this name.
pub fn beside(name: &str, file: &str) -> Option<PathBuf> {
    folder_beside(name, &Path::new("lib").join(file)).map(|folder| folder.join("lib").join(file))
}

/// Finds a folder that comes with the program and has this file in it.
pub fn folder_beside(name: &str, file: &Path) -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?.canonicalize().ok()?;
    // Next to a released program, in the target folder, and inside of a Mac app. Tests are
    // some folders further down.
    let near = program.parent()?.join(name);
    let app = program.parent()?.parent()?.join("Resources").join(name);
    let target = (program.ancestors().skip(2))
        .find(|folder| folder.ends_with("target"))
        .map(|folder| folder.join(name));
    ([near, app].into_iter().chain(target)).find(|folder| folder.join(file).is_file())
}

/// Where this Maximus is: the app on a Mac, and the program file elsewhere.
#[derive(Clone, PartialEq, Debug)]
pub struct Program {
    pub place: PathBuf,
}

impl Program {
    /// Has to be asked early: once the file is moved, the system may give its new name.
    pub fn this() -> Option<Self> {
        let file = std::env::current_exe().ok()?;
        if !cfg!(target_os = "macos") {
            return Some(Self { place: file });
        }
        let app = file.ancestors().nth(3)?;
        let is_app = app.extension().is_some_and(|ending| ending == "app");
        is_app.then(|| Self { place: app.into() })
    }

    pub fn folder(&self) -> &Path {
        self.place.parent().unwrap_or(Path::new("."))
    }

    fn name(&self) -> OsString {
        self.place.file_name().unwrap_or_default().into()
    }

    /// A folder next to the program.
    fn beside(&self, what: &str) -> PathBuf {
        let mut name = OsString::from(".");
        name.push(self.name());
        name.push(format!("-{what}"));
        self.place.with_file_name(name)
    }

    /// Where a new version waits.
    pub fn new_folder(&self) -> PathBuf {
        self.beside("new")
    }

    /// Where the version before this one is kept.
    fn before(&self) -> PathBuf {
        self.beside("before")
    }

    fn undone(&self) -> PathBuf {
        self.beside("undone")
    }

    /// What to start.
    pub fn executable(place: &Path) -> PathBuf {
        match place.extension() {
            Some(ending) if ending == "app" => place.join("Contents/MacOS/maximus"),
            _ => place.into(),
        }
    }

    /// The version that can be gone back to.
    pub fn version_before(&self) -> Option<String> {
        let kept = self.before();
        let version = fs::read_to_string(kept.join("version")).ok()?;
        kept.join(self.name()).exists().then_some(version)
    }

    /// Whether files can be moved in and out of the folder of the program.
    pub fn check_folder(&self) -> io::Result<()> {
        let folder = self.new_folder();
        remove(&folder)?;
        fs::create_dir(&folder)
    }

    /// Puts what is in the folder for new versions in the place of the program, which is kept.
    fn swap(&self, version: &str) -> io::Result<()> {
        let new = self.new_folder().join(self.name());
        // Before anything is moved.
        new.symlink_metadata()?;
        let before = self.before();
        remove(&before)?;
        fs::create_dir(&before)?;
        fs::write(before.join("version"), version)?;
        let kept = before.join(self.name());
        rename(&self.place, &kept)?;
        if let Err(error) = rename(&new, &self.place) {
            rename(&kept, &self.place)?;
            return Err(error);
        }
        let _ = remove(&self.new_folder());
        Ok(())
    }

    /// Puts the version before in the place of the program again.
    fn put_back(&self) -> io::Result<()> {
        let kept = self.before().join(self.name());
        kept.symlink_metadata()?;
        let undone = self.undone();
        remove(&undone)?;
        fs::create_dir(&undone)?;
        let gone = undone.join(self.name());
        rename(&self.place, &gone)?;
        if let Err(error) = rename(&kept, &self.place) {
            rename(&gone, &self.place)?;
            return Err(error);
        }
        let _ = remove(&self.before());
        self.clean_up();
        Ok(())
    }

    /// Windows can't delete a program that still runs, so the next start does.
    pub fn clean_up(&self) {
        let _ = remove(&self.undone());
    }

    fn start(&self, arguments: &[OsString], after: Option<&After>) -> io::Result<Child> {
        let mut command = Command::new(Self::executable(&self.place));
        command.args(arguments).env_remove(AFTER).env(STARTS, "1");
        if let Some(after) = after {
            command.env(AFTER, after.text());
        }
        command.spawn()
    }
}

/// Deletes a folder, if it is there.
fn remove(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// On Windows, a virus scanner can hold a new file for a moment.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = if cfg!(windows) { 20 } else { 1 };
    loop {
        let result = fs::rename(from, to);
        tries -= 1;
        if result.is_ok() || tries == 0 {
            return result;
        }
        sleep(Duration::from_millis(250));
    }
}

/// What happened just before this start.
#[derive(Clone, PartialEq, Debug)]
pub enum After {
    /// This version did not start, so the one before was put back.
    DidNotStart(String),
    /// The files could not be moved, so nothing changed.
    CouldNotReplace,
    WentBack,
}

impl After {
    fn text(&self) -> String {
        match self {
            Self::DidNotStart(version) => format!("failed {version}"),
            Self::CouldNotReplace => "blocked".into(),
            Self::WentBack => "back".into(),
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.split_once(' ') {
            Some(("failed", version)) => Some(Self::DidNotStart(version.into())),
            None if text == "blocked" => Some(Self::CouldNotReplace),
            None if text == "back" => Some(Self::WentBack),
            _ => None,
        }
    }

    pub fn this_start() -> Option<Self> {
        Self::parse(&std::env::var(AFTER).ok()?)
    }
}

/// A new version that was put in place, and has not drawn anything yet.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
struct Pending {
    /// Other copies of Maximus remember things in the same folder.
    place: PathBuf,
    from: String,
    to: String,
    tries: u32,
}

fn pending_file(folder: &Path) -> PathBuf {
    folder.join("new-version.json")
}

fn pending(program: &Program, folder: &Path) -> Option<Pending> {
    let text = fs::read_to_string(pending_file(folder)).ok()?;
    let pending: Pending = serde_json::from_str(&text).ok()?;
    (pending.place == program.place).then_some(pending)
}

fn set_pending(folder: &Path, pending: &Pending) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    fs::write(pending_file(folder), serde_json::to_string(pending)?)
}

/// Call before a window opens. If this version was started before without ever drawing something,
/// it puts the one before back and starts that. Then this one should end, and true is returned.
pub fn recover(program: &Program, folder: &Path, version: &str) -> bool {
    let Some(mut state) = pending(program, folder).filter(|state| state.to == version) else {
        return false;
    };
    if state.tries < MOST_TRIES {
        state.tries += 1;
        let _ = set_pending(folder, &state);
        return false;
    }
    let _ = fs::remove_file(pending_file(folder));
    if let Err(error) = program.put_back() {
        log::warn!("could not put {} back: {error}", state.from);
        return false;
    }
    let after = After::DidNotStart(state.to);
    program.start(&[], Some(&after)).is_ok()
}

/// Call when this version draws. Returns the version before, if this is the first time.
pub fn started(program: &Program, folder: &Path, version: &str) -> Option<String> {
    let state = pending(program, folder).filter(|state| state.to == version)?;
    // The one that made the swap waits for this.
    let _ = fs::remove_file(pending_file(folder));
    Some(state.from)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Plan {
    /// Install the new version and start it.
    Restart,
    /// Install it, and leave it closed.
    Install,
    /// Start the version before again.
    GoBack,
}

/// What to do once the window is closed.
#[derive(Clone, PartialEq, Debug)]
pub struct Order {
    pub plan: Plan,
    pub program: Program,
    /// Where Maximus keeps what it remembers.
    pub folder: PathBuf,
    pub from: String,
    pub to: String,
    /// What to open again.
    pub arguments: Vec<OsString>,
}

impl Order {
    pub fn carry_out(&self) {
        self.carry_out_within(PATIENCE);
    }

    fn carry_out_within(&self, patience: Duration) {
        let start = |after: Option<&After>| {
            let started = self.program.start(&self.arguments, after);
            started.inspect_err(|error| eprintln!("could not start Maximus: {error}"))
        };
        // Another window may have replaced it already. Then this version is not the one to keep.
        if !says_version(&Program::executable(&self.program.place), &self.from) {
            if self.plan != Plan::Install {
                let _ = start(None);
            }
            return;
        }
        if self.plan == Plan::GoBack {
            let after = match self.program.put_back() {
                Ok(()) => After::WentBack,
                Err(error) => {
                    eprintln!("could not go back to {}: {error}", self.to);
                    After::CouldNotReplace
                }
            };
            let _ = start(Some(&after));
            return;
        }
        let state = Pending {
            place: self.program.place.clone(),
            from: self.from.clone(),
            to: self.to.clone(),
            tries: 0,
        };
        // Written first, because without it nobody would notice a version that doesn't start.
        let swapped = set_pending(&self.folder, &state).and_then(|()| {
            let swapped = self.program.swap(&self.from);
            swapped.inspect_err(|_| {
                let _ = fs::remove_file(pending_file(&self.folder));
            })
        });
        if let Err(error) = swapped {
            eprintln!("could not install {}: {error}", self.to);
            if self.plan == Plan::Restart {
                let _ = start(Some(&After::CouldNotReplace));
            }
            return;
        }
        if self.plan == Plan::Install {
            return;
        }
        if start(None).is_ok_and(|child| self.draws(child, patience)) {
            return;
        }
        let _ = fs::remove_file(pending_file(&self.folder));
        match self.program.put_back() {
            Ok(()) => {
                let _ = start(Some(&After::DidNotStart(self.to.clone())));
            }
            Err(error) => eprintln!("could not put {} back: {error}", self.from),
        }
    }

    /// Waits until the new version says that it draws. Ends it if it doesn't.
    fn draws(&self, mut child: Child, patience: Duration) -> bool {
        let start = Instant::now();
        while pending_file(&self.folder).exists() {
            match child.try_wait() {
                // Someone may close it right away.
                Ok(Some(status)) => return status.success(),
                Ok(None) if start.elapsed() < patience => sleep(Duration::from_millis(50)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
            }
        }
        true
    }
}

/// Runs a program that was just downloaded, to see that it works on this computer and is the
/// version it should be.
pub fn says_version(executable: &Path, version: &str) -> bool {
    let child = Command::new(executable)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return false;
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(20) => {
                sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
    let output = child.wait_with_output();
    output.is_ok_and(|output| {
        output.status.success()
            && String::from_utf8_lossy(&output.stdout).trim() == format!("Maximus {version}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder with a program and a new one that waits. Real programs, because each system has its
    /// own rules about moving one that runs.
    struct Setup {
        dir: PathBuf,
        order: Order,
        old: Vec<u8>,
    }

    /// What the programs do. Each is built with the name of its part.
    const SOURCE: &str = r#"
        use std::{env::*, fs, io::Write, path::Path, process::exit, thread::sleep, time::Duration};
        fn main() {
            let dir = Path::new(env!("DIR"));
            let note = || {
                let words: Vec<String> = args().skip(1).collect();
                let after = var("MAXIMUS_AFTER_UPDATE").unwrap_or_default();
                let mut log = fs::File::options().create(true).append(true).open(dir.join("log"));
                let line = format!("maximus {} [{after}]", words.join(" "));
                log.as_mut().unwrap().write_all(line.as_bytes()).unwrap();
            };
            let asked = args().nth(1).is_some_and(|word| word == "--version");
            match env!("PART") {
                "old" if asked => println!("Maximus 1.0.0"),
                "old" => note(),
                "draws" if asked => println!("Maximus 1.1.0"),
                "draws" => {
                    note();
                    let _ = fs::remove_file(dir.join("state/new-version.json"));
                    sleep(Duration::from_secs(5));
                }
                "hangs" => sleep(Duration::from_secs(60)),
                "answers" => println!("Maximus 1.1.0"),
                _ => exit(3),
            }
        }
    "#;

    const NAME: &str = match () {
        () if cfg!(target_os = "macos") => "Maximus.app",
        () if cfg!(windows) => "maximus.exe",
        () => "maximus",
    };

    impl Setup {
        fn new(name: &str, plan: Plan, new: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("maximus-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let program = Program {
                place: dir.join(NAME),
            };
            build(&dir, "old", &program.place);
            program.check_folder().unwrap();
            build(&dir, new, &program.new_folder().join(NAME));
            let old = fs::read(Program::executable(&program.place)).unwrap();
            let order = Order {
                plan,
                program,
                folder: dir.join("state"),
                from: "1.0.0".into(),
                to: "1.1.0".into(),
                arguments: vec!["--open".into(), "a b.json".into()],
            };
            Self { dir, order, old }
        }

        fn is_old(&self) -> bool {
            fs::read(Program::executable(&self.order.program.place)).unwrap() == self.old
        }

        /// What ran. The last one may still be on its way.
        fn log(&self) -> String {
            for _ in 0..250 {
                match fs::read_to_string(self.dir.join("log")) {
                    Ok(text) if text.ends_with(']') => return text,
                    _ => sleep(Duration::from_millis(20)),
                }
            }
            String::new()
        }
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn build(dir: &Path, part: &str, place: &Path) {
        let source = dir.join("source.rs");
        fs::write(&source, SOURCE).unwrap();
        let program = Program::executable(place);
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        let compiler = std::env::var_os("RUSTC").unwrap_or("rustc".into());
        let built = Command::new(compiler)
            .args(["--edition=2024", "-Cdebuginfo=0", "-o"])
            .args([&program, &source])
            .env("DIR", dir)
            .env("PART", part)
            .status();
        assert!(built.unwrap().success());
    }

    #[test]
    fn a_new_version_is_started_and_the_old_one_kept() {
        let setup = Setup::new("restart", Plan::Restart, "draws");
        let start = Instant::now();
        setup.order.carry_out();
        // It doesn't wait for the new one to end.
        assert!(start.elapsed() < Duration::from_secs(4));
        assert!(!setup.is_old());
        assert!(setup.log().contains("maximus --open a b.json []"));
        let program = &setup.order.program;
        assert_eq!(program.version_before().as_deref(), Some("1.0.0"));
        assert!(!program.new_folder().exists());

        let back = Order {
            plan: Plan::GoBack,
            from: "1.1.0".into(),
            to: "1.0.0".into(),
            ..setup.order.clone()
        };
        fs::remove_file(setup.dir.join("log")).unwrap();
        // A window of the old version that is still open changes nothing.
        setup.order.carry_out_within(Duration::ZERO);
        assert_eq!(program.version_before().as_deref(), Some("1.0.0"));
        assert!(!setup.is_old() && setup.log().contains("a b.json []"));
        fs::remove_file(setup.dir.join("log")).unwrap();
        back.carry_out();
        assert!(setup.is_old() && setup.log().contains("[back]"));
        assert_eq!(program.version_before(), None);
    }

    #[test]
    fn one_that_does_not_draw_is_taken_back() {
        for name in ["ends", "hangs"] {
            let setup = Setup::new(name, Plan::Restart, name);
            setup.order.carry_out_within(Duration::from_millis(400));
            assert!(setup.is_old(), "{name}");
            assert!(setup.log().contains("a b.json [failed 1.1.0]"), "{name}");
            assert!(!pending_file(&setup.order.folder).exists());
        }
    }

    #[test]
    fn one_that_can_not_be_moved_changes_nothing() {
        let setup = Setup::new("blocked", Plan::Restart, "ends");
        fs::remove_dir_all(setup.order.program.new_folder()).unwrap();
        setup.order.carry_out();
        assert!(setup.is_old() && setup.log().contains("[blocked]"));
        assert!(!pending_file(&setup.order.folder).exists());
    }

    #[test]
    fn one_that_was_installed_on_quitting_is_watched_by_itself() {
        let setup = Setup::new("quit", Plan::Install, "ends");
        setup.order.carry_out();
        let Order {
            program, folder, ..
        } = &setup.order;
        assert!(!setup.is_old() && !setup.dir.join("log").exists());
        // Another version or copy has nothing to do with it.
        let other = Program {
            place: setup.dir.join("other"),
        };
        assert!(!recover(program, folder, "1.0.0") && !recover(&other, folder, "1.1.0"));
        assert_eq!(started(program, folder, "1.0.0"), None);
        assert_eq!(started(&other, folder, "1.1.0"), None);
        for _ in 0..MOST_TRIES {
            assert!(!recover(program, folder, "1.1.0"));
        }
        assert!(recover(program, folder, "1.1.0"));
        assert!(setup.is_old() && setup.log().contains("[failed 1.1.0]"));

        // One that draws is not taken back.
        let setup = Setup::new("quit-well", Plan::Install, "ends");
        setup.order.carry_out();
        let Order {
            program, folder, ..
        } = &setup.order;
        assert!(!recover(program, folder, "1.1.0"));
        assert_eq!(started(program, folder, "1.1.0").as_deref(), Some("1.0.0"));
        assert_eq!(started(program, folder, "1.1.0"), None);
        assert!(!recover(program, folder, "1.1.0") && !setup.is_old());
    }

    #[test]
    fn only_the_right_version_is_taken() {
        let setup = Setup::new("version", Plan::Install, "answers");
        let new = Program::executable(&setup.order.program.new_folder().join(NAME));
        assert!(says_version(&new, "1.1.0"));
        assert!(!says_version(&new, "1.1"));
        assert!(!says_version(&setup.dir.join("nothing"), "1.1.0"));
    }

    #[test]
    fn what_happened_before_is_passed_on() {
        for after in [
            After::DidNotStart("1.2.3".into()),
            After::CouldNotReplace,
            After::WentBack,
        ] {
            assert_eq!(After::parse(&after.text()), Some(after));
        }
        assert_eq!(After::parse("something new"), None);
    }
}
