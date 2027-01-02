//! Saved games: what scripts remember, and the scene where the game was, in files that are still there
//! when the game starts the next time. Values such as a record belong to no saved game, and have a file
//! of their own.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{game::Memories, pictures::clean};

const FORMAT: u32 = 1;
/// A script could make a new one in every step.
const MOST_GAMES: usize = 200;
const LONGEST_NAME: usize = 60;
/// Far more than what scripts can remember, written as JSON.
const LARGEST_FILE: u64 = 16 << 20;
/// Values can change in every step, and a disk is slow.
const PAUSE: Duration = Duration::from_secs(1);
const VALUES: &str = "values";
const NOW: &str = "json";
/// The file as it was before it was written again, in case the new one can't be read.
const BEFORE: &str = "before";

/// A game as it was when a script saved it.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct SavedGame {
    format: u32,
    pub name: String,
    pub scene: String,
    /// The scene, also when it has another name by now.
    #[serde(default)]
    pub scene_number: u64,
    /// In milliseconds since 1970.
    saved: u64,
    pub values: Memories,
}

impl SavedGame {
    /// Day and time where the player is, such as `2027-01-02 14:30`.
    pub fn when(&self) -> String {
        let saved = jiff::Timestamp::from_millisecond(self.saved as i64).unwrap_or_default();
        let here = saved.to_zoned_datetime(jiff::tz::TimeZone::system());
        here.strftime("%Y-%m-%d %H:%M").to_string()
    }
}

/// All saved games of one game.
#[derive(Default, Debug)]
pub struct Saves {
    /// Without one, they are gone when the program ends.
    folder: Option<PathBuf>,
    games: BTreeMap<String, SavedGame>,
    values: Memories,
    has_new_values: bool,
    values_written: Option<Instant>,
}

/// The game, the editor and the tools use the same ones.
#[derive(Clone, Default, Debug)]
pub struct Shared(Arc<Mutex<Saves>>);

impl Shared {
    pub fn open(folder: Option<PathBuf>) -> Self {
        Self(Arc::new(Mutex::new(Saves::open(folder))))
    }

    pub fn get(&self) -> MutexGuard<'_, Saves> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Saves {
    fn open(folder: Option<PathBuf>) -> Self {
        let mut saves = Self::default();
        saves.folder = folder;
        let Some(folder) = &saves.folder else {
            return saves;
        };
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        let mut stems: Vec<_> = entries
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let (stem, ending) = name.rsplit_once('.')?;
                [NOW, BEFORE].contains(&ending).then(|| stem.to_owned())
            })
            .collect();
        stems.sort();
        stems.dedup();
        for stem in stems {
            if stem == VALUES {
                saves.values = read(folder, &stem, |_| true).unwrap_or_default();
                continue;
            }
            // A file that somebody renamed would be written under another name than it is read.
            let fits = |game: &SavedGame| game.format <= FORMAT && stem_of(&game.name) == stem;
            if let Some(game) = read(folder, &stem, fits) {
                saves.games.insert(game.name.clone(), game);
            }
        }
        saves
    }

    /// Keeps a game under a name, instead of the one that had it before.
    pub fn save(
        &mut self,
        name: &str,
        (scene, scene_number): (&str, u64),
        values: &Memories,
    ) -> Result<(), String> {
        if name.trim().is_empty() || name.contains(char::is_control) {
            return Err("A saved game needs a name.".into());
        }
        if name.chars().count() > LONGEST_NAME {
            return Err(format!(
                "The name of a saved game can have {LONGEST_NAME} letters."
            ));
        }
        if !self.games.contains_key(name) && self.games.len() >= MOST_GAMES {
            return Err(format!(
                "There are {MOST_GAMES} saved games already. Use the same name again, or delete some."
            ));
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_millis() as u64);
        // Two in the same moment still have an order, and a clock that was set back changes none.
        let last = self.games.values().map(|game| game.saved).max();
        let game = SavedGame {
            format: FORMAT,
            name: name.into(),
            scene: scene.into(),
            scene_number,
            saved: now.max(last.map_or(0, |last| last + 1)),
            values: values.clone(),
        };
        if let Some(folder) = &self.folder {
            write(folder, &stem_of(name), &game)
                .map_err(|error| format!("Could not save the game: {error}"))?;
        }
        self.games.insert(name.into(), game);
        Ok(())
    }

    pub fn game(&self, name: &str) -> Option<&SavedGame> {
        self.games.get(name)
    }

    /// The last saved one first.
    pub fn games(&self) -> Vec<&SavedGame> {
        let mut games: Vec<_> = self.games.values().collect();
        games.sort_by_key(|game| std::cmp::Reverse(game.saved));
        games
    }

    pub fn delete(&mut self, name: &str) -> Result<(), String> {
        if self.games.contains_key(name)
            && let Some(folder) = &self.folder
        {
            remove(folder, &stem_of(name))?;
        }
        self.games.remove(name);
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.games.is_empty() && self.values.is_empty()
    }

    /// As if the game was never played. Returns how many games were saved.
    pub fn delete_all(&mut self) -> Result<usize, String> {
        let names: Vec<_> = self.games.keys().cloned().collect();
        for name in &names {
            self.delete(name)?;
        }
        if let Some(folder) = &self.folder {
            remove(folder, VALUES)?;
        }
        self.values.clear();
        self.has_new_values = false;
        Ok(names.len())
    }

    /// Gets everything that is saved there, if nothing is here yet.
    pub fn take_over(&mut self, other: &Self) -> Result<(), String> {
        if !self.is_empty() {
            return Ok(());
        }
        for game in other.games().into_iter().rev() {
            self.save(&game.name, (&game.scene, game.scene_number), &game.values)?;
        }
        for (name, value) in &other.values {
            self.keep(name.clone(), value.clone());
        }
        self.write_values(true)
    }

    pub fn values(&self) -> &Memories {
        &self.values
    }

    /// `write_values` puts it on the disk.
    pub fn keep(&mut self, name: String, value: String) {
        self.has_new_values |= self.values.get(&name) != Some(&value);
        self.values.insert(name, value);
    }

    /// Call it often. It writes at most once a second, unless the game ends.
    pub fn write_values(&mut self, ends: bool) -> Result<(), String> {
        let waits = self.values_written.is_some_and(|at| at.elapsed() < PAUSE);
        if !self.has_new_values || waits && !ends {
            return Ok(());
        }
        self.values_written = Some(Instant::now());
        // After a failure it is tried again with the next change, and not said all the time.
        self.has_new_values = false;
        if let Some(folder) = &self.folder {
            write(folder, VALUES, &self.values)
                .map_err(|error| format!("Could not save what the game keeps: {error}"))?;
        }
        Ok(())
    }
}

