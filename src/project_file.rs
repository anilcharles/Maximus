//! The files of projects, and letting the system open them with Maximus on a double click.
//!
//! On a Mac, the app says in `assets/macos/Info.plist` which files it opens. Windows and Linux are told by
//! a release when it starts, because nothing installs it there. `--register` does it for a build from source.

use std::path::{Path, PathBuf};

/// Projects have an ending of their own, so that a double click opens them here and not as text.
pub const ENDING: &str = "maximus";
/// What projects were called in version 0.1.0. They still open, and are saved as they were.
pub const OLD_ENDING: &str = "json";

pub fn is_project(path: &Path) -> bool {
    path.extension().is_some_and(|ending| {
        ending.eq_ignore_ascii_case(ENDING) || ending.eq_ignore_ascii_case(OLD_ENDING)
    })
}

/// Not every system adds the ending to a name typed without it, and then the project would not be
/// listed when opening one.
pub fn with_ending(path: &Path) -> PathBuf {
    if is_project(path) {
        return path.into();
    }
    let mut path = path.as_os_str().to_owned();
    path.push(".");
    path.push(ENDING);
    path.into()
}

/// The name of a project as that of its folder. Windows leaves dots and spaces at the end out.
fn folder_name(file: &Path) -> String {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    name.trim_end_matches(['.', ' ']).into()
}

/// Where a new project is saved: in a folder of its own, so that agents and everything else that works in
/// the folder of a project find only what belongs to it.
pub fn in_own_folder(location: &Path, name: &str) -> PathBuf {
    let file = with_ending(&location.join(name));
    let name = file.file_name().unwrap_or_default();
    let own = match folder_name(&file) {
        own if own.is_empty() => format!("{} Project", name.display()),
        own => own,
    };
    location.join(own).join(name)
}

/// The folder that holds this project, or the folder of its own that it is in.
pub fn location_of(file: &Path) -> Option<&Path> {
    let folder = file.parent()?;
    let is_own = folder
        .file_name()
        .is_some_and(|name| *name == *folder_name(file));
    if is_own {
        folder.parent()
    } else {
        Some(folder)
    }
}

/// Whether nothing is in the way of a folder with this path.
pub fn is_free(folder: &Path) -> bool {
    if folder.is_symlink() {
        return false;
    }
    match folder.read_dir() {
        // The Finder leaves this in folders that were looked at.
        Ok(mut inside) => inside.all(|file| file.is_ok_and(|file| file.file_name() == ".DS_Store")),
        // Making it says what is wrong with the others.
        Err(error) => error.kind() != std::io::ErrorKind::NotADirectory,
    }
}

/// The project that is there under this name, whichever ending it has.
pub fn existing(path: &Path) -> Option<PathBuf> {
    let file = with_ending(path);
    let old = file.with_extension(OLD_ENDING);
    [file, old].into_iter().find(|file| file.exists())
}

/// Lets a double click on a project open this Maximus. Does nothing if it does already.
pub fn register() -> std::io::Result<()> {
    system::register()
}

/// The same when Maximus starts. Only releases do, and a Mac app that is not known yet, or that
/// an update replaced.
pub fn register_at_start() {
    if !cfg!(target_os = "macos") && !crate::update::is_release() {
        return;
    }
    // The programs that Linux needs for it can take a second.
    std::thread::spawn(|| {
        if let Err(error) = register() {
            log::warn!("a double click on a project won't open Maximus: {error}");
        }
    });
}

#[cfg(target_os = "macos")]
pub use system::{listen, take_opened};

#[cfg(target_os = "macos")]
mod system {
    use std::{
        io,
        path::PathBuf,
        sync::{Mutex, PoisonError},
    };

    use objc2::{
        MainThreadMarker,
        encode::{Encode, Encoding},
        ffi::class_addMethod,
        runtime::{AnyClass, AnyObject, Imp, Sel},
        sel,
    };
    use objc2_app_kit::NSApplication;
    use objc2_foundation::{
        NSArray, NSBundle, NSDictionary, NSString, NSURL, NSUserDefaults, ns_string,
    };

