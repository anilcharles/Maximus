//! Compressed textures from earlier starts, because compressing takes much longer than reading.
//!
//! Each is a file that is named after the pixels it was made from, so a changed image gets another
//! one. All of them can be deleted at any time. Those of exported games are encrypted.

use std::{
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::SystemTime,
};

use image::RgbaImage;

use crate::packed::{self, SALT, Sealed, Sealer, Span};

/// The start of every file. Change it when images are made or compressed in another way.
const VERSION: &[u8; 8] = b"MXBC7 02";
const EXTENSION: &str = "bc7";
/// The most bytes that all files take. The ones that weren't used for the longest time go first.
const MOST_BYTES: u64 = 8 << 30;

pub struct TextureCache {
    folder: PathBuf,
    is_encrypted: bool,
}

impl TextureCache {
    /// In the place for files that can be made again, if this computer has one.
    pub fn of_this_computer() -> Option<Self> {
        Self::of_program(Path::new(match cfg!(target_os = "linux") {
            true => "maximus",
            false => "Maximus",
        }))
    }

    /// The same for another program, such as an exported game.
    pub fn of_program(name: &Path) -> Option<Self> {
        let folder = |name| {
            let value = std::env::var_os(name).filter(|value| !value.is_empty());
            value.map(PathBuf::from)
        };
        let base = if cfg!(target_os = "macos") {
            folder("HOME")?.join("Library/Caches").join(name)
        } else if cfg!(windows) {
            folder("LOCALAPPDATA")?.join(name).join("cache")
        } else {
            let cache = folder("XDG_CACHE_HOME");
            cache
                .or_else(|| Some(folder("HOME")?.join(".cache")))?
                .join(name)
        };
        Some(Self::new(base.join("textures")))
    }

    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            is_encrypted: false,
        }
    }

    /// For the images of an exported game, which nobody should find here: see packed.rs. They have a folder
    /// of their own, because a game can be called like another program.
    pub fn encrypted(self) -> Self {
        Self {
            folder: self.folder.with_file_name("images"),
            is_encrypted: true,
        }
    }

    /// Opens a file that should have `length` bytes in it. Nothing if it has more or less.
    fn open(&self, place: &Path, length: u64) -> Option<Box<dyn Read>> {
        let mut file = File::open(place).ok()?;
        let stored = file.metadata().ok()?.len();
        if !self.is_encrypted {
            return (stored == length).then(|| Box::new(file) as _);
        }
        let span = Span::whole(SALT as u64, length);
        if stored != SALT as u64 + span.stored() {
            return None;
        }
        let mut salt = [0; SALT];
        file.read_exact(&mut salt).ok()?;
        Some(Box::new(Sealed::new(file, &salt, span)))
    }

    /// Where the result for an image is kept. `settings` is all else that it depends on.
    pub fn place(&self, image: &RgbaImage, settings: impl Hash) -> PathBuf {
        let mut hasher = DefaultHasher::new();
        VERSION.hash(&mut hasher);
        settings.hash(&mut hasher);
        image.dimensions().hash(&mut hasher);
        image.as_raw().hash(&mut hasher);
        let name = format!("{:016x}.{EXTENSION}", hasher.finish());
        self.folder.join(name)
    }

    /// The levels of an image of `size`, if they are known.
    pub fn read(&self, place: &Path, size: u32) -> Option<Vec<Vec<u8>>> {
        let lengths = (0..=size.ilog2()).map(|level| (size as usize >> level).max(4).pow(2));
        let expected = VERSION.len() + lengths.clone().sum::<usize>();
        let mut file = self.open(place, expected as u64)?;
        let mut version = [0; VERSION.len()];
        file.read_exact(&mut version).ok()?;
        if version != *VERSION {
            return None;
        }
        let mut levels = Vec::new();
        for length in lengths {
            let mut level = vec![0; length];
            file.read_exact(&mut level).ok()?;
            levels.push(level);
        }
        // Shows that it is still in use. If that fails, it is only made again sooner.
        let _ = File::options()
            .append(true)
            .open(place)
            .and_then(|file| file.set_modified(SystemTime::now()));
        Some(levels)
    }

    /// Without a file everything still works, so problems only end up in the log.
    pub fn write(&self, place: &Path, levels: &[Vec<u8>]) {
        let write = || {
            fs::create_dir_all(&self.folder)?;
            // Never leaves half a file behind, even if Maximus runs twice.
            // Or if two models have the same image.
            static NUMBER: AtomicU32 = AtomicU32::new(0);
            let number = NUMBER.fetch_add(1, Ordering::Relaxed);
            let part = place.with_extension(format!("{}-{number}.part", std::process::id()));
            let written = File::create(&part).and_then(|mut file| {
                if self.is_encrypted {
                    let salt = packed::new_salt()?;
                    file.write_all(&salt)?;
                    let start: Box<dyn Read> = Box::new(&VERSION[..]);
                    let all = levels
                        .iter()
                        .fold(start, |all, level| Box::new(all.chain(&level[..])));
                    Sealer::new(file, &salt, SALT as u64).add(all, &mut |_| true)?;
                    return Ok(());
                }
                file.write_all(VERSION)?;
                levels.iter().try_for_each(|level| file.write_all(level))
            });
            written
                .and_then(|()| fs::rename(&part, place))
                .inspect_err(|_| drop(fs::remove_file(&part)))
        };
        if let Err(error) = write() {
            log::warn!("could not keep a texture in {}: {error}", place.display());
        }
    }

    /// Deletes the files that weren't used for the longest time, if there are too many.
    pub fn tidy(&self) {
        self.keep_at_most(MOST_BYTES);
    }

    fn keep_at_most(&self, most: u64) {
        let Ok(files) = fs::read_dir(&self.folder) else {
            return;
        };
        let mut files: Vec<_> = files
            .flatten()
            .map(|file| file.path())
            .filter(|path| {
                let known = path.extension();
                // Left behind if Maximus stopped while writing. A recent one may still be written.
                if known.is_some_and(|known| known == "part") && is_old(path) {
                    let _ = fs::remove_file(path);
                }
                known.is_some_and(|known| known == EXTENSION)
            })
            .filter_map(|path| {
                let data = path.metadata().ok()?;
                Some((data.modified().ok()?, data.len(), path))
            })
            .collect();
        files.sort();
        let mut bytes: u64 = files.iter().map(|(_, length, _)| length).sum();
        for (_, length, path) in files {
            if bytes <= most {
                break;
            }
            if fs::remove_file(path).is_ok() {
                bytes -= length;
            }
        }
    }
}

