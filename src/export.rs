//! Makes a game of its own from a project: a folder, or an app on a Mac, that runs without Maximus,
//! without Rust and without the project.
//!
//! It is this same program under another name. Next to it is a folder with the scenes, the files that they
//! use and the compiled code, all in one encrypted file: see packed.rs. When that folder is there, the program plays it and never shows the editor:
//! see player.rs. Everything is written next to the final place first and moved there at the end, so a
//! game that was exported before stays until the new one is complete.

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
};

use image::{ImageFormat, RgbaImage, imageops::FilterType};
use serde::{Deserialize, Serialize};

use crate::{
    document::Document,
    editor::{Editor, Level},
    install,
    model::other_files,
    packed::Packer,
    pictures::{clean, full_path},
    scripts::ScriptAsset,
    settings::PRESETS,
};

/// The folder with everything of a game, next to its program.
pub const FILES: &str = "GameFiles";
/// What is in there. `GAME` comes last, so that half a game is none.
pub const GAME: &str = "game.json";
pub const PACK: &str = "game.pack";
/// Both are in the pack, with everything that the scenes use.
pub const PROJECT: &str = "project.json";
pub const CODE: &str = "code.wasm";
pub const ICON: &str = "icon.png";
/// Changes when an older program can't read what is written here. Both always come from the same Maximus,
/// so this only finds folders that were mixed up.
pub const FORMAT: u32 = 2;
/// The sides of the icon. The largest that a Mac shows.
const ICON_SIZE: u32 = 1024;
pub const FIRST_VERSION: &str = "1.0";

/// What a game is called, and how it starts. All scenes of a project have the same.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportSettings {
    /// Nothing if it is called like the project.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// A picture for the program and its window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<PathBuf>,
    /// Who made it. Belongs to the place where it keeps what players save.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub developer: String,
    /// Nothing for the first one, `FIRST_VERSION`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// It starts in a window instead of the whole screen.
    pub windowed: bool,
    /// The preset that it starts with. Players can choose another one. Nothing for what is switched on in the
    /// Render tab when it is exported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
}

impl ExportSettings {
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    /// The name of the preset that it starts with, if one was chosen.
    pub fn preset(&self) -> Option<&'static str> {
        let chosen = self.quality.as_deref()?;
        let known = PRESETS.iter().find(|(name, _)| *name == chosen);
        known.map(|(name, _)| *name)
    }

    pub fn version(&self) -> &str {
        match self.version.trim() {
            "" => FIRST_VERSION,
            version => version,
        }
    }

    /// What is wrong with what was typed.
    pub fn problem(&self, name: &str) -> Option<&'static str> {
        if name.trim().trim_matches('.').is_empty() {
            return Some("Give the game a name.");
        }
        let name = clean(name);
        // On Linux, its program is called the same and lies next to these folders.
        if [FILES, "steam-audio"].contains(&name.as_str()) {
            return Some("The game can't have this name. Its own files are called like that.");
        }
        let parts: Vec<_> = self.version().split('.').collect();
        let is_number = |part: &&str| part.parse::<u16>().is_ok();
        (parts.len() > 3 || !parts.iter().all(is_number))
            .then_some("The version has to be up to three numbers, such as 1.0 or 1.2.5.")
    }
}

/// What the program has to know before it opens its window.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Game {
    pub format: u32,
    pub name: String,
    /// The version of Maximus that it was made with.
    pub engine: String,
    pub windowed: bool,
    /// A preset, or all techniques.
    pub quality: String,
    #[serde(default)]
    pub developer: String,
    #[serde(default)]
    pub version: String,
}

/// Everything that is needed to write a game while the editor goes on.
pub struct Order {
    /// All scenes, with the first one on top.
    pub document: Document,
    /// What the compiler made, if there is any code.
    pub code: Option<Vec<u8>>,
    pub game: Game,
    /// A picture for the program, which `gather_files` finds.
    icon: Option<PathBuf>,
    /// The folder that the game gets a folder or an app in.
    pub folder: PathBuf,
    /// The program that plays it. Only tests use another one than this.
    pub program: PathBuf,
}

/// How far it is, for the thread that shows it.
#[derive(Default)]
pub struct Progress {
    pub written: AtomicU64,
    pub all: AtomicU64,
    given_up: AtomicBool,
}

impl Progress {
    /// From 0 to 1. Nothing while it isn't known how much there is.
    pub fn part(&self) -> Option<f32> {
        let all = self.all.load(Ordering::Relaxed);
        let written = self.written.load(Ordering::Relaxed);
        (all > 0).then(|| (written as f64 / all as f64).min(1.0) as f32)
    }

    fn go_on(&self) -> Result<(), String> {
        match self.given_up.load(Ordering::Relaxed) {
            true => Err("Exporting was cancelled.".into()),
            false => Ok(()),
        }
    }
}

/// A file of the project and where it goes in the folder of the game.
#[derive(Debug, PartialEq)]
struct Copy {
    from: PathBuf,
    to: PathBuf,
}

/// Where a game with this name goes.
pub fn place_of(folder: &Path, name: &str) -> PathBuf {
    let name = clean(name);
    folder.join(match cfg!(target_os = "macos") {
        true => format!("{name}.app"),
        false => name,
    })
}