    /// A Mac doesn't name the file on the command line. It tells the app, also one that runs already.
    static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn LSRegisterURL(url: *const NSURL, update: u8) -> i32;
    }

    pub fn register() -> io::Result<()> {
        let bundle = NSBundle::mainBundle();
        if bundle.bundleIdentifier().is_none() {
            return Err(io::Error::other(
                "a Mac only opens files with an app, which .github/mac_app.sh makes",
            ));
        }
        let url = bundle.bundleURL();
        // SAFETY: an NSURL is a CFURL too, and it lives until the end of this.
        match unsafe { LSRegisterURL(&*url, 0) } {
            0 => Ok(()),
            error => Err(io::Error::other(format!("Launch Services says {error}"))),
        }
    }

    type OpenUrls = extern "C-unwind" fn(&AnyObject, Sel, &NSApplication, &NSArray<NSURL>);

    extern "C-unwind" fn open_urls(
        _: &AnyObject,
        _: Sel,
        _: &NSApplication,
        urls: &NSArray<NSURL>,
    ) {
        let paths = urls.iter().filter(|url| url.isFileURL());
        let paths = paths.filter_map(|url| Some(PathBuf::from(url.path()?.to_string())));
        let mut opened = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
        opened.extend(paths.filter(|path| super::is_project(path)));
    }

    /// Call between making the event loop and running it. winit has a delegate of its own that it
    /// can't do without, so that one learns what to do with files.
    pub fn listen() {
        let Some(main_thread) = MainThreadMarker::new() else {
            return;
        };
        // Otherwise the words of the command line would be opened as files too.
        let no = NSDictionary::from_slices::<NSString>(
            &[ns_string!("NSTreatUnknownArgumentsAsOpen")],
            &[ns_string!("NO") as &AnyObject],
        );
        // SAFETY: the values are strings, which settings can have.
        unsafe { NSUserDefaults::standardUserDefaults().registerDefaults(&no) };

        let app = NSApplication::sharedApplication(main_thread);
        let Some(delegate) = app.delegate() else {
            return log::warn!("there is no delegate that could open files");
        };
        let object: &AnyObject = delegate.as_ref();
        let class: *const AnyClass = object.class();
        let (nothing, id, name) = (Encoding::Void, Encoding::Object, Sel::ENCODING);
        let types = format!("{nothing}{id}{name}{id}{id}\0");
        // SAFETY: the function takes and returns what the method of this name does, which is also
        // what `types` says, with a zero at its end.
        let added = unsafe {
            class_addMethod(
                class.cast_mut(),
                sel!(application:openURLs:),
                std::mem::transmute::<OpenUrls, Imp>(open_urls),
                types.as_ptr().cast(),
            )
        };
        if !added.as_bool() {
            log::warn!("files can't be opened with a double click");
        }
        // The app may have looked already at what its delegate can do.
        app.setDelegate(None);
        app.setDelegate(Some(&delegate));
    }

    /// The project that was double clicked last, once.
    pub fn take_opened() -> Option<PathBuf> {
        let mut opened = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
        opened.drain(..).next_back()
    }
}

#[cfg(windows)]
mod system {
    use std::{ffi::c_void, io, path::Path, ptr::null};

    const CLASSES: &str = r"Software\Classes";
    /// The type of the files.
    const KIND: &str = "Maximus.Project";

    const CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
    const TEXT: u32 = 1;
    const ONLY_TEXT: u32 = 2;
    const KINDS_CHANGED: i32 = 0x0800_0000;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegSetKeyValueW(
            root: isize,
            key: *const u16,
            value: *const u16,
            kind: u32,
            data: *const c_void,
            size: u32,
        ) -> u32;
        fn RegGetValueW(
            root: isize,
            key: *const u16,
            value: *const u16,
            kinds: u32,
            kind: *mut u32,
            data: *mut c_void,
            size: *mut u32,
        ) -> u32;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHChangeNotify(event: i32, flags: u32, first: *const c_void, second: *const c_void);
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// The main value of a key, if it is a short text.
    fn read(key: &str) -> Option<String> {
        let mut text = [0_u16; 2048];
        let mut size = size_of_val(&text) as u32;
        // SAFETY: the key ends with a zero, and `size` says how many bytes there is room for.
        let error = unsafe {
            RegGetValueW(
                CURRENT_USER,
                wide(key).as_ptr(),
                null(),
                ONLY_TEXT,
                std::ptr::null_mut(),
                text.as_mut_ptr().cast(),
                &mut size,
            )
        };
        let text = text.split(|letter| *letter == 0).next()?;
        (error == 0).then(|| String::from_utf16_lossy(text))
    }

