//! The code files of a project, and how they become something that runs.
//!
//! The Rust compiler of the person's own computer turns all files of a project into one WebAssembly
//! module, together with script_api.rs, which is what scripts can use of the engine. game.rs runs
//! it. A module can only call what the engine gives it, and `not_allowed` keeps the compiler from
//! reading other files, so a scene from someone else can't touch the computer.

use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU32, Ordering},
        mpsc::{Receiver, channel},
    },
    time::{Duration, Instant},
};

use glam::Vec3;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    document::{Document, Object},
    game,
};

/// What scripts can use of the engine.
pub const API: &str = include_str!("script_api.rs");
const TARGET: &str = "wasm32-unknown-unknown";
/// Code can keep the compiler busy forever.
const LONGEST_BUILD: Duration = Duration::from_secs(60);
/// The code isn't compiled while someone still types.
const PAUSE: Duration = Duration::from_millis(700);
/// The file that lists all others.
const ALL: &str = "maximus_scripts";

/// A file with code in the assets.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ScriptAsset {
    pub id: u32,
    /// Without `.rs`. Other files use it as the name of a module.
    pub name: String,
    pub code: String,
    /// Which of `Document::asset_folders` it is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

impl ScriptAsset {
    pub fn file(&self) -> String {
        format!("{}.rs", self.name)
    }

    /// If its script is of this kind, such as an enemy.
    pub fn is_kind(&self, kind: Start) -> bool {
        calls(&self.code, &[kind.name()])
    }

    /// It has the rules of the game, so it needs no object.
    pub fn is_game(&self) -> bool {
        self.is_kind(Start::Game)
    }

    /// The same file without its code, for a game that is exported. Only what kind of script it has is
    /// still known.
    pub fn without_code(&self) -> Self {
        let kinds = Start::ALL.into_iter().filter(|kind| self.is_kind(*kind));
        let mut file = self.clone();
        file.code = kinds.map(|kind| format!("{}!\n", kind.name())).collect();
        file
    }

    /// What its script is called, for people.
    pub fn title(&self) -> String {
        let words = self.name.split('_').map(crate::editor_ui::capitalized);
        words.collect::<Vec<_>>().join(" ")
    }
}

/// A script on an object.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct AttachedScript {
    pub script: u32,
    /// Only what is not as the code says.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, Value>,
}

impl AttachedScript {
    /// With everything as the code says.
    pub fn new(script: u32) -> Self {
        Self {
            script,
            values: BTreeMap::new(),
        }
    }
}

/// What a setting of a script is.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Value {
    Yes(bool),
    Whole(i32),
    Number(f32),
    Vector(#[schemars(with = "[f32; 3]")] Vec3),
    Text(String),
}

impl Value {
    /// `kind` is a type of Rust, as script_api.rs says it.
    fn read(kind: &str, text: &str) -> Option<Self> {
        Some(match kind {
            "bool" => Self::Yes(text.parse().ok()?),
            "i32" => Self::Whole(text.parse().ok()?),
            "f32" => Self::Number(text.parse().ok()?),
            "Vec3" => {
                let mut parts = text.split(' ').map(str::parse);
                let mut part = || parts.next()?.ok();
                Self::Vector(Vec3::new(part()?, part()?, part()?))
            }
            _ => Self::Text(text.into()),
        })
    }

    pub fn write(&self) -> String {
        match self {
            Self::Yes(yes) => yes.to_string(),
            Self::Whole(number) => number.to_string(),
            Self::Number(number) => number.to_string(),
            Self::Vector(vector) => format!("{} {} {}", vector.x, vector.y, vector.z),
            Self::Text(text) => text.clone(),
        }
    }

    /// The same as the kind of `usual`, if that is possible. A file or an AI tool can say 5 for 5.0,
    /// and the code can change what a setting is.
    pub fn like(&self, usual: &Self) -> Option<Self> {
        match (self, usual) {
            (Self::Whole(number), Self::Number(_)) => Some(Self::Number(*number as f32)),
            (Self::Number(number), Self::Whole(_)) => Some(Self::Whole(number.round() as i32)),
            _ if std::mem::discriminant(self) == std::mem::discriminant(usual) => {
                Some(self.clone())
            }
            _ => None,
        }
    }

    fn is_finite(&self) -> bool {
        match self {
            Self::Number(number) => number.is_finite(),
            Self::Vector(vector) => vector.is_finite(),
            _ => true,
        }
    }
}

/// Something that the Inspector shows for a script.
#[derive(Clone, PartialEq, Debug)]
pub struct Setting {
    pub name: String,
    pub about: String,
    pub usual: Value,
}

/// What the code of a file says about its script.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Described {
    pub about: String,
    pub settings: Vec<Setting>,
    /// It has the rules of the game, which belong to no object.
    pub is_game: bool,
}

impl Described {
    /// Reads what `maximus_describe` wrote.
    pub fn read(text: &str) -> Self {
        let mut parts = text.split('\u{1}');
        let about = parts.next().unwrap_or_default();
        let is_game = about.starts_with('\u{3}');
        let about = tidy(about.trim_start_matches('\u{3}'));
        let settings = parts.filter_map(|part| {
            let mut words = part.split('\u{2}');
            let (name, kind, value) = (words.next()?, words.next()?, words.next()?);
            Some(Setting {
                name: name.into(),
                about: tidy(words.next().unwrap_or_default()),
                usual: Value::read(kind, value)?,
            })
        });
        Self {
            about,
            settings: settings.collect(),
            is_game,
        }
    }
}

/// The lines of a comment as one text.
fn tidy(text: &str) -> String {
    let lines = text.lines().map(str::trim);
    let words: Vec<_> = lines.filter(|line| !line.is_empty()).collect();
    words.join(" ")
}

/// The files as something that runs.
pub struct Built {
    /// What it was made from.
    scripts: Vec<Arc<ScriptAsset>>,
    pub module: game::Module,
    /// For each file, nothing if it has no script.
    pub described: Vec<Option<Described>>,
}

impl Built {
    /// From what the compiler made of these files before.
    pub fn read(scripts: &[Arc<ScriptAsset>], code: &[u8]) -> Result<Self, String> {
        let module = game::Module::new(code)?;
        let described = module.describe(scripts.len())?;
        Ok(Self {
            scripts: scripts.to_vec(),
            module,
            described,
        })
    }

    /// Where a file is in `described`, and its number for the module.
    pub fn place(&self, script: u32) -> Option<usize> {
        self.scripts.iter().position(|known| known.id == script)
    }
}