/// The folder with the files of a game that is at `place`.
pub fn files_in(place: &Path) -> PathBuf {
    match cfg!(target_os = "macos") {
        true => place.join("Contents/Resources").join(FILES),
        false => place.join(FILES),
    }
}

/// What starts the game.
pub fn program_in(place: &Path, name: &str) -> PathBuf {
    let name = clean(name);
    match cfg!(target_os = "macos") {
        true => place.join("Contents/MacOS").join(name),
        false => place.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)),
    }
}

/// Only an earlier export is ever replaced, and nothing else that has the same name.
pub fn check_place(place: &Path) -> Result<(), String> {
    let is_free = place.symlink_metadata().is_err();
    if is_free || files_in(place).join(GAME).is_file() {
        return Ok(());
    }
    Err(format!(
        "{} is there already, and it isn't a game that Maximus exported.",
        place.display()
    ))
}

impl Order {
    /// Writes the game, and returns where it is.
    pub fn write(mut self, progress: &Progress) -> Result<PathBuf, String> {
        let place = place_of(&self.folder, &self.game.name);
        check_place(&place)?;
        let copies = self.gather_files()?;
        let sizes = copies.iter().map(|copy| size_of(&copy.from));
        let all = sizes.sum::<u64>() + size_of(&self.program);
        progress.all.store(all.max(1), Ordering::Relaxed);
        progress.go_on()?;

        let failed = |error: io::Error| format!("Could not export to {}: {error}", place.display());
        fs::create_dir_all(&self.folder).map_err(failed)?;
        let beside = |what: &str| {
            let name = place.file_name().unwrap_or_default().to_string_lossy();
            place.with_file_name(format!(".{name}-{what}-{}", std::process::id()))
        };
        // The name has to end with .app, or a Mac doesn't sign it as an app.
        let (work, old) = (beside("new"), beside("before"));
        let new = work.join(place.file_name().unwrap_or_default());
        let _ = fs::remove_dir_all(&work);
        let result = self.write_to(&new, &copies, progress).and_then(|()| {
            let _ = fs::remove_dir_all(&old);
            let is_there = place.exists();
            if is_there {
                install::rename(&place, &old).map_err(|error| {
                    format!(
                        "The game from before can't be replaced, perhaps because it is still running: \
                         {error}"
                    )
                })?;
            }
            install::rename(&new, &place).map_err(|error| {
                if is_there {
                    let _ = install::rename(&old, &place);
                }
                failed(error)
            })
        });
        let _ = fs::remove_dir_all(&work);
        let _ = fs::remove_dir_all(&old);
        result.map(|()| place.clone())
    }

    fn write_to(&self, new: &Path, copies: &[Copy], progress: &Progress) -> Result<(), String> {
        let files = files_in(new);
        let write = |name: &str, bytes: &[u8]| {
            let path = files.join(name);
            fs::write(&path, bytes)
                .map_err(|error| format!("Could not write {}: {error}", path.display()))
        };
        fs::create_dir_all(&files)
            .map_err(|error| format!("Could not make {}: {error}", files.display()))?;
        let icon = self.icon.as_deref().map(read_icon);
        let icon = icon.transpose()?;
        if let Some(icon) = &icon {
            write(ICON, &png(icon)?)?;
        }
        self.pack(&files, copies, progress)?;
        let program = program_in(new, &self.game.name);
        if let Some(folder) = program.parent() {
            fs::create_dir_all(folder)
                .map_err(|error| format!("Could not make {}: {error}", folder.display()))?;
        }
        copy_file(&self.program, &program, progress)?;
        self.copy_libraries(new)?;
        let game = serde_json::to_string_pretty(&self.game).map_err(|error| error.to_string())?;
        write(GAME, game.as_bytes())?;
        finish(new, &program, &self.game, icon.as_ref())
    }

    /// Puts the scenes, the code and all files that they use into one.
    fn pack(&self, files: &Path, copies: &[Copy], progress: &Progress) -> Result<(), String> {
        let path = files.join(PACK);
        let failed = |error: io::Error| format!("Could not write {}: {error}", path.display());
        let mut packer = Packer::new(&path).map_err(failed)?;
        for copy in copies {
            progress.go_on()?;
            let unread =
                |error: io::Error| format!("Could not copy {}: {error}", copy.from.display());
            let from = fs::File::open(&copy.from).map_err(unread)?;
            let added = packer.add(&copy.to, from, &mut |bytes| {
                progress.written.fetch_add(bytes, Ordering::Relaxed);
                progress.go_on().is_ok()
            });
            progress.go_on()?;
            added.map_err(|error| {
                let (from, to) = (copy.from.display(), path.display());
                format!("Could not put {from} into {to}: {error}")
            })?;
        }
        let mut document = self.document.clone();
        document.change_files(&mut |file| *file = files.join(&file));
        let document = serde_json::to_vec(&document.for_file(&files.join(PROJECT)));
        let document = document.map_err(|error| error.to_string())?;
        let code = self.code.as_deref().map(|code| (CODE, code));
        for (name, bytes) in [(PROJECT, &document[..])].into_iter().chain(code) {
            let added = packer.add(Path::new(name), bytes, &mut |_| true);
            added.map_err(failed)?;
        }
        packer.finish().map_err(failed)?;
        progress.go_on()
    }