    fn write(key: &str, text: &str) -> io::Result<()> {
        let data = wide(text);
        // SAFETY: both texts end with a zero, and the size is that of `data` in bytes.
        let error = unsafe {
            RegSetKeyValueW(
                CURRENT_USER,
                wide(key).as_ptr(),
                null(),
                TEXT,
                data.as_ptr().cast(),
                size_of_val(&*data) as u32,
            )
        };
        match error {
            0 => Ok(()),
            error => Err(io::Error::from_raw_os_error(error as i32)),
        }
    }

    /// Returns whether anything was new.
    fn register_in(classes: &str, program: &Path) -> io::Result<bool> {
        let program = program.display();
        let keys = [
            (KIND.into(), "Maximus Project".into()),
            (format!(r"{KIND}\DefaultIcon"), format!("\"{program}\",0")),
            (
                format!(r"{KIND}\shell\open\command"),
                format!("\"{program}\" --open \"%1\""),
            ),
            // Last, when all that it needs is there.
            (format!(".{}", super::ENDING), KIND.into()),
        ];
        let mut is_new = false;
        for (key, text) in keys {
            let key: String = format!(r"{classes}\{key}");
            let text: String = text;
            if read(&key).as_ref() != Some(&text) {
                write(&key, &text)?;
                is_new = true;
            }
        }
        Ok(is_new)
    }