/// Something that the compiler doesn't understand.
#[derive(Clone, PartialEq, Debug)]
pub struct Problem {
    /// The file, if it is about one.
    pub script: Option<u32>,
    /// From 1 on.
    pub line: usize,
    pub column: usize,
    pub text: String,
}

#[derive(Clone)]
pub enum Outcome {
    Ready(Arc<Built>),
    Broken(Vec<Problem>),
    /// There is no Rust on this computer.
    NoRust,
    /// Rust is there, but can't make WebAssembly yet. With the path of `rustup`, which adds that.
    NoTarget(Option<PathBuf>),
    Failed(String),
}

impl Outcome {
    /// It isn't about the code, so the same code can work next time.
    pub fn may_be_over(&self) -> bool {
        !matches!(self, Self::Ready(_) | Self::Broken(_))
    }

    /// What is wrong, in one or a few lines.
    pub fn error(&self, scripts: &[Arc<ScriptAsset>]) -> Option<String> {
        Some(match self {
            Self::Ready(_) => return None,
            Self::Broken(problems) => {
                let lines = problems.iter().take(5).map(|problem| {
                    let script = scripts
                        .iter()
                        .find(|known| Some(known.id) == problem.script);
                    let place = script.map(|file| format!("{}.rs:{}: ", file.name, problem.line));
                    format!("{}{}", place.unwrap_or_default(), problem.text)
                });
                lines.collect::<Vec<_>>().join("\n")
            }
            Self::NoRust => {
                "Scripts need Rust, which is not on this computer. It is free: install it from \
                 rustup.rs, then try again."
                    .into()
            }
            Self::NoTarget(Some(_)) => {
                "Rust needs one more part for scripts (its WebAssembly target). \
                 Game > Set Up Rust for Code downloads it."
                    .into()
            }
            Self::NoTarget(None) => {
                "The Rust on this computer can't build scripts. Install Rust from rustup.rs, \
                 then try again."
                    .into()
            }
            Self::Failed(text) => text.clone(),
        })
    }
}

type Work = (Vec<Arc<ScriptAsset>>, Receiver<Outcome>);

/// Keeps what runs up to date with the code.
#[derive(Default)]
pub struct Builds {
    /// The last one that ended, and what it was for.
    last: Option<(Vec<Arc<ScriptAsset>>, Outcome)>,
    work: Option<Work>,
    /// What was seen last, and since when it is like that.
    seen: Option<(Vec<Arc<ScriptAsset>>, Instant)>,
    /// What is known about each script, also while its code is broken.
    pub described: BTreeMap<u32, Described>,
    /// Adds the missing part of Rust.
    setup: Option<Receiver<Result<(), String>>>,
}

/// If the code is the same. Folders don't matter.
fn is_same(a: &[Arc<ScriptAsset>], b: &[Arc<ScriptAsset>]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| Arc::ptr_eq(a, b) || (a.id, &a.name, &a.code) == (b.id, &b.name, &b.code))
}

impl Builds {
    /// Starts to compile when the code changed, and takes what is finished. Call for every frame.
    /// With `now`, it doesn't wait until nobody types. Returns true if something ended.
    pub fn go_on(&mut self, scripts: &[Arc<ScriptAsset>], now: bool) -> bool {
        let mut ended = false;
        if let Some((_, work)) = &self.work
            && let Ok(outcome) = work.try_recv()
            && let Some((sources, _)) = self.work.take()
        {
            self.end(sources, outcome);
            ended = true;
        }
        if scripts.is_empty() || self.outcome(scripts).is_some() {
            return ended;
        }
        let is_seen = |seen: &(Vec<_>, _)| is_same(&seen.0, scripts);
        if !self.seen.as_ref().is_some_and(is_seen) {
            // Whatever was open before needs no pause.
            let since = match self.last {
                Some(_) => Instant::now(),
                None => Instant::now()
                    .checked_sub(PAUSE)
                    .unwrap_or_else(Instant::now),
            };
            self.seen = Some((scripts.to_vec(), since));
        }
        let since = self.seen.as_ref().map(|(_, since)| since.elapsed());
        if self.work.is_none() && (now || since.is_some_and(|since| since >= PAUSE)) {
            let (sender, receiver) = channel();
            let sources = scripts.to_vec();
            self.work = Some((sources.clone(), receiver));
            std::thread::spawn(move || {
                let _ = sender.send(build(&sources));
            });
        }
        ended
    }

    fn end(&mut self, sources: Vec<Arc<ScriptAsset>>, outcome: Outcome) {
        if let Outcome::Ready(built) = &outcome {
            let known = sources.iter().zip(&built.described);
            let known = known.map(|(file, about)| (file.id, about.clone().unwrap_or_default()));
            self.described = known.collect();
        }
        self.last = Some((sources, outcome));
    }

    /// Runs what was compiled before, without a compiler.
    pub fn take(&mut self, built: Built) {
        self.end(built.scripts.clone(), Outcome::Ready(Arc::new(built)));
    }

    /// Compiles at once if it has to, for AI tools.
    pub fn wait(&mut self, scripts: &[Arc<ScriptAsset>]) -> Outcome {
        if self.outcome(scripts).is_none_or(Outcome::may_be_over) {
            self.work = None;
            self.end(scripts.to_vec(), build(scripts));
        }
        let (_, outcome) = self.last.as_ref().expect("it ended above");
        outcome.clone()
    }

    /// What came out for this code. Nothing while that isn't known yet.
    pub fn outcome(&self, scripts: &[Arc<ScriptAsset>]) -> Option<&Outcome> {
        let (sources, outcome) = self.last.as_ref()?;
        is_same(sources, scripts).then_some(outcome)
    }

    /// If Rust's part for WebAssembly is being installed right now.
    pub fn is_setting_up(&self) -> bool {
        self.setup.is_some()
    }

    /// Tries again, for example after Rust was installed.
    pub fn forget(&mut self) {
        (self.last, self.seen) = (None, None);
    }

    /// The program that can add what Rust needs, if that is missing.
    pub fn can_set_up(&self) -> bool {
        let last = self.last.as_ref().map(|(_, outcome)| outcome);
        self.setup.is_none() && matches!(last, Some(Outcome::NoTarget(Some(_))))
    }

    /// Downloads what Rust needs for code files, from the makers of Rust.
    pub fn set_up(&mut self) {
        let Some((_, Outcome::NoTarget(Some(rustup)))) = &self.last else {
            return;
        };
        let mut command = quiet(rustup);
        command.args(["target", "add", TARGET]);
        let (sender, receiver) = channel();
        self.setup = Some(receiver);
        std::thread::spawn(move || {
            let result = match command.output() {
                Ok(output) if output.status.success() => Ok(()),
                Ok(output) => Err(String::from_utf8_lossy(&output.stderr).trim().to_string()),
                Err(error) => Err(error.to_string()),
            };
            let _ = sender.send(result);
        });
    }