    /// What the program opens while it runs, and the licenses of what is given away with the game.
    fn copy_libraries(&self, new: &Path) -> Result<(), String> {
        let resources = match cfg!(target_os = "macos") {
            true => new.join("Contents/Resources"),
            false => new.into(),
        };
        // Open Image Denoise only cleans up pictures that stand still, which no game has. What the
        // processor needs to follow light is also what some graphics cards need on Windows.
        let mut names = vec!["steam-audio"];
        if cfg!(windows) {
            names.push("cpu-renderer");
        }
        for name in names {
            if let Some(from) = install::folder_beside(name, Path::new("version"))
                .or_else(|| install::folder_beside(name, Path::new("LICENSE.txt")))
            {
                copy_folder(&from, &resources.join(name))
                    .map_err(|error| format!("Could not copy {}: {error}", from.display()))?;
            }
        }
        let license = format!(
            "{} is made with Maximus, a game engine under this license:\n\n{}",
            self.game.name,
            include_str!("../LICENSE")
        );
        let path = resources.join("Maximus License.txt");
        fs::write(&path, license)
            .map_err(|error| format!("Could not write {}: {error}", path.display()))
    }

    /// Takes out what the game doesn't use, and lets the scenes name all others by their place in the
    /// folder of the game. Says at once everything that is missing.
    fn gather_files(&mut self) -> Result<Vec<Copy>, String> {
        drop_unused(&mut self.document);
        for other in &mut self.document.others {
            drop_unused(other);
        }
        strip_code(&mut self.document);
        // Nothing but the picture for the program is made of it.
        self.icon = self.document.export.icon.clone();
        let all = std::iter::once(&mut self.document.export).chain(
            self.document
                .others
                .iter_mut()
                .map(|other| &mut other.export),
        );
        all.for_each(|export| *export = Arc::default());
        let mut named = Vec::new();
        let mut seen = HashSet::new();
        self.document.change_files(&mut |file| {
            if seen.insert(file.clone()) {
                named.push(file.clone());
            }
        });
        let missing = named
            .iter()
            .chain(&self.icon)
            .filter(|file| !file.is_file());
        let missing: Vec<_> = missing.map(|file| file.display().to_string()).collect();
        if !missing.is_empty() {
            const MOST: usize = 10;
            let more = missing.len().saturating_sub(MOST);
            let mut text = format!(
                "The game can't be exported, because these files are missing:\n{}",
                missing[..missing.len().min(MOST)].join("\n")
            );
            if more > 0 {
                text += &format!("\nand {more} more");
            }
            return Err(text);
        }
        let mut copies = Vec::new();
        let mut places = HashMap::new();
        for (number, file) in named.iter().enumerate() {
            let (place, own) = copies_of(file, number)?;
            places.insert(file.clone(), place);
            copies.extend(own);
        }
        self.document
            .change_files(&mut |file| *file = places[file].clone());
        Ok(copies)
    }
}

/// Models, HDRIs and images can be in the assets without being used anywhere. Sounds stay, because scripts
/// play them by their names.
fn drop_unused(document: &mut Document) {
    let ids: Vec<_> = document.files.iter().map(|file| file.id).collect();
    for id in ids {
        if document.file_users(id).is_empty() {
            document.files.retain(|file| file.id != id);
        }
    }
    if document.screens.iter().any(|screen| screen.names_images()) {
        // Any of them can be named while the game plays.
        return;
    }
    let ids: Vec<_> = document.images.iter().map(|image| image.id).collect();
    for id in ids {
        let is_seen = document.screens_with_image(id).next().is_some();
        if !is_seen && document.readers(id).is_empty() {
            document.images.retain(|image| image.id != id);
        }
    }
}

/// Players get what the compiler made, and not the code itself.
fn strip_code(document: &mut Document) {
    let strip = |script: &Arc<ScriptAsset>| Arc::new(script.without_code());
    document.scripts = document.scripts.iter().map(strip).collect();
    for other in &mut document.others {
        other.scripts.clone_from(&document.scripts);
    }
}

/// The way from one place to another without `.` and `..`, as far as the names say it.
fn tidy(path: &Path) -> PathBuf {
    let mut tidy = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir if tidy.file_name().is_some() => {
                tidy.pop();
            }
            Component::CurDir => {}
            part => tidy.push(part),
        }
    }
    tidy
}