    pub fn register() -> io::Result<()> {
        if register_in(CLASSES, &std::env::current_exe()?)? {
            // SAFETY: this event comes with nothing else.
            unsafe { SHChangeNotify(KINDS_CHANGED, 0, null(), null()) };
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn RegDeleteTreeW(root: isize, key: *const u16) -> u32;
        }

        #[test]
        fn windows_learns_which_program_opens_projects() {
            let classes = format!(r"Software\MaximusTest{}", std::process::id());
            let program = Path::new(r"C:\Some Games\Größe\maximus.exe");
            assert!(register_in(&classes, program).unwrap());
            assert!(!register_in(&classes, program).unwrap());
            assert_eq!(read(&format!(r"{classes}\.maximus")).unwrap(), KIND);
            assert_eq!(
                read(&format!(r"{classes}\{KIND}\shell\open\command")).unwrap(),
                r#""C:\Some Games\Größe\maximus.exe" --open "%1""#
            );
            // It was moved.
            assert!(register_in(&classes, Path::new(r"D:\maximus.exe")).unwrap());
            // SAFETY: the key was made above, and its name ends with a zero.
            let error = unsafe { RegDeleteTreeW(CURRENT_USER, wide(&classes).as_ptr()) };
            assert_eq!(error, 0);
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use std::{
        env, fs, io,
        path::{Path, PathBuf},
        process::{Command, Stdio},
    };

    use crate::app_icon;

    const KIND: &str = "application/x-maximus-project";

    /// Where programs of one person are listed.
    fn data_folder() -> Option<PathBuf> {
        let named = env::var_os("XDG_DATA_HOME").map(PathBuf::from);
        named
            .filter(|folder| folder.is_absolute())
            .or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".local/share")))
    }

    /// A path as the command of a desktop entry. The marks of its quotes are marked once more, because
    /// the file has such marks of its own.
    fn quoted(program: &str) -> String {
        let mut text = String::from("\"");
        for letter in program.chars() {
            match letter {
                '\\' => text.push_str(r"\\\\"),
                '"' | '`' | '$' => text.extend([r"\\", letter.encode_utf8(&mut [0; 4])]),
                '%' => text.push_str("%%"),
                _ => text.push(letter),
            }
        }
        text + "\""
    }

    /// Returns whether anything was new.
    fn register_in(data: &Path, program: &str) -> io::Result<bool> {
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=Maximus\nComment=Make 3D games\n\
             Exec={} --open %f\nIcon=maximus\nCategories=Development;\n\
             MimeType={KIND};\n",
            quoted(program)
        );
        let kind = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n\
             <mime-type type=\"{KIND}\">\n<comment>Maximus Project</comment>\n\
             <icon name=\"maximus\"/>\n<glob pattern=\"*.{}\"/>\n</mime-type>\n</mime-info>\n",
            super::ENDING
        );
        let files = [
            ("mime/packages/io.github.anilcharles.maximus.xml", kind),
            ("applications/io.github.anilcharles.maximus.desktop", entry),
        ];
        let mut is_new = false;
        let icon = data.join("icons/hicolor/256x256/apps/maximus.png");
        if !icon.exists() {
            fs::create_dir_all(icon.parent().unwrap_or(data))?;
            app_icon::save(&icon).map_err(io::Error::other)?;
        }
        for (name, text) in files {
            let file = data.join(name);
            if fs::read_to_string(&file).is_ok_and(|known| known == text) {
                continue;
            }
            fs::create_dir_all(file.parent().unwrap_or(data))?;
            fs::write(&file, text)?;
            is_new = true;
        }
        Ok(is_new)
    }

    pub fn register() -> io::Result<()> {
        let data = data_folder().ok_or_else(|| io::Error::other("there is no home folder"))?;
        let program = env::current_exe()?;
        let program = (program.to_str())
            .filter(|path| !path.contains('\n'))
            .ok_or_else(|| io::Error::other("the folder of Maximus has an unusual name"))?;
        if !register_in(&data, program)? {
            return Ok(());
        }
        for (command, folder) in [
            ("update-mime-database", "mime"),
            ("update-desktop-database", "applications"),
        ] {
            let status = Command::new(command)
                .arg(data.join(folder))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            // Some desktops do without them.
            if !status.as_ref().is_ok_and(|status| status.success()) {
                log::warn!("{command} did not work: {status:?}");
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn linux_learns_which_program_opens_projects() {
            let data = env::temp_dir().join(format!("maximus-register-{}", std::process::id()));
            assert!(register_in(&data, "/opt/My Games/maximus").unwrap());
            assert!(!register_in(&data, "/opt/My Games/maximus").unwrap());
            let entry = || {
                fs::read_to_string(data.join("applications/io.github.anilcharles.maximus.desktop"))
                    .unwrap()
            };
            assert!(entry().contains("\nExec=\"/opt/My Games/maximus\" --open %f\n"));
            // It was moved.
            assert!(register_in(&data, "/opt/100%/$5/maximus").unwrap());
            assert!(entry().contains("\nExec=\"/opt/100%%/\\\\$5/maximus\" --open %f\n"));
            let kind =
                fs::read_to_string(data.join("mime/packages/io.github.anilcharles.maximus.xml"))
                    .unwrap();
            assert!(kind.contains("\"*.maximus\"") && entry().contains(KIND));
            fs::remove_dir_all(data).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_project_always_has_an_ending() {
        let cases = [
            ("/a/first", "/a/first.maximus"),
            ("/a/first.maximus", "/a/first.maximus"),
            ("/a/FIRST.Maximus", "/a/FIRST.Maximus"),
            ("/a/level 1.5", "/a/level 1.5.maximus"),
            // From before projects had an ending of their own.
            ("/a/first.json", "/a/first.json"),
        ];
        for (typed, saved) in cases {
            assert_eq!(with_ending(Path::new(typed)), Path::new(saved));
        }
    }

    #[test]
    fn a_project_is_found_with_either_ending() {
        let folder = std::env::temp_dir().join(format!("maximus-ending-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (new, old) = (
            folder.join("level 1.5.maximus"),
            folder.join("level 1.5.json"),
        );
        let name = folder.join("level 1.5");
        assert_eq!(existing(&name), None);
        std::fs::write(&old, "").unwrap();
        assert_eq!(existing(&name).as_ref(), Some(&old));
        std::fs::write(&new, "").unwrap();
        assert_eq!(existing(&name).as_ref(), Some(&new));
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// The app for Macs says the same as this file.
    #[test]
    fn the_mac_app_knows_the_ending() {
        let list = include_str!("../assets/macos/Info.plist");
        assert!(list.contains(&format!("<string>{ENDING}</string>")));
    }
}