    /// How the download went, once it ended.
    pub fn take_setup(&mut self) -> Option<Result<(), String>> {
        let result = self.setup.as_ref()?.try_recv().ok()?;
        self.setup = None;
        self.forget();
        Some(result)
    }
}

/// Without a black window on Windows.
fn quiet(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// A program of Rust. An app that is started from the Dock doesn't know where they are.
fn program(name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let own = std::env::var_os("CARGO_HOME").map(PathBuf::from);
    let home = std::env::home_dir().map(|home| home.join(".cargo"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let usual = ["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from);
    let folders = own.into_iter().chain(home).map(|folder| folder.join("bin"));
    let folders = folders.chain(std::env::split_paths(&path)).chain(usual);
    let mut files = folders.map(|folder| folder.join(&file));
    files.find(|file| file.is_absolute() && file.is_file())
}

const FOLDER: &str = "maximus-code-";

/// A folder of this program alone, for what the compiler reads and writes.
fn own_folder() -> std::io::Result<PathBuf> {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    loop {
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let name = format!("{FOLDER}{}-{number}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        match std::fs::create_dir(&folder) {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
            Ok(()) => return Ok(folder),
        }
    }
}

/// Runs the compiler in a folder, and returns if it worked and what it said.
fn compile(rustc: &Path, folder: &Path, options: &[&str]) -> Result<(bool, String), String> {
    let failed = |error: std::io::Error| format!("Could not start the Rust compiler: {error}");
    let mut command = quiet(rustc);
    command
        .current_dir(folder)
        .args([
            "--edition",
            "2024",
            "--target",
            TARGET,
            "--error-format=json",
        ])
        // Nothing can hold a debugger to it, and it has to be fast.
        .args(["-C", "opt-level=2", "-C", "strip=symbols", "-A", "warnings"])
        .args(options)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(failed)?;
    let mut output = child
        .stderr
        .take()
        .ok_or("The Rust compiler says nothing.")?;
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = output.read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    });
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            break status;
        }
        if start.elapsed() > LONGEST_BUILD {
            let _ = child.kill();
            let _ = child.wait();
            return Err("The Rust compiler took longer than a minute, so it was stopped.".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let text = reader.join().unwrap_or_default();
    Ok((status.success(), text))
}

/// The words and signs of code with where they start, without comments. A text or a letter is only
/// its first quotation mark.
pub fn tokens(code: &str) -> Vec<(usize, &str)> {
    let is_name = |letter: char| letter.is_alphanumeric() || letter == '_';
    let until = |text: &str, end: &str| text.find(end).map_or(text.len(), |at| at + end.len());
    // The end of a text in which a backslash can be before its last sign.
    let quoted = |text: &str, end: char| {
        let mut is_escaped = false;
        let last = text.char_indices().skip(1).find(|(_, letter)| {
            let ends = *letter == end && !is_escaped;
            is_escaped = *letter == '\\' && !is_escaped;
            ends
        });
        last.map_or(text.len(), |(at, _)| at + 1)
    };
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(first) = code[at..].chars().next() {
        let rest = &code[at..];
        let mut token = first.len_utf8();
        let mut length = token;
        if rest.starts_with("//") {
            (token, length) = (0, until(rest, "\n"));
        } else if rest.starts_with("/*") {
            // They can be inside each other.
            let mut depth = 0;
            let mut end = 0;
            loop {
                let inside = &rest[end..];
                if inside.starts_with("/*") {
                    depth += 1;
                    end += 2;
                } else if inside.starts_with("*/") {
                    depth -= 1;
                    end += 2;
                } else {
                    end += inside.chars().next().map_or(0, char::len_utf8);
                }
                if depth == 0 || end >= rest.len() {
                    break;
                }
            }
            (token, length) = (0, end);
        } else if first == '"' {
            length = quoted(rest, '"');
        } else if first == '\'' {
            // A letter, or the name of a lifetime.
            let mut letters = rest.chars().skip(1);
            let next = letters.next();
            if next == Some('\\') || letters.next() == Some('\'') {
                length = quoted(rest, '\'');
            }
        } else if is_name(first) {
            token = rest.find(|letter| !is_name(letter)).unwrap_or(rest.len());
            length = token;
            let after = &rest[token..];
            let signs = after.len() - after.trim_start_matches('#').len();
            if ["r", "br", "cr"].contains(&&rest[..token]) && after[signs..].starts_with('"') {
                let end = format!("\"{}", "#".repeat(signs));
                length = token + signs + 1 + until(&after[signs + 1..], &end);
            }
        } else if first.is_whitespace() {
            token = 0;
        }
        if token > 0 {
            found.push((at, &code[at..at + token]));
        }
        at += length;
    }
    found
}

/// If the code uses one of these macros.
fn calls(code: &str, macros: &[&str]) -> bool {
    // Most code needs no closer look.
    macros.iter().any(|name| code.contains(name))
        && (tokens(code).windows(2)).any(|two| macros.contains(&two[0].1) && two[1].1 == "!")
}

/// Code that would make the compiler read other files or the settings of the computer. It could come
/// with a scene from someone else, and is compiled as soon as that is open.
fn not_allowed(script: &ScriptAsset) -> Option<Problem> {
    let tokens = tokens(&script.code);
    let words = [
        "include",
        "include_str",
        "include_bytes",
        "env",
        "option_env",
    ];
    let wrong = tokens.iter().find_map(|(at, token)| {
        // It can be another file, and a macro can hide that.
        let is_file = *token == "mod";
        // `std::env` is also the macro, and there is nothing in the module.
        let reads = words.contains(token);
        let text = match () {
            () if is_file => {
                "There is no mod here. Make another script, and write: use crate::its_name::*"
            }
            () if reads => "Code can't read files or settings of the computer",
            () => return None,
        };
        Some((*at, text))
    });
    let (at, text) = wrong?;
    let before = &script.code[..at];
    let line = before.rfind('\n').map_or(0, |line| line + 1);
    Some(Problem {
        script: Some(script.id),
        line: before.matches('\n').count() + 1,
        column: before[line..].chars().count() + 1,
        text: text.into(),
    })
}

/// Which compiler it is. An update of Rust doesn't change where it is.
fn version(rustc: &Path) -> String {
    let output = quiet(rustc).arg("-vV").output();
    output.map_or(String::new(), |output| {
        String::from_utf8_lossy(&output.stdout).into_owned()
    })
}

/// Deletes what was left of earlier starts of Maximus.
fn tidy_up() {
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);
    let files = std::fs::read_dir(std::env::temp_dir());
    for file in files.into_iter().flatten().flatten() {
        let is_own = file.file_name().to_string_lossy().starts_with(FOLDER);
        let changed = file.metadata().and_then(|about| about.modified()).ok();
        let age = changed.and_then(|changed| changed.elapsed().ok());
        if is_own && age.is_some_and(|age| age > DAY) {
            let _ = std::fs::remove_dir_all(file.path());
        }
    }
}

/// The part that is the same for all scenes, made once for each compiler.
fn api(rustc: &Path) -> Result<PathBuf, Outcome> {
    static KNOWN: Mutex<Option<(String, PathBuf)>> = Mutex::new(None);
    let version = version(rustc);
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((compiler, file)) = &*known
        && *compiler == version
        && file.is_file()
    {
        return Ok(file.clone());
    }
    tidy_up();
    let folder = own_folder().map_err(not_built)?;
    let file = build_api(rustc, &folder).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&folder);
    })?;
    *known = Some((version, file.clone()));
    Ok(file)
}