/// Where a file goes, and everything that has to be copied for it. Each gets a folder of its own, because
/// two of them can have the same name.
fn copies_of(file: &Path, number: usize) -> Result<(PathBuf, Vec<Copy>), String> {
    let folder = Path::new("files").join(number.to_string());
    let name = file.file_name().unwrap_or_default();
    let ending = file.extension().unwrap_or_default().to_ascii_lowercase();
    let ending = ending.to_string_lossy();
    if !["gltf", "glb", "fbx"].contains(&&*ending) {
        let to = folder.join(name);
        let from = file.into();
        return Ok((to.clone(), vec![Copy { from, to }]));
    }
    let home = tidy(file.parent().unwrap_or(Path::new("")));
    let others = other_files(file)?;
    // One that the model names but that isn't there is missing in the editor too, and was said there.
    let others = others.iter().map(|other| tidy(other));
    let others: Vec<_> = others.filter(|other| other.is_file()).collect();
    // A glTF file says where the others are as seen from itself, so they have to keep their places.
    // FBX files are also looked for next to the model.
    let mut top = home.clone();
    if ending != "fbx" {
        for other in &others {
            while !other.starts_with(&top) {
                if !top.pop() {
                    return Err(format!(
                        "{} uses {}, which is on another disk. Put both into one folder.",
                        file.display(),
                        other.display()
                    ));
                }
            }
        }
    }
    let below = |path: &Path| path.strip_prefix(&top).map(|path| folder.join(path)).ok();
    let own = below(&home.join(name)).unwrap_or_else(|| folder.join(name));
    let mut copies = vec![Copy {
        from: file.into(),
        to: own.clone(),
    }];
    let mut seen = HashSet::new();
    for other in others {
        let beside = || folder.join(other.file_name().unwrap_or_default());
        let to = below(&other).unwrap_or_else(beside);
        if seen.insert(to.clone()) {
            copies.push(Copy { from: other, to });
        }
    }
    Ok((own, copies))
}

fn size_of(path: &Path) -> u64 {
    path.metadata().map_or(0, |file| file.len())
}

fn copy_file(from: &Path, to: &Path, progress: &Progress) -> Result<(), String> {
    let failed = |error: io::Error| format!("Could not copy {}: {error}", from.display());
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder).map_err(failed)?;
    }
    let size = fs::copy(from, to).map_err(failed)?;
    // A file that can't be changed couldn't be replaced by the next export.
    let mut rights = to.metadata().map_err(failed)?.permissions();
    if rights.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        rights.set_readonly(false);
        fs::set_permissions(to, rights).map_err(failed)?;
    }
    progress.written.fetch_add(size, Ordering::Relaxed);
    Ok(())
}

fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        match entry.path().is_dir() {
            true => copy_folder(&entry.path(), &to)?,
            false => {
                fs::copy(entry.path(), to)?;
            }
        }
    }
    Ok(())
}

/// The picture in a square, with empty space around it where it isn't one.
fn read_icon(path: &Path) -> Result<RgbaImage, String> {
    let failed = |error: String| format!("Could not read the icon {}: {error}", path.display());
    let reader = image::ImageReader::open(path).map_err(|error| failed(error.to_string()))?;
    let reader = reader.with_guessed_format();
    let reader = reader.map_err(|error| failed(error.to_string()))?;
    let picture = reader.decode().map_err(|error| failed(error.to_string()))?;
    let picture = picture
        .resize(ICON_SIZE, ICON_SIZE, FilterType::CatmullRom)
        .into_rgba8();
    let mut icon = RgbaImage::new(ICON_SIZE, ICON_SIZE);
    let free = |side: u32| i64::from((ICON_SIZE - side) / 2);
    let (x, y) = (free(picture.width()), free(picture.height()));
    image::imageops::replace(&mut icon, &picture, x, y);
    Ok(icon)
}

fn png(picture: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut file = io::Cursor::new(Vec::new());
    let written = picture.write_to(&mut file, ImageFormat::Png);
    written.map_err(|error| format!("Could not make the icon: {error}"))?;
    Ok(file.into_inner())
}

/// Icons for a Mac: PNG pictures of several sizes, each after the name of its size and its length.
#[cfg(any(target_os = "macos", test))]
fn icns(icon: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut all = Vec::new();
    for (name, size) in [
        (b"ic07", 128),
        (b"ic08", 256),
        (b"ic09", 512),
        (b"ic10", 1024),
    ] {
        let small = image::imageops::resize(icon, size, size, FilterType::CatmullRom);
        let picture = png(&small)?;
        all.extend(name);
        all.extend((picture.len() as u32 + 8).to_be_bytes());
        all.extend(picture);
    }
    let mut file = b"icns".to_vec();
    file.extend((all.len() as u32 + 8).to_be_bytes());
    file.extend(all);
    Ok(file)
}

/// What the system shows about an app.
#[cfg(any(target_os = "macos", test))]
fn info(game: &Game) -> String {
    let escaped = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    // Only these letters are allowed. Others get their numbers, so that names in other alphabets differ.
    let part = |text: &str| -> String {
        let letters = text.chars().map(|letter| match letter {
            _ if letter.is_ascii_alphanumeric() => letter.to_ascii_lowercase().to_string(),
            _ if letter.is_ascii() => "-".into(),
            _ => format!("{:x}", u32::from(letter)),
        });
        letters.collect()
    };
    let parts = [&game.developer, &game.name].map(|text| part(text.trim()));
    let parts: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    let id = parts.join(".");
    let name = escaped(&clean(&game.name));
    // Projects are opened by Maximus and not by the game.
    let plist = include_str!("../assets/macos/Info.plist");
    let (mut plist, end) = (plist.to_owned(), "</dict>\n</plist>\n");
    if let Some(projects) = plist.find("\t<key>UTExportedTypeDeclarations") {
        plist.replace_range(projects.., end);
    }
    // The name comes last, because it can have any words in it.
    plist
        .replace("developer-tools", "games")
        .replace("VERSION", &game.version)
        .replace(
            "io.github.anilcharles.maximus",
            &format!("made.with.maximus.{id}"),
        )
        .replace(
            "<string>Maximus</string>\n\t<key>CFBundlePackageType",
            "<string>Icon.icns</string>\n\t<key>CFBundlePackageType",
        )
        .replace(
            "<string>Maximus</string>",
            &format!("<string>{name}</string>"),
        )
        .replace(
            "<string>maximus</string>",
            &format!("<string>{name}</string>"),
        )
}

