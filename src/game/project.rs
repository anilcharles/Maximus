//! `maximus new`: makes the folder of a new game.

use std::{fs, path::Path};

const MAIN: &str = include_str!("template/main.rs.txt");
const TUNING: &str = include_str!("template/game.toml");
const AGENTS: &str = include_str!("../../AGENTS.md");

/// Where the engine is, if it isn't on this computer.
const REPOSITORY: &str = "https://github.com/anilcharles/Maximus";

/// Makes a game in a new folder of this name. Returns what to do next.
pub fn create(path: &Path) -> Result<String, String> {
    let name = path.file_name().and_then(|name| name.to_str());
    let name = name.ok_or("the game needs a name, such as: maximus new my_game")?;
    check(name)?;
    if path.exists() {
        return Err(format!(
            "{} already exists. Choose another name",
            path.display()
        ));
    }
    // The folder that this program was built from, unless it was downloaded.
    let engine = Path::new(env!("CARGO_MANIFEST_DIR"));
    let engine = if engine.join("src/game").is_dir() {
        // In TOML, single quotes keep the backslashes of Windows as they are.
        format!("path = '{}'", engine.display())
    } else {
        format!("git = \"{REPOSITORY}\"")
    };
    let manifest = format!(
        "[package]\n\
         name = \"{name}\"\n\
         version = \"0.1.0\"\n\
         edition = \"2024\"\n\n\
         [dependencies]\n\
         maximus = {{ {engine} }}\n\n\
         # The engine is always fast, and only your game is built again after a change.\n\
         [profile.dev.package.\"*\"]\n\
         opt-level = 3\n\n\
         # Systems often have many parameters and long queries.\n\
         [lints.clippy]\n\
         too_many_arguments = \"allow\"\n\
         type_complexity = \"allow\"\n"
    );
    let title = title(name);
    for (file, text) in [
        ("Cargo.toml", manifest),
        ("src/main.rs", MAIN.replace("GAME_TITLE", &title)),
        ("assets/game.toml", TUNING.into()),
        ("AGENTS.md", AGENTS.into()),
        // Claude Code reads this one.
        ("CLAUDE.md", "@AGENTS.md\n".into()),
        (".gitignore", "/target\n".into()),
    ] {
        let file = path.join(file);
        let folder = file.parent().unwrap_or(path);
        fs::create_dir_all(folder)
            .and_then(|()| fs::write(&file, text))
            .map_err(|error| format!("could not write {}: {error}", file.display()))?;
    }
    Ok(format!(
        "Made {title} in {}\n\n  cd {}\n  cargo run\n\n\
         The first build takes a few minutes, and later ones a moment.",
        path.display(),
        path.display()
    ))
}

/// Cargo only takes some names, and says so in many more words.
fn check(name: &str) -> Result<(), String> {
    let letters = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-".contains(c);
    let is_right = name.chars().all(letters) && name.starts_with(|c: char| c.is_ascii_lowercase());
    // These would be mistaken for the engine or parts of Rust.
    let is_taken = [
        "maximus", "test", "core", "std", "alloc", "self", "super", "crate",
    ];
    if is_right && !is_taken.contains(&name) {
        return Ok(());
    }
    Err(format!(
        "{name:?} can't be the name of a game. Use small letters, digits and _, such as my_game"
    ))
}

/// `my_game` becomes "My Game".
fn title(name: &str) -> String {
    let words = name.split(['_', '-']).filter(|word| !word.is_empty());
    let large = words.map(|word| word[..1].to_uppercase() + &word[1..]);
    large.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_is_made_once() {
        let folder = std::env::temp_dir().join(format!("maximus-new-{}", std::process::id()));
        let path = folder.join("space_race");
        create(&path).unwrap();
        let read = |file: &str| fs::read_to_string(path.join(file)).unwrap();
        assert!(read("src/main.rs").contains("Game::new(\"Space Race\")"));
        assert!(read("Cargo.toml").contains("name = \"space_race\""));
        toml::from_str::<toml::Table>(&read("Cargo.toml")).unwrap();
        assert!(create(&path).unwrap_err().contains("already exists"));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn names_that_cargo_refuses_are_refused_first() {
        for name in ["My Game", "2d", "maximus", "test", "", "spaß"] {
            assert!(check(name).is_err(), "{name:?}");
        }
        assert!(check("my-game2").is_ok());
    }
}