fn is_old(path: &Path) -> bool {
    let changed = path.metadata().and_then(|data| data.modified());
    let age = changed.ok().and_then(|changed| changed.elapsed().ok());
    age.is_some_and(|age| age.as_secs() > 3600)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn nobody_finds_the_images_of_a_game() {
        let folder = std::env::temp_dir().join(format!("maximus-hidden-{}", std::process::id()));
        let cache = TextureCache::new(folder.join("textures")).encrypted();
        let size = 512;
        let levels = (0..=9).map(|level| vec![level; (size >> level).max(4_usize).pow(2)]);
        let levels: Vec<_> = levels.collect();
        let place = folder.join("images/a.bc7");
        cache.write(&place, &levels);
        assert!(cache.read(&place, 512).unwrap() == levels);
        assert!(cache.read(&place, 256).is_none());
        let mut stored = fs::read(&place).unwrap();
        assert!(!stored.windows(16).any(|part| part == [0; 16]));
        assert!(
            TextureCache::new(folder.clone())
                .read(&place, 512)
                .is_none()
        );
        // One that was changed, and one from before they were encrypted.
        stored[1000] ^= 1;
        fs::write(&place, &stored).unwrap();
        assert!(cache.read(&place, 512).is_none());
        TextureCache::new(folder.join("images")).write(&place, &levels);
        assert!(cache.read(&place, 512).is_none());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn textures_are_kept_until_there_are_too_many() {
        let folder = std::env::temp_dir().join(format!("maximus-cache-{}", std::process::id()));
        let cache = TextureCache::new(folder.clone());
        let image = |red| RgbaImage::from_pixel(8, 8, [red, 0, 0, 255].into());
        let levels = |red: u8| vec![vec![red; 64], vec![red; 16], vec![red; 16], vec![red; 16]];
        let places = [1, 2, 3].map(|red| cache.place(&image(red), true));
        assert!(places[0] != places[1]);
        assert!(places[0] != cache.place(&image(1), false));
        assert!(cache.read(&places[0], 8).is_none());
        for (red, place) in (1..).zip(&places) {
            cache.write(place, &levels(red));
            assert!(cache.read(place, 8).unwrap() == levels(red));
        }
        // Another size, half a file, and one from another version.
        assert!(cache.read(&places[0], 16).is_none());
        let whole = fs::read(&places[2]).unwrap();
        fs::write(&places[2], &whole[..50]).unwrap();
        assert!(cache.read(&places[2], 8).is_none());
        fs::write(&places[2], [b"MXBC7 00", &whole[8..]].concat()).unwrap();
        assert!(cache.read(&places[2], 8).is_none());

        for (age, place) in [(10, &places[0]), (30, &places[1]), (20, &places[2])] {
            let file = File::options().append(true).open(place).unwrap();
            let time = SystemTime::now() - Duration::from_secs(age * 60);
            file.set_modified(time).unwrap();
        }
        let other = folder.join("notes.txt");
        fs::write(&other, "not a texture").unwrap();
        // The second one is the oldest, until it is used.
        assert!(cache.read(&places[1], 8).is_some());
        cache.keep_at_most(whole.len() as u64 * 2);
        assert_eq!(
            places.each_ref().map(|place| place.exists()),
            [true, true, false]
        );
        let [old, new] = ["a.1.part", "b.2.part"].map(|name| folder.join(name));
        for path in [&old, &new] {
            fs::write(path, "half").unwrap();
        }
        let time = SystemTime::now() - Duration::from_secs(2 * 3600);
        let file = File::options().append(true).open(&old).unwrap();
        file.set_modified(time).unwrap();
        cache.keep_at_most(0);
        assert!(!places[0].exists() && other.exists());
        assert!(!old.exists() && new.exists());
        fs::remove_dir_all(folder).unwrap();
    }
}