/// What only one system needs: the icon, and the signature that a Mac asks for.
#[cfg(target_os = "macos")]
fn finish(new: &Path, _: &Path, game: &Game, icon: Option<&RgbaImage>) -> Result<(), String> {
    let failed = |error: io::Error| format!("Could not finish the app: {error}");
    let contents = new.join("Contents");
    let icon = match icon {
        Some(icon) => icons_with_space(icon),
        None => crate::app_icon::picture(),
    };
    // Info.plist names it.
    let file = contents.join("Resources/Icon.icns");
    fs::write(file, icns(&icon)?).map_err(failed)?;
    fs::write(contents.join("Info.plist"), info(game)).map_err(failed)?;
    // What the Finder notes about files that were copied would keep it from being signed.
    let mut notes = std::process::Command::new("/usr/bin/xattr");
    notes.arg("-cr").arg(new).status().map_err(failed)?;
    // The signature of Maximus doesn't fit any more. Every Mac comes with this program.
    let output = std::process::Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-"])
        .arg(new)
        .output()
        .map_err(failed)?;
    match output.status.success() {
        true => Ok(()),
        false => Err(format!(
            "The app could not be signed, so no Mac would start it: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

/// Icons on a Mac have empty space around them, or they look larger than the others in the Dock.
#[cfg(target_os = "macos")]
fn icons_with_space(icon: &RgbaImage) -> RgbaImage {
    let size = ICON_SIZE * 412 / 512;
    let small = image::imageops::resize(icon, size, size, FilterType::CatmullRom);
    let mut with_space = RgbaImage::new(ICON_SIZE, ICON_SIZE);
    let edge = i64::from((ICON_SIZE - size) / 2);
    image::imageops::replace(&mut with_space, &small, edge, edge);
    with_space
}

#[cfg(windows)]
fn finish(_: &Path, program: &Path, game: &Game, icon: Option<&RgbaImage>) -> Result<(), String> {
    let bytes = fs::read(program).map_err(|error| error.to_string())?;
    let bytes = with_resources(&bytes, game, icon)?;
    fs::write(program, bytes).map_err(|error| format!("Could not finish the program: {error}"))
}

/// The same program for Windows with another icon, and another name in the Task Manager.
#[cfg(windows)]
fn with_resources(
    program: &[u8],
    game: &Game,
    icon: Option<&RgbaImage>,
) -> Result<Vec<u8>, String> {
    let failed = |error: &dyn std::fmt::Display| {
        format!("The program could not get its name and icon: {error}")
    };
    let mut image = editpe::Image::parse(program).map_err(|error| failed(&error))?;
    let mut resources = image.resource_directory().cloned().unwrap_or_default();
    if let Some(icon) = icon {
        let icon = image::DynamicImage::ImageRgba8(icon.clone());
        resources
            .remove_main_icon()
            .map_err(|error| failed(&error))?;
        resources
            .set_main_icon(icon)
            .map_err(|error| failed(&error))?;
    }
    if let Some(mut about) = resources
        .get_version_info()
        .map_err(|error| failed(&error))?
    {
        let mut numbers = game
            .version
            .split('.')
            .map(|part| part.parse().unwrap_or(0));
        let mut next = || numbers.next().unwrap_or(0_u32);
        let (first, second, third) = (next(), next(), next());
        about.info.file_version.major = first << 16 | second;
        about.info.file_version.minor = third << 16;
        about.info.product_version = about.info.file_version;
        for table in &mut about.strings {
            for (key, text) in [
                ("ProductName", &game.name),
                ("FileDescription", &game.name),
                ("CompanyName", &game.developer),
                ("ProductVersion", &game.version),
                ("FileVersion", &game.version),
            ] {
                table.strings.insert(key.into(), text.clone());
            }
        }
        resources
            .set_version_info(&about)
            .map_err(|error| failed(&error))?;
    }
    line_up(resources.root_mut());
    image
        .set_resource_directory(resources)
        .map_err(|error| failed(&error))?;
    Ok(image.data().to_vec())
}

/// Windows expects everything at places that can be divided by eight, which editpe doesn't see to. Names
/// and what is stored have any length, so the icon gets a number, and zeros follow on what is too short.
#[cfg(windows)]
fn line_up(table: &mut editpe::ResourceTable) {
    let names: Vec<_> = table.entries().into_iter().cloned().collect();
    for name in names {
        if let editpe::ResourceEntryName::Name(_) = name
            && let Some(entry) = table.remove(&name)
        {
            table.insert(editpe::ResourceEntryName::ID(1), entry);
        }
    }
    let names: Vec<_> = table.entries().into_iter().cloned().collect();
    for name in names {
        let Some(entry) = table.get_mut(&name) else {
            continue;
        };
        if let Some(inner) = entry.as_table_mut() {
            line_up(inner);
        } else if let Some(stored) = entry.as_data_mut() {
            let mut bytes = stored.data().to_vec();
            bytes.resize(bytes.len().next_multiple_of(8), 0);
            stored.set_data(bytes);
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn finish(_: &Path, _: &Path, _: &Game, _: Option<&RgbaImage>) -> Result<(), String> {
    Ok(())
}

/// A game that is being written in another thread.
pub struct Exporting {
    pub progress: Arc<Progress>,
    answer: mpsc::Receiver<Result<PathBuf, String>>,
}

impl Exporting {
    fn start(order: Order) -> Self {
        let progress = Arc::new(Progress::default());
        let (sender, answer) = mpsc::channel();
        let shown = progress.clone();
        std::thread::spawn(move || {
            let _ = sender.send(order.write(&shown));
        });
        Self { progress, answer }
    }

    pub fn cancel(&self) {
        self.progress.given_up.store(true, Ordering::Relaxed);
    }

    /// Before Maximus ends. Otherwise half a game would stay in a hidden folder.
    pub fn cancel_and_wait(&self) {
        self.cancel();
        let _ = self.answer.recv_timeout(std::time::Duration::from_secs(20));
    }
}

impl Editor {
    /// What the game is called if nobody gave it another name.
    pub fn game_name(&self) -> String {
        match self.document.export.name.trim() {
            "" => self.name(),
            name => name.into(),
        }
    }

    /// Everything that is needed to export the project as it is now, also if it isn't saved. `code` is what
    /// the compiler made.
    fn export_order(&self, folder: &Path) -> Result<Order, String> {
        if self.example.is_some() {
            return Err("Examples can't be exported. Use File > Edit a Copy first.".into());
        }
        if self.exporting.is_some() {
            return Err("Another game is being exported. Wait until it is done.".into());
        }
        if let Some(problem) = self.document.export.problem(&self.game_name()) {
            return Err(problem.into());
        }
        let document = self.in_order();
        let all = std::iter::once(&document).chain(&document.others);
        let code = match all.into_iter().any(Document::has_running_scripts) {
            false => None,
            true => match self.builds.outcome(&document.scripts) {
                Some(crate::scripts::Outcome::Ready(built)) => Some(built.module.code.clone()),
                Some(outcome) => {
                    let why = outcome.error(&document.scripts).unwrap_or_default();
                    return Err(format!("The code of the game has to work first.\n{why}"));
                }
                None => return Err("The code is still being compiled.".into()),
            },
        };
        let settings = &document.export;
        let game = Game {
            format: FORMAT,
            name: self.game_name(),
            engine: crate::update::VERSION.into(),
            windowed: settings.windowed,
            quality: (settings.preset()).map_or_else(|| self.settings.to_string(), String::from),
            developer: settings.developer.trim().into(),
            version: settings.version().into(),
        };
        let program = std::env::current_exe().and_then(|program| program.canonicalize());
        let program = program.map_err(|error| format!("Maximus can't find itself: {error}"))?;
        let folder = full_path(&folder.to_string_lossy());
        let folder = std::path::absolute(folder).map_err(|error| error.to_string())?;
        Ok(Order {
            code,
            game,
            icon: None,
            folder,
            program,
            document,
        })
    }

    /// Exports now, for AI tools and the command line.
    pub fn export_now(&mut self, folder: &Path) -> Result<PathBuf, String> {
        if !self.document.scripts.is_empty() {
            self.builds.wait(&self.document.scripts);
        }
        let place = self.export_order(folder)?.write(&Progress::default())?;
        self.say(Level::Info, format!("Exported {}", place.display()));
        Ok(place)
    }

    /// Exports while the editor goes on. `go_on_exporting` says how it went.
    pub fn start_export(&mut self, folder: &Path) {
        match self.export_order(folder) {
            Ok(order) => self.exporting = Some(Exporting::start(order)),
            Err(error) => self.fail(error),
        }
    }

    /// Call for every frame. Returns where the game is once it is complete.
    pub fn go_on_exporting(&mut self) -> Option<PathBuf> {
        let exporting = self.exporting.as_ref()?;
        let answer = match exporting.answer.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("Exporting stopped.".into()),
        };
        let was_cancelled = exporting.progress.go_on().is_err();
        self.exporting = None;
        match answer {
            Ok(place) => {
                self.say(Level::Info, format!("Exported {}", place.display()));
                Some(place)
            }
            Err(error) => {
                match was_cancelled {
                    true => self.say(Level::Info, error),
                    false => self.fail(error),
                }
                None
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::{editor::Command, model::tests::write_square, packed, scene_tabs::SceneAct};

    /// Says in which scene it is, and how many it was in.
    const WALKS_ON: &str = "use maximus::*;
game! { pub struct Rules { steps: i32 = 0, } }
impl Game for Rules {
    fn start(&mut self) {
        show(format!(\"{} {}\", scene_name(), count(\"scenes\", 1)));
    }
    fn update(&mut self, _dt: f32) {
        self.steps += 1;
        if self.steps == 3 && scene_name() != \"Second\" {
            next_scene();
        }
    }
}";

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("maximus-{name}-{}", std::process::id()));
        fs::remove_dir_all(&folder).ok();
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// Two scenes with a model and code, seen from the second one.
    fn project(name: &str) -> (Editor, PathBuf) {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        let run = |editor: &mut Editor, command| {
            editor.run_now(command);
            assert_eq!(editor.alert, None);
            editor.finish_frame(false);
        };
        run(
            &mut editor,
            Command::Scene(SceneAct::Rename(0, "First".into())),
        );
        let model = write_square(name, [0, 1, 2, 0, 2, 3]);
        editor.import_file(&model).unwrap();
        let (placed, _) = editor.placed_model(&model, None, None).unwrap();
        editor.add(placed);
        editor.document.add_script("rules", Some(WALKS_ON));
        run(&mut editor, Command::Scene(SceneAct::Add));
        run(
            &mut editor,
            Command::Scene(SceneAct::Rename(1, "Second".into())),
        );
        (editor, model)
    }

    /// Something small. Only Linux takes what isn't a program.
    fn program(folder: &Path) -> PathBuf {
        if !cfg!(target_os = "linux") {
            return std::env::current_exe().unwrap();
        }
        let program = folder.join("program");
        fs::write(&program, "program").unwrap();
        program
    }

    /// An exported game of two scenes, for other tests too. The folder is the one it is in.
    pub fn exported(name: &str) -> (PathBuf, PathBuf) {
        let (mut editor, model) = project(name);
        let folder = folder(&format!("{name}-game"));
        Arc::make_mut(&mut editor.document.export).name = "My: Game".into();
        editor.builds.wait(&editor.document.scripts);
        let mut order = editor.export_order(&folder).unwrap();
        order.program = program(&folder);
        let place = order.write(&Progress::default());
        fs::remove_dir_all(model.parent().unwrap()).unwrap();
        (folder, place.unwrap())
    }

    #[test]
    fn a_game_has_everything_it_needs_and_no_code() {
        let (folder, place) = exported("whole");
        let program = program_in(&place, "My: Game");
        if cfg!(target_os = "linux") {
            assert_eq!(fs::read(program).unwrap(), b"program");
        } else {
            // It still starts with its new name, icon and signature.
            let mut started = std::process::Command::new(program);
            let output = started.arg("--list").output().unwrap();
            assert!(output.status.success(), "{output:?}");
        }
        let files = files_in(&place);
        let game: Game = serde_json::from_slice(&fs::read(files.join(GAME)).unwrap()).unwrap();
        assert_eq!((game.name.as_str(), game.windowed), ("My: Game", false));
        // Everything else is in the pack, where nobody can read it.
        let names = fs::read_dir(&files).unwrap().flatten();
        let mut names: Vec<_> = names.map(|file| file.file_name()).collect();
        names.sort();
        assert_eq!(names, [GAME, PACK]);
        let stored = fs::read(files.join(PACK)).unwrap();
        for text in ["objects", "square.gltf", "IHDR", "\0asm\x01\0\0\0"] {
            let has = |part: &[u8]| part == text.as_bytes();
            assert!(!stored.windows(text.len()).any(has), "{text}");
        }
        packed::mount(&files.join(PACK)).unwrap();
        let text = packed::read_to_string(&files.join(PROJECT)).unwrap();
        assert!(!text.contains("next_scene"), "{text}");
        // Nothing says where it was made.
        let home = std::env::temp_dir();
        assert!(!text.contains(&*home.to_string_lossy()), "{text}");
        let document = Document::open(&files.join(PROJECT)).unwrap();
        assert_eq!(
            (document.name.as_str(), document.others.len()),
            ("First", 1)
        );
        let model = &document.files[0].file;
        assert!(packed::is_file(model) && !model.exists());
        for other in ["a.png", "square.bin"] {
            assert!(packed::is_file(&model.with_file_name(other)), "{other}");
        }
        assert!(crate::model::Model::open(model, None).is_ok());
        // Nothing is left of writing it.
        let names = fs::read_dir(&folder).unwrap();
        let hidden = |name: &fs::DirEntry| name.file_name().to_string_lossy().starts_with('.');
        assert_eq!(names.flatten().filter(hidden).count(), 0);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn only_an_earlier_game_is_replaced() {
        let folder = folder("replaced");
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        Arc::make_mut(&mut editor.document.export).name = "Game".into();
        let program = program(&folder);
        let export = |editor: &Editor| {
            let mut order = editor.export_order(&folder)?;
            order.program.clone_from(&program);
            order.write(&Progress::default())
        };
        let place = place_of(&folder, "Game");
        fs::create_dir_all(&place).unwrap();
        fs::write(place.join("letter.txt"), "mine").unwrap();
        assert!(export(&editor).unwrap_err().contains("isn't a game"));
        assert_eq!(fs::read(place.join("letter.txt")).unwrap(), b"mine");
        fs::remove_dir_all(&place).unwrap();
        assert_eq!(export(&editor).unwrap(), place);
        fs::write(files_in(&place).join("old.txt"), "old").unwrap();
        export(&editor).unwrap();
        assert!(!files_in(&place).join("old.txt").exists());
        // One that is given up leaves the one from before.
        let order = editor.export_order(&folder).unwrap();
        let progress = Progress::default();
        progress.given_up.store(true, Ordering::Relaxed);
        order.write(&progress).unwrap_err();
        assert!(files_in(&place).join(GAME).is_file());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_is_missing_is_said_before_anything_is_written() {
        let (mut editor, model) = project("missing");
        let folder = folder("missing-game");
        editor.builds.wait(&editor.document.scripts);
        fs::remove_dir_all(model.parent().unwrap()).unwrap();
        let order = editor.export_order(&folder).unwrap();
        let error = order.write(&Progress::default()).unwrap_err();
        assert!(error.contains("square.gltf"), "{error}");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        Arc::make_mut(&mut editor.document.export).version = "1.x".into();
        let error = editor.export_order(&folder).err().unwrap();
        assert!(error.contains("version"), "{error}");
        Arc::make_mut(&mut editor.document.export).version.clear();
        // So is code that doesn't work.
        let id = editor.document.scripts[0].id;
        editor.document.script_mut(id).unwrap().code += "\nlet";
        editor.builds.wait(&editor.document.scripts);
        let error = editor.export_order(&folder).err().unwrap();
        assert!(error.contains("code of the game"), "{error}");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_game_starts_as_the_render_tab_says() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        editor.settings = Settings::parse("high+wind+manylights").unwrap();
        // The place can be typed as seen from the folder where Maximus was started.
        let order = editor.export_order(Path::new("games")).unwrap();
        assert!(order.folder.is_absolute());
        assert_eq!(
            Settings::remembered(&order.game.quality),
            Some(editor.settings)
        );
        Arc::make_mut(&mut editor.document.export).quality = Some("low".into());
        let order = editor.export_order(Path::new("games")).unwrap();
        assert_eq!(order.game.quality, "low");
    }

    #[test]
    fn images_that_nothing_shows_stay_out() {
        let (mut editor, model) = project("unused");
        let image = model.with_file_name("a.png");
        editor.run_now(Command::Material(crate::material_editor::Act::ImportFile(
            image,
        )));
        assert_eq!(editor.document.images.len(), 1);
        drop_unused(&mut editor.document);
        assert!(editor.document.images.is_empty());
        fs::remove_dir_all(model.parent().unwrap()).unwrap();
    }

    #[test]
    fn files_keep_their_places_around_a_model() {
        let folder = folder("places");
        let model = folder.join("models/a/square.gltf");
        fs::create_dir_all(model.parent().unwrap()).unwrap();
        fs::create_dir_all(folder.join("models/textures")).unwrap();
        let made = write_square("places-from", [0, 1, 2, 0, 2, 3]);
        let text = fs::read_to_string(&made).unwrap();
        fs::write(&model, text.replace("\"a.png\"", "\"../textures/a.png\"")).unwrap();
        let from = made.parent().unwrap();
        fs::copy(from.join("square.bin"), model.with_file_name("square.bin")).unwrap();
        fs::copy(from.join("a.png"), folder.join("models/textures/a.png")).unwrap();
        let (place, copies) = copies_of(&model, 4).unwrap();
        assert_eq!(place, Path::new("files/4/a/square.gltf"));
        let mut to: Vec<_> = copies.into_iter().map(|copy| copy.to).collect();
        to.sort();
        let expected = ["a/square.bin", "a/square.gltf", "textures/a.png"];
        assert_eq!(to, expected.map(|name| Path::new("files/4").join(name)));
        fs::remove_dir_all(from).unwrap();
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_mac_gets_icons_and_what_it_shows_about_the_app() {
        let icon = RgbaImage::from_pixel(64, 64, image::Rgba([200, 30, 30, 255]));
        let file = icns(&icon).unwrap();
        assert_eq!(&file[..4], b"icns");
        assert_eq!(file[4..8], (file.len() as u32).to_be_bytes());
        let game = Game {
            format: FORMAT,
            name: "Cat & VERSION".into(),
            engine: String::new(),
            windowed: false,
            quality: String::new(),
            developer: "Übung".into(),
            version: "1.2".into(),
        };
        let info = info(&game);
        assert!(
            info.contains("<string>Cat &amp; VERSION</string>"),
            "{info}"
        );
        assert!(
            info.contains("made.with.maximus.dcbung.cat---version<"),
            "{info}"
        );
        assert!(info.contains("IconFile</key><string>Icon.icns<"), "{info}");
        assert!(!info.contains(">maximus<") && !info.contains("Document"));
        assert!(info.ends_with("<true/>\n</dict>\n</plist>\n"), "{info}");
        assert!(
            info.contains("<string>1.2<")
                && !info.contains("<string>VERSION")
                && !info.contains(">maximus<"),
            "{info}"
        );
    }
}