fn build_api(rustc: &Path, folder: &Path) -> Result<PathBuf, Outcome> {
    std::fs::write(folder.join("maximus.rs"), API).map_err(not_built)?;
    let options = [
        "--crate-type",
        "rlib",
        "--crate-name",
        "maximus",
        "maximus.rs",
    ];
    let (worked, said) = compile(rustc, folder, &options).map_err(Outcome::Failed)?;
    if !worked {
        // The library of Rust itself is missing for WebAssembly.
        if said.contains("E0463") {
            return Err(Outcome::NoTarget(program("rustup")));
        }
        let problems = problems(&said, &[]);
        let first = problems
            .first()
            .map_or(said, |problem| problem.text.clone());
        let text = format!("The Rust compiler is not ready: {}", first.trim());
        return Err(Outcome::Failed(text));
    }
    Ok(folder.join("libmaximus.rlib"))
}

fn not_built(error: std::io::Error) -> Outcome {
    Outcome::Failed(format!("Could not build code: {error}"))
}

/// Compiles all files of a project.
pub fn build(scripts: &[Arc<ScriptAsset>]) -> Outcome {
    let Some(rustc) = program("rustc") else {
        return Outcome::NoRust;
    };
    let wrong: Vec<_> = scripts
        .iter()
        .filter_map(|file| not_allowed(file))
        .collect();
    if !wrong.is_empty() {
        return Outcome::Broken(wrong);
    }
    let start = Instant::now();
    let api = match api(&rustc) {
        Ok(api) => api,
        Err(outcome) => return outcome,
    };
    let folder = match own_folder() {
        Ok(folder) => folder,
        Err(error) => return not_built(error),
    };
    let outcome = build_in(&folder, &rustc, &api, scripts).unwrap_or_else(Outcome::Failed);
    let _ = std::fs::remove_dir_all(folder);
    log::debug!("compiled {} files in {:?}", scripts.len(), start.elapsed());
    outcome
}

fn build_in(
    folder: &Path,
    rustc: &Path,
    api: &Path,
    scripts: &[Arc<ScriptAsset>],
) -> Result<Outcome, String> {
    let failed = |error: std::io::Error| format!("Could not build code: {error}");
    let mut all = String::new();
    let mut kinds = String::new();
    for script in scripts {
        let name = &script.name;
        // After the person's code, so that its lines keep their numbers.
        let end = match calls(&script.code, &Start::ALL.map(Start::name)) {
            true => "",
            false => "pub use maximus::no_script::__script;",
        };
        let code = format!("{}\n{end}\n", script.code);
        std::fs::write(folder.join(format!("{name}.rs")), code).map_err(failed)?;
        all += &format!("pub mod {name};\n");
        kinds += &format!("{name}::__script, ");
    }
    all += &format!(
        "#[unsafe(no_mangle)] extern \"C\" fn maximus_begin() {{ maximus::begin(&[{kinds}]); }}\n"
    );
    let main = format!("{ALL}.rs");
    std::fs::write(folder.join(&main), all).map_err(failed)?;
    let api = format!("maximus={}", api.display());
    let options = ["--crate-type", "cdylib", "--extern", &api, &main];
    let (worked, said) = compile(rustc, folder, &options)?;
    if !worked {
        let problems = problems(&said, scripts);
        return Ok(match problems.is_empty() {
            true => Outcome::Failed(format!("The Rust compiler failed: {}", said.trim())),
            false => Outcome::Broken(problems),
        });
    }
    let module = std::fs::read(folder.join(format!("{ALL}.wasm"))).map_err(failed)?;
    let built = Built::read(scripts, &module)?;
    Ok(Outcome::Ready(Arc::new(built)))
}

/// The errors in what the compiler said.
fn problems(said: &str, scripts: &[Arc<ScriptAsset>]) -> Vec<Problem> {
    let script = |file: &str| {
        let name = file.strip_suffix(".rs")?;
        scripts.iter().find(|script| script.name == name)
    };
    let mut found: Vec<Problem> = Vec::new();
    for line in said.lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let text = message["message"].as_str().unwrap_or_default();
        if message["level"] != "error" || text.starts_with("aborting due to") {
            continue;
        }
        let spans = message["spans"].as_array().into_iter().flatten();
        let mut spans: Vec<_> = spans.collect();
        spans.sort_by_key(|span| span["is_primary"] != true);
        // What is wrong in a macro is shown where that is used.
        let place = spans.iter().find_map(|span| {
            let mut span = *span;
            loop {
                if let Some(script) = script(span["file_name"].as_str()?) {
                    let line = span["line_start"].as_u64()? as usize;
                    let column = span["column_start"].as_u64()? as usize;
                    // The line that was added at the end belongs to the last one of the person.
                    let last = script.code.lines().count().max(1);
                    return Some((script.id, line.min(last), column));
                }
                span = &span["expansion"]["span"];
            }
        });
        let label = spans.first().and_then(|span| span["label"].as_str());
        let help = message["children"].as_array().into_iter().flatten();
        let help = help.filter(|child| child["level"] == "help");
        let help = help.filter_map(|child| child["message"].as_str()).next();
        let mut text = text.to_string();
        for more in label.into_iter().chain(help) {
            if !text.contains(more) {
                text += &format!(". {more}");
            }
        }
        let (script, line, column) = place.map_or((None, 1, 1), |(script, line, column)| {
            (Some(script), line, column)
        });
        let problem = Problem {
            script,
            line,
            column,
            text,
        };
        if !found.contains(&problem) {
            found.push(problem);
        }
    }
    found
}

