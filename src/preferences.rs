//! What Maximus remembers from one start to the next.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::path_settings::PathSettings;
use crate::pictures::Output;

/// How many scenes are remembered.
const RECENT: usize = 8;

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// The scenes that were opened or saved, the last one first.
    pub recent: Vec<PathBuf>,
    /// Where the folder of the last new project was made.
    pub project_folder: Option<PathBuf>,
    /// Where the last game was exported to.
    pub export_folder: Option<PathBuf>,
    /// The techniques and the size to draw at, as `Settings` writes them.
    pub rendering: Option<String>,
    /// The preset that they were before something was changed.
    pub base_preset: Option<String>,
    pub path_tracing: bool,
    pub still: bool,
    pub path_settings: PathSettings,
    pub snapping: bool,
    /// Show how many frames are drawn each second.
    pub frame_rate: bool,
    /// Draw more frames than the screen can show.
    pub no_vsync: bool,
    /// Let what is brighter than white be brighter on screens that can do that.
    pub hdr: bool,
    /// How many times as bright as white it gets at most, if the system is wrong about the screen.
    pub hdr_limit: Option<f32>,
    /// How fast W A S D move the view, in meters per second.
    pub camera_speed: Option<f32>,
    /// How much scrolling in the viewport does, compared with what is usual.
    pub scroll_speed: Option<f32>,
    /// Only the tabs of the bottom panel are shown.
    pub folded_below: bool,
    /// The panel where AI agents run is open.
    pub agents: bool,
    /// AI tools may connect to the editor, at this port if it isn't the usual one.
    pub ai_tools: bool,
    pub ai_port: Option<u16>,
    /// Don't look for a new version of Maximus once a day.
    pub no_update_checks: bool,
    /// The version that the person doesn't want.
    pub skipped_version: Option<String>,
    /// In seconds since 1970.
    pub last_update_check: Option<u64>,
    /// How pictures from cameras and screenshots are saved.
    pub output: Output,
}

impl Preferences {
    /// Where they are kept, if this computer has a place for that.
    pub fn file() -> Option<PathBuf> {
        let folder = |name| std::env::var_os(name).filter(|value| !value.is_empty());
        let home = || folder("HOME").map(PathBuf::from);
        let base = if cfg!(target_os = "macos") {
            home()?.join("Library/Application Support/Maximus")
        } else if cfg!(windows) {
            PathBuf::from(folder("APPDATA")?).join("Maximus")
        } else {
            let config = folder("XDG_CONFIG_HOME").map(PathBuf::from);
            config
                .or_else(|| Some(home()?.join(".config")))?
                .join("maximus")
        };
        Some(base.join("preferences.json"))
    }

    /// Starts afresh if there is no file, or if it can't be read.
    pub fn open(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&text)
            .inspect_err(|error| log::warn!("could not read {}: {error}", path.display()))
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // Never leaves half a file behind.
        let part = path.with_extension("json.part");
        std::fs::write(&part, serde_json::to_string_pretty(self)? + "\n")?;
        std::fs::rename(&part, path)
    }

    /// Puts a scene at the top of the list.
    pub fn used(&mut self, scene: &Path) {
        // The place where it is now, whatever folder Maximus starts in next time.
        let scene = std::path::absolute(scene).unwrap_or_else(|_| scene.into());
        self.recent.retain(|known| *known != scene);
        self.recent.insert(0, scene);
        self.recent.truncate(RECENT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path_settings::Method;

    #[test]
    fn the_last_scene_comes_first_and_only_once() {
        let mut preferences = Preferences::default();
        for number in 0..20 {
            preferences.used(Path::new(&format!("/scenes/{}.json", number % 10)));
        }
        assert_eq!(preferences.recent.len(), RECENT);
        // Windows puts a drive in front.
        let last = std::path::absolute("/scenes/9.json").unwrap();
        assert_eq!(preferences.recent[0], last);
        let text = serde_json::to_string(&preferences).unwrap();
        assert_eq!(
            serde_json::from_str::<Preferences>(&text).unwrap(),
            preferences
        );
        // A file from an older version may know less.
        assert_eq!(
            serde_json::from_str::<Preferences>("{}").unwrap(),
            Preferences::default()
        );
        // Brute Force had another name.
        let old = r#"{"path_settings":{"method":"path_tracing","samples":7}}"#;
        let old: Preferences = serde_json::from_str(old).unwrap();
        assert_eq!(old.path_settings.method, Method::BruteForce);
        assert_eq!(old.path_settings.samples, 7);
    }
}