impl Drop for Saves {
    fn drop(&mut self) {
        if let Err(error) = self.write_values(true) {
            log::error!("{error}");
        }
    }
}

/// What the file of a saved game is called. Two names never get the same one, also where large and small
/// letters are the same, and no system keeps such a name for itself.
fn stem_of(name: &str) -> String {
    let letters = name.bytes().map(|byte| match byte {
        b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b' ' => char::from(byte).to_string(),
        _ => format!("%{byte:02X}"),
    });
    let stem = format!("game {}", letters.collect::<String>());
    // Systems allow 255 letters. The whole name is in the file.
    match stem.len() > 150 {
        true => format!("{}{:016x}", &stem[..130], number_of(name.as_bytes())),
        false => stem,
    }
}

/// The same number for the same bytes, in every version of Maximus.
pub fn number_of(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |number, byte| {
        (number ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// A file, or how it was before if it is damaged.
fn read<T: for<'a> Deserialize<'a>>(
    folder: &Path,
    stem: &str,
    fits: impl Fn(&T) -> bool,
) -> Option<T> {
    let open = |ending: &str| -> Option<T> {
        let path = folder.join(format!("{stem}.{ending}"));
        let size = fs::metadata(&path).ok()?.len();
        let text = (size <= LARGEST_FILE).then(|| fs::read_to_string(&path));
        let text = text.and_then(Result::ok).unwrap_or_default();
        let found = serde_json::from_str(&text).ok().filter(&fits);
        if found.is_none() {
            log::warn!("could not read {}", path.display());
        }
        found
    };
    open(NOW).or_else(|| open(BEFORE))
}

/// Never leaves half a file behind, also if the computer goes off in the middle.
fn write(folder: &Path, stem: &str, what: &impl Serialize) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let path = |ending: &str| folder.join(format!("{stem}.{ending}"));
    let mut file = fs::File::create(path("part"))?;
    file.write_all(serde_json::to_string_pretty(what)?.as_bytes())?;
    file.sync_all()?;
    drop(file);
    if path(NOW).exists() {
        fs::rename(path(NOW), path(BEFORE))?;
    }
    fs::rename(path("part"), path(NOW))
}

fn remove(folder: &Path, stem: &str) -> Result<(), String> {
    // The one from before goes first. Otherwise it would come back if the other is gone.
    for ending in [BEFORE, NOW] {
        let path = folder.join(format!("{stem}.{ending}"));
        match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(format!("Could not delete {}: {error}", path.display()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Where a game that is played in the editor is saved, below the folder of the preferences. Players of
/// the exported game have a place of their own, so trying something never changes it.
pub fn folder_of_project(preferences: &Path, project: &Path) -> PathBuf {
    let name = project.file_stem().unwrap_or_default().to_string_lossy();
    // Two projects can have the same name, and one file can be opened by several paths.
    let whole = project.canonicalize();
    let whole = whole.or_else(|_| std::path::absolute(project));
    let whole = whole.unwrap_or_else(|_| project.into());
    let number = number_of(whole.as_os_str().as_encoded_bytes());
    let folder = preferences.parent().unwrap_or(Path::new(""));
    let name = format!("{} {number:016x}", clean(&name));
    folder.join("Saved Games").join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("maximus-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    fn coins(count: i32) -> Memories {
        [("coins".to_owned(), count.to_string())].into()
    }

    #[test]
    fn games_are_there_the_next_time() {
        let folder = folder("saves");
        let mut saves = Saves::open(Some(folder.clone()));
        let names = ["Slot 1", "slot 1", "Ä/..\\:%", "con", "a  b"];
        let long = "王".repeat(LONGEST_NAME);
        saves.save(&long, ("Cellar", 1), &coins(0)).unwrap();
        assert!(stem_of(&long) != stem_of(&"王".repeat(LONGEST_NAME - 1)));
        for (count, name) in names.into_iter().enumerate() {
            saves
                .save(name, ("Cellar", 1), &coins(count as i32))
                .unwrap();
        }
        saves.save("con", ("Roof", 1), &coins(9)).unwrap();
        saves.keep("best".into(), "12".into());
        drop(saves);

        let mut saves = Saves::open(Some(folder.clone()));
        let found: Vec<_> = saves.games().iter().map(|game| &*game.name).collect();
        assert_eq!(
            found,
            ["con", "a  b", "Ä/..\\:%", "slot 1", "Slot 1", &*long]
        );
        let game = saves.game("con").unwrap();
        assert_eq!((&*game.scene, &game.values), (("Roof", 1), &coins(9)));
        assert_eq!(game.when().len(), 16, "{}", game.when());
        assert_eq!(saves.values()["best"], "12");

        saves.delete("con").unwrap();
        assert_eq!(saves.delete_all().unwrap(), 5);
        assert!(saves.is_empty() && Saves::open(Some(folder.clone())).is_empty());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_damaged_file_gives_the_game_from_before() {
        let folder = folder("saves-damaged");
        let mut saves = Saves::open(Some(folder.clone()));
        saves.save("one", ("Cellar", 1), &coins(1)).unwrap();
        saves.save("one", ("Cellar", 1), &coins(2)).unwrap();
        fs::write(folder.join("game one.json"), "{\"form").unwrap();
        // This one was just being written, and that one is from a later version.
        fs::write(folder.join("game two.part"), "{").unwrap();
        fs::write(folder.join("game three.json"), "{\"format\": 9}").unwrap();
        let saves = Saves::open(Some(folder.clone()));
        assert_eq!(saves.games().len(), 1);
        assert_eq!(saves.game("one").unwrap().values, coins(1));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_can_not_be_saved_is_said() {
        let folder = folder("saves-full");
        fs::write(&folder, "a file instead of a folder").unwrap();
        let mut saves = Saves::open(Some(folder.clone()));
        assert!(saves.save("one", ("Cellar", 1), &coins(1)).is_err());
        assert!(saves.game("one").is_none());
        fs::remove_file(folder).unwrap();

        let mut saves = Saves::default();
        assert!(saves.save(" ", ("Cellar", 1), &coins(1)).is_err());
        assert!(
            saves
                .save(&"a".repeat(61), ("Cellar", 1), &coins(1))
                .is_err()
        );
        for number in 0..MOST_GAMES {
            saves
                .save(&number.to_string(), ("Cellar", 1), &coins(1))
                .unwrap();
        }
        assert!(saves.save("more", ("Cellar", 1), &coins(1)).is_err());
        saves.save("5", ("Cellar", 1), &coins(2)).unwrap();
    }

    #[test]
    fn a_project_that_gets_a_file_keeps_what_was_saved() {
        let folder = folder("saves-first");
        let mut before = Saves::default();
        before.save("one", ("Cellar", 1), &coins(1)).unwrap();
        before.keep("best".into(), "12".into());
        let mut saves = Saves::open(Some(folder.clone()));
        saves.take_over(&before).unwrap();
        before.save("two", ("Cellar", 1), &coins(1)).unwrap();
        saves.take_over(&before).unwrap();
        drop(saves);
        let saves = Saves::open(Some(folder.clone()));
        assert!(saves.games().len() == 1 && saves.values()["best"] == "12");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn projects_of_the_same_name_stay_apart() {
        let place = |path: &str| {
            let folder = folder_of_project(Path::new("/p/preferences.json"), Path::new(path));
            folder.to_string_lossy().into_owned()
        };
        let (one, other) = (place("/a/Game.maximus"), place("/b/Game.maximus"));
        assert!(one != other && one.contains("Game "), "{one}");
        assert_eq!(one, place("/a/Game.maximus"));
    }
}