/// Words that no module can be called.
const TAKEN: [&str; 51] = [
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
    "pub", "ref", "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe",
    "use", "where", "while", "abstract", "become", "box", "do", "final", "macro", "override",
    "priv", "try", "typeof", "unsized", "virtual", "yield",
];

/// A name that code can use: `My Player.rs` becomes `my_player`.
pub fn module_name(name: &str) -> String {
    let name = name.trim();
    let name = name.strip_suffix(".rs").unwrap_or(name);
    let mut plain = String::new();
    let mut was_small = false;
    for letter in name.chars() {
        if letter.is_ascii_alphanumeric() {
            if letter.is_ascii_uppercase() && was_small {
                plain.push('_');
            }
            plain.push(letter.to_ascii_lowercase());
        } else if !plain.ends_with('_') && !plain.is_empty() {
            plain.push('_');
        }
        was_small = letter.is_ascii_lowercase() || letter.is_ascii_digit();
    }
    let plain = plain.trim_end_matches('_');
    let is_known = ["std", "core", "alloc", "maximus", ALL].contains(&plain);
    match plain {
        "" => "script".into(),
        _ if plain.starts_with(|letter: char| letter.is_ascii_digit()) => format!("script_{plain}"),
        _ if is_known || TAKEN.contains(&plain) => format!("{plain}_script"),
        _ => plain.into(),
    }
}

/// What the script of a file is called: `my_player` becomes `MyPlayer`.
fn type_name(module: &str) -> String {
    #[rustfmt::skip]
    const KNOWN: [&str; 37] = [
        "Script", "Vec3", "Object", "Key", "Hit", "Kind", "Setting", "Settings", "Value", "String",
        "Vec", "Option", "Box", "Enemy", "Game", "Body", "Timer", "Character", "Walk", "Pickup",
        "Item", "Projectile", "Flight", "Flying", "Door", "Leaf", "Swinging", "Trigger", "Zone",
        "Looking", "Spawner", "Supply", "Sound", "SoundGroup", "SoundValue", "SavedGame", "Side",
    ];
    let words = module.split('_').map(crate::editor_ui::capitalized);
    let name: String = words.collect();
    match KNOWN.contains(&name.as_str()) {
        true => format!("My{name}"),
        false => name,
    }
}

/// Marks the place for own code in a new file.
pub const OWN_CODE: &str = "// Write your code here.";

/// What a new file starts with. It already does something, and says how to play it.
fn new_code(module: &str) -> String {
    let name = type_name(module);
    format!(
        "// How to play it:
// 1. Choose the object that this code belongs to, above.
// 2. Press Play, above, or F5. Maximus compiles the code by itself.
// 3. Esc stops the game and puts everything back but the mix.

use maximus::*;

// Settings, which can be changed for each object in the Inspector.
script! {{
    /// Turns around all the time.
    pub struct {name} {{
        /// Degrees per second.
        pub speed: f32 = 90.0,
    }}
}}

impl Script for {name} {{
    /// Sixty times a second.
    fn update(&mut self, me: Object, dt: f32) {{
        me.turn(vec3(0.0, self.speed * dt, 0.0));

        {OWN_CODE} The list on the right has lines for it.
    }}

    /// When the game starts.
    fn start(&mut self, me: Object) {{
        log(format!(\"{{}} is ready\", me.name()));
    }}

    /// When another object touches this one.
    fn touched(&mut self, me: Object, other: Object) {{
        log(format!(\"{{}} touched {{}}\", other.name(), me.name()));
    }}
}}
"
    )
}

/// What a new file can start with.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Start {
    /// A script for any object, which turns it around.
    #[default]
    Script,
    /// An enemy that sees, chases and attacks the player.
    Enemy,
    /// Someone who wanders around, and says something when the player comes.
    Character,
    /// Something that the player picks up, which is counted.
    Pickup,
    /// Something that is shot, and hurts what it hits.
    Projectile,
    /// A door that opens for the player, if it isn't locked.
    Door,
    /// A place where something happens when the player goes in, such as the way to the next scene.
    Trigger,
    /// A place where new objects come from.
    Spawner,
    /// The rules of the game, which belong to no object.
    Game,
}

impl Start {
    pub const ALL: [Self; 9] = [
        Self::Script,
        Self::Enemy,
        Self::Character,
        Self::Pickup,
        Self::Projectile,
        Self::Door,
        Self::Trigger,
        Self::Spawner,
        Self::Game,
    ];
    /// Those that are an object that is ready to play.
    pub const KINDS: [Self; 7] = [
        Self::Enemy,
        Self::Character,
        Self::Pickup,
        Self::Projectile,
        Self::Door,
        Self::Trigger,
        Self::Spawner,
    ];

    /// What the menus call it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Script => "New Script",
            Self::Enemy => "Enemy",
            Self::Character => "Character",
            Self::Pickup => "Pickup",
            Self::Projectile => "Projectile",
            Self::Door => "Door",
            Self::Trigger => "Trigger",
            Self::Spawner => "Spawner",
            Self::Game => "New Game Rules",
        }
    }

    /// What it is for, in one line.
    pub fn about(self) -> &'static str {
        match self {
            Self::Script => "Code for any object",
            Self::Enemy => "Sees the player, comes closer and attacks",
            Self::Character => "Wanders around, and says something when the player comes",
            Self::Pickup => "The player picks it up, and it is counted: coins, keys, medicine",
            Self::Projectile => "Flies until it hits something, and hurts that",
            Self::Door => "Opens for the player. It can need a key",
            Self::Trigger => "A place where something happens, such as the way to the next scene",
            Self::Spawner => "A place where enemies or other objects come from",
            Self::Game => "Points, waves and everything else that belongs to no object",
        }
    }

    /// The name of its file, and of the macro in it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Script => "script",
            Self::Enemy => "enemy",
            Self::Character => "character",
            Self::Pickup => "pickup",
            Self::Projectile => "projectile",
            Self::Door => "door",
            Self::Trigger => "trigger",
            Self::Spawner => "spawner",
            Self::Game => "game",
        }
    }

    /// The code for a file with this name.
    pub fn code(self, module: &str) -> String {
        let name = type_name(module);
        match self {
            Self::Script => new_code(module),
            Self::Enemy => format!(
                "// How to play it:
// 1. Choose the object that is this enemy, above. Game > Add Ready-Made Object > Add Enemy makes one.
// 2. The scene needs someone to hunt: Game > Add Player.
// 3. Press Play, above, or F5. Esc stops the game and puts everything back but the mix.

use maximus::*;

// It already sees the player, comes closer and attacks. Write only what is different.
enemy! {{
    /// Hunts the player.
    pub struct {name} {{}}
}}

impl Enemy for {name} {{
    /// How strong this kind is. Each object can be different in the Inspector.
    fn body() -> Body {{
        Body::new().health(50.0).speed(3.0).damage(10.0)
    }}

    /// When it is close enough to the player.
    fn attack(&mut self, me: Object, target: Object) {{
        target.hurt(self.body.damage, me);

        {OWN_CODE}
    }}

    /// When it has no health left, just before it is gone.
    fn died(&mut self, me: Object) {{
        log(format!(\"{{}} is gone\", me.name()));
    }}
}}
"
            ),
            Self::Character => format!(
                "// How to play it:
// 1. Choose the object that is this character, above. Game > Add Ready-Made Object > Add Character makes one.
// 2. Press Play, above, or F5. Esc stops the game and puts everything back but the mix.

use maximus::*;

// It already wanders around its place, and looks at the player. Write only what is different.
character! {{
    /// Wanders around, and says something when the player comes.
    pub struct {name} {{
        /// What it says when the player comes close.
        pub says: String = \"Hello!\".to_string(),
    }}
}}

impl Character for {name} {{
    /// How this kind is. Each object can be different in the Inspector.
    fn walk() -> Walk {{
        Walk::new().speed(1.4).roams(6.0)
    }}

    /// When the player comes close.
    fn met(&mut self, me: Object, who: Object) {{
        show(&self.says);

        {OWN_CODE}
    }}
}}
"
            ),
            Self::Pickup => format!(
                "// How to play it:
// 1. Choose the object to pick up, above. Game > Add Ready-Made Object > Add Pickup makes one.
// 2. The scene needs someone to take it: Game > Add Player.
// 3. Press Play, above, or F5. Esc stops the game and puts everything back but the mix.

use maximus::*;

// It already turns, and is gone when the player touches it. Write only what is different.
pickup! {{
    /// The player picks it up.
    pub struct {name} {{
        /// How much health it gives back.
        pub heals: f32 = 0.0,
    }}
}}

impl Pickup for {name} {{
    /// How this kind is. Each object can be different in the Inspector.
    fn item() -> Item {{
        Item::new().counts(\"coins\").stays_taken(true)
    }}

    /// When the player takes it, just before it is gone.
    fn taken(&mut self, me: Object, by: Object) {{
        if self.heals > 0.0 {{
            by.heal(self.heals);
        }} else {{
            // What is counted is still there in the next scene.
            let now: i32 = recall(&self.item.counts);
            show(format!(\"{{}}: {{now}}\", self.item.counts));
        }}

        {OWN_CODE}
    }}
}}
"
            ),
            Self::Projectile => format!(
                "// Something that is shot. Game > Add Ready-Made Object > Add Projectile makes one, and another script
// can shoot it:
// shoot(\"Projectile\", me, me.position(), me.forward());

use maximus::*;

// It already flies, and hurts what it hits. Write only what is different.
projectile! {{
    /// Flies until it hits something, and hurts that.
    pub struct {name} {{}}
}}

impl Projectile for {name} {{
    /// How this kind flies. Each object can be different in the Inspector.
    fn flight() -> Flight {{
        Flight::new().speed(30.0).damage(20.0)
    }}

    /// When it hits something, just before it is gone.
    fn hit(&mut self, me: Object, hit: Hit) {{
        let by = self.flight.shot_by().unwrap_or(me);
        hit.object.hurt(self.flight.damage, by);

        {OWN_CODE}
    }}
}}
"
            ),
            Self::Door => format!(
                "// How to play it:
// 1. Choose the object that is the door, above. Game > Add Ready-Made Object > Add Door makes one.
// 2. The scene needs someone to open it for: Game > Add Player.
// 3. Press Play, above, or F5. Esc stops the game and puts everything back but the mix.

use maximus::*;

// It already opens when the player comes, and shuts again. Write only what is different.
door! {{
    /// Opens when the player comes. It can need a key.
    pub struct {name} {{}}
}}

impl Door for {name} {{
    /// Where it goes when it opens. Each object can be different in the Inspector.
    fn leaf() -> Leaf {{
        // .needs(\"keys\") locks it until something that counts as keys was picked up.
        Leaf::new().opens(vec3(0.0, 2.4, 0.0)).speed(3.0)
    }}

    /// When it starts to open.
    fn opened(&mut self, me: Object) {{
        {OWN_CODE}
    }}
}}
"
            ),
            Self::Trigger => format!(
                "// How to play it:
// 1. Choose the box that is this place, above. Game > Add Ready-Made Object > Add Trigger makes one.
// 2. The scene needs someone to go in: Game > Add Player.
// 3. Press Play, above, or F5. Esc stops the game and puts everything back but the mix.

use maximus::*;

// It already looks who is inside. Write only what is different.
trigger! {{
    /// Something happens when the player goes in.
    pub struct {name} {{
        /// The text that is shown.
        pub says: String = \"You are here.\".to_string(),
        /// It leads to the next scene.
        pub next_scene: bool = false,
        /// The name of the scene that it leads to instead.
        pub scene: String = String::new(),
    }}
}}

impl Trigger for {name} {{
    /// When the player goes in.
    fn entered(&mut self, me: Object, who: Object) {{
        show(&self.says);
        if !self.scene.is_empty() {{
            load_scene(&self.scene);
        }} else if self.next_scene {{
            next_scene();
        }}

        {OWN_CODE}
    }}

    /// When the player goes out again.
    fn left(&mut self, me: Object, who: Object) {{
        show(\"\");
    }}
}}
"
            ),
            Self::Spawner => format!(
                "// How to play it:
// 1. Choose the object that shows the place, above. Game > Add Ready-Made Object > Add Spawner makes one.
// 2. Press Play, above, or F5. Esc stops the game and puts everything back but the mix.

use maximus::*;

// It already brings new objects. Write only what is different.
spawner! {{
    /// New objects come from here.
    pub struct {name} {{}}
}}

impl Spawner for {name} {{
    /// What it brings, and how often. Each object can be different in the Inspector.
    fn supply() -> Supply {{
        Supply::new().brings(\"Enemy\").every(5.0).most(3)
    }}

    /// When it made a new one.
    fn brought(&mut self, me: Object, new: Object) {{
        {OWN_CODE}
    }}
}}
"
            ),
            Self::Game => format!(
                "// The rules of the game. They belong to no object, and run as soon as you press Play or F5.

use maximus::*;

game! {{
    /// Counts enemies, and brings new ones.
    pub struct {name} {{
        points: i32 = 0,
        next: Timer = Timer::new(),
    }}
}}

impl Game for {name} {{
    fn start(&mut self) {{
        show(\"Go!\");
    }}

    /// Sixty times a second.
    fn update(&mut self, dt: f32) {{
        if self.next.every(10.0, dt) {{
            // Take away the two slashes when there is an object called Enemy:
            // spawn(\"Enemy\", vec3(random(-8.0, 8.0), 1.0, -8.0));
        }}

        {OWN_CODE}
    }}

    /// When an enemy has no health left.
    fn died(&mut self, _who: Object) {{
        self.points += 1;
        show(format!(\"Points: {{}}\", self.points));
    }}
}}
"
            ),
        }
    }
}

/// The ready-made player.
pub const PLAYER: &str = include_str!("player_script.rs");

impl Object {
    pub fn has_script(&self, script: u32) -> bool {
        self.scripts.iter().any(|given| given.script == script)
    }

    /// Changes its scripts in the same way as those of another object.
    pub fn take_script_changes(&mut self, before: &[AttachedScript], after: &[AttachedScript]) {
        if before == after {
            return;
        }
        let find = |scripts: &[AttachedScript], id| {
            scripts.iter().find(|given| given.script == id).cloned()
        };
        let is_gone = |id| find(before, id).is_some() && find(after, id).is_none();
        self.scripts.retain(|given| !is_gone(given.script));
        for new in after {
            let old = find(before, new.script);
            let own = self.scripts.iter_mut().find(|own| own.script == new.script);
            match (own, old) {
                (None, None) => self.scripts.push(new.clone()),
                (Some(own), Some(old)) => {
                    let gone = old
                        .values
                        .keys()
                        .filter(|name| !new.values.contains_key(*name));
                    gone.for_each(|name| {
                        own.values.remove(name);
                    });
                    let changed = new.values.iter();
                    let changed =
                        changed.filter(|(name, value)| old.values.get(*name) != Some(*value));
                    (own.values).extend(changed.map(|(name, value)| (name.clone(), value.clone())));
                }
                _ => {}
            }
        }
    }
}

impl Document {
    pub fn script(&self, id: u32) -> Option<&Arc<ScriptAsset>> {
        self.scripts.iter().find(|script| script.id == id)
    }

    /// To change a file. Others that still hold it, such as the steps of undo, keep the old one.
    pub fn script_mut(&mut self, id: u32) -> Result<&mut ScriptAsset, String> {
        let known = self.scripts.iter_mut().find(|known| known.id == id);
        let known = known.ok_or_else(|| format!("There is no script {id}."))?;
        Ok(Arc::make_mut(known))
    }

    /// The name that a file gets: one that code can use, and that no other has.
    pub fn free_script_name(&self, name: &str, except: Option<u32>) -> String {
        let name = module_name(name);
        let is_taken = |name: &str| {
            let mut scripts = self.scripts.iter();
            scripts.any(|script| script.name == name && Some(script.id) != except)
        };
        if !is_taken(&name) {
            return name;
        }
        let base = match name.rsplit_once('_') {
            Some((base, end)) if end.parse::<u32>().is_ok() => base,
            _ => &name,
        };
        let mut names = (2..).map(|number| format!("{base}_{number}"));
        names
            .find(|name| !is_taken(name))
            .expect("there are more numbers than files")
    }

    /// Adds a file, and returns its id. Without code, it has a script to start from.
    pub fn add_script(&mut self, name: &str, code: Option<&str>) -> u32 {
        self.add_script_from(name, code.ok_or(Start::Script))
    }

    /// Adds a file with this code, or with what a new one starts with.
    pub fn add_script_from(&mut self, name: &str, code: Result<&str, Start>) -> u32 {
        let id = self.scripts.iter().map(|known| known.id).max();
        let id = id.unwrap_or(0) + 1;
        let name = self.free_script_name(name, None);
        let code = code.map_or_else(|start| start.code(&name), str::to_string);
        self.scripts.push(Arc::new(ScriptAsset {
            id,
            name,
            code,
            folder: None,
        }));
        id
    }

    /// The scene can play something that code does.
    pub fn has_running_scripts(&self) -> bool {
        self.objects.iter().any(|object| !object.scripts.is_empty())
            || (self.scripts.iter()).any(|script| script.is_game() && self.runs_rules(script.id))
    }

    /// If these rules of the game run in this scene. They run in every one, unless someone switched
    /// them off.
    pub fn runs_rules(&self, script: u32) -> bool {
        !self.rules_off.contains(&script)
    }

    /// Finds what a file can have wrong.
    pub fn check_scripts(&mut self) -> Result<(), String> {
        for (index, script) in self.scripts.iter().enumerate() {
            // Names become names of files, which must not lead anywhere else.
            if script.name != module_name(&script.name) {
                return Err(format!("{:?} is no name for a script", script.name));
            }
            let mut before = self.scripts[..index].iter();
            if before.any(|known| known.id == script.id || known.name == script.name) {
                return Err(format!("two scripts are called {}", script.name));
            }
        }
        let ids: Vec<_> = self.scripts.iter().map(|script| script.id).collect();
        self.rules_off.retain(|id| ids.contains(id));
        let reusables = self.reusables.iter_mut();
        let reusables = reusables.map(|known| &mut Arc::make_mut(known).object);
        for object in self.objects.iter_mut().chain(reusables) {
            object.scripts.retain(|given| ids.contains(&given.script));
            let mut values = object
                .scripts
                .iter()
                .flat_map(|given| given.values.values());
            if !values.all(Value::is_finite) {
                return Err(format!("a script of {} has no valid numbers", object.name));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn asset(id: u32, name: &str, code: &str) -> Arc<ScriptAsset> {
        Arc::new(ScriptAsset {
            id,
            name: name.into(),
            code: code.into(),
            folder: None,
        })
    }

    /// The tests need Rust with WebAssembly: `rustup target add wasm32-unknown-unknown`.
    pub fn built(scripts: &[Arc<ScriptAsset>]) -> Arc<Built> {
        match build(scripts) {
            Outcome::Ready(built) => built,
            other => panic!("{}", other.error(scripts).unwrap()),
        }
    }

    #[test]
    fn new_files_and_the_player_can_be_built() {
        let mut document = Document::default();
        document.add_script("My Door", None);
        document.add_script("player", Some(PLAYER));
        document.add_script("numbers", Some("pub fn double(x: f32) -> f32 { x * 2.0 }"));
        for name in ["script", "object", "key", "value", "vec"] {
            document.add_script(name, None);
        }
        for start in Start::ALL {
            let id = document.add_script_from(start.name(), Err(start));
            assert!(document.script(id).unwrap().is_kind(start));
        }
        let built = built(&document.scripts);
        let last = built.described.len() - Start::ALL.len();
        let of = |start: Start| {
            let place = Start::ALL.iter().position(|known| *known == start).unwrap();
            built.described[last + place].as_ref().unwrap()
        };
        for start in Start::KINDS {
            assert!(of(start).settings.len() > 2, "{start:?}");
        }
        let (enemy, game) = (of(Start::Enemy), of(Start::Game));
        assert!(!enemy.is_game && game.is_game);
        // What its code says, and not what every body has.
        let health = enemy.settings.iter().find(|known| known.name == "health");
        assert_eq!(health.unwrap().usual, Value::Number(50.0));
        assert_eq!(game.about, "Counts enemies, and brings new ones.");
        let about = built.described[0].as_ref().unwrap();
        assert_eq!(about.about, "Turns around all the time.");
        let speed = Setting {
            name: "speed".into(),
            about: "Degrees per second.".into(),
            usual: Value::Number(90.0),
        };
        assert_eq!(about.settings, [speed]);
        let player = built.described[1].as_ref().unwrap();
        assert!(player.settings.iter().any(|setting| setting.name == "jump"));
        assert_eq!(built.described[2], None);
    }

    #[test]
    fn mistakes_are_found_where_they_are() {
        let good = asset(1, "good", "pub fn one() -> i32 { 1 }");
        let bad = "use maximus::*;\n\nscript! {\n    pub struct Bad {\n        pub speed: f32 = 5,\n    }\n}\n\nimpl Script for Bad {}\n";
        let open = "pub fn two() {\n    let x = 1;";
        for (code, line) in [(bad, 5), (open, 2)] {
            let scripts = [good.clone(), asset(7, "bad", code)];
            let Outcome::Broken(problems) = build(&scripts) else {
                panic!("{code} was built");
            };
            assert_eq!(problems[0].script, Some(7), "{problems:?}");
            assert_eq!(problems[0].line, line, "{problems:?}");
        }
    }

    #[test]
    fn code_reads_nothing_from_the_computer() {
        for (code, line) in [
            (
                "fn a() {}\nconst A: &str = include_str!(\"/etc/hostname\");",
                2,
            ),
            ("use core::include_bytes as b;", 1),
            ("#[doc = r#include_str!(\"a\")] fn a() {}", 1),
            ("\n\n#[path = \"/etc/hostname\"] mod a;", 3),
            (
                "macro_rules! m { ($a:item) => { $a } } m!(mod /* { */ a /* { */ ;);",
                1,
            ),
            (
                "macro_rules! m { ($m:tt $n:ident {}) => { #[path = \"/a\"] $m $n; } } m!(mod a {});",
                1,
            ),
            ("const A: &str = r#\"\"include\"#; include!(\"a\");", 1),
            (
                "const A: char = '\"'; const B: &str = env!(\"HOME\"); // \"",
                1,
            ),
            ("fn a<'a>(b: &'a str) { std::env!(\"A\"); }", 1),
        ] {
            let Outcome::Broken(problems) = build(&[asset(3, "reads", code)]) else {
                panic!("{code} was built");
            };
            let place = (problems[0].script, problems[0].line);
            assert_eq!(place, (Some(3), line), "{code}: {problems:?}");
            assert!(!problems[0].text.contains("expected"), "{problems:?}");
        }
        let code = "// include_str! mod a;\npub fn include_all() {}
            const A: &str = \"env! \\\" include\"; const B: &[u8] = br\"mod\";
            /* /* mod */ include!() */ fn c<'a>(_: &'a str) -> char { 'm' }";
        built(&[asset(3, "fine", code)]);
        assert_eq!(tokens("a'").len(), 2);
        for odd in [
            "\"",
            "'",
            "'\\",
            "r#\"",
            "/*",
            "/* /*",
            "//",
            "r#",
            "ü'ü'\"ü",
        ] {
            tokens(odd);
        }
    }

    #[test]
    fn the_example_games_can_be_built() {
        for (text, files) in [
            (include_str!("../docs/coins.json"), 3),
            (include_str!("../docs/arena.json"), 6),
            (include_str!("../docs/demolition.json"), 3),
        ] {
            let mut document = Document::parse(text).unwrap();
            document.check_scripts().unwrap();
            assert_eq!(built(&document.scripts).described.len(), files);
        }
    }

    #[test]
    fn files_without_a_script_can_use_others() {
        let mut document = Document::default();
        document.add_script("lift", None);
        document.add_script("helper", Some("use crate::lift::*;\npub fn a(_: &Lift) {}"));
        assert_eq!(built(&document.scripts).described[1], None);
    }

    #[test]
    fn new_files_hide_nothing_of_the_engine() {
        let lines = API.lines().filter_map(|line| line.strip_prefix("pub "));
        let types = lines.filter_map(|line| {
            let (kind, name) = line.split_once(' ')?;
            let name = name
                .split(|letter: char| !letter.is_alphanumeric())
                .next()?;
            matches!(kind, "struct" | "enum" | "trait" | "type").then_some(name)
        });
        let types: Vec<_> = types.collect();
        assert!(types.contains(&"Sound"));
        for name in types {
            // `SoundGroup` is what a file named `sound_group` would be called.
            let parts = name.chars().enumerate().map(|(at, letter)| {
                let gap = if at > 0 && letter.is_uppercase() {
                    "_"
                } else {
                    ""
                };
                format!("{gap}{}", letter.to_lowercase())
            });
            assert_eq!(type_name(&parts.collect::<String>()), format!("My{name}"));
        }
    }

    #[test]
    fn names_are_ones_that_code_can_use() {
        let names = [
            ("My Player.rs", "my_player"),
            ("FollowCamera", "follow_camera"),
            ("move", "move_script"),
            ("../../etc/passwd", "etc_passwd"),
            ("3d", "script_3d"),
            ("Tür", "t_r"),
            ("", "script"),
        ];
        for (given, name) in names {
            assert_eq!(module_name(given), name);
            assert_eq!(module_name(name), name);
        }
        let mut document = Document::default();
        for name in ["coin", "coin_2", "coin_3"] {
            let id = document.add_script("Coin", None);
            assert_eq!(document.script(id).unwrap().name, name);
        }
    }

    #[test]
    fn values_fit_what_the_code_says() {
        let number = Value::Number(1.5);
        assert_eq!(Value::Whole(5).like(&number), Some(Value::Number(5.0)));
        assert_eq!(Value::Text("a".into()).like(&number), None);
        let values = [
            Value::Yes(true),
            Value::Whole(-3),
            number,
            Value::Vector(Vec3::new(1.0, 2.0, 3.5)),
            Value::Text("Hi there".into()),
        ];
        for value in values {
            let text = serde_json::to_string(&value).unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&text).unwrap(),
                value,
                "{text}"
            );
        }
    }
}
