//! What a new project can start from: an empty scene, a house, and two games. docs/templates makes them.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use crate::document::{Document, Object, Shape, folder_of};

/// One of the choices in the New Project window.
#[derive(Debug)]
pub struct Template {
    pub name: &'static str,
    /// In one line, below the name.
    pub short: &'static str,
    pub about: &'static str,
    /// The scene file. Empty is for the scene that every new project had before.
    text: &'static str,
    /// What the window shows, as a JPEG.
    picture: &'static [u8],
    opened: OnceLock<Document>,
}

impl PartialEq for Template {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

pub static TEMPLATES: [Template; 4] = [
    Template {
        name: "Empty",
        short: "A floor, a cube and light",
        about: "Almost nothing, to try out the engine or to build something of your own.",
        text: "",
        picture: include_bytes!("../assets/templates/empty.jpg"),
        opened: OnceLock::new(),
    },
    Template {
        name: "Architecture",
        short: "A house to render and walk through",
        about: "A furnished living room, dining room and kitchen in the evening sun. Replace the house with your own, \
                take pictures with the cameras, or press Play to walk through it.",
        text: include_str!("../assets/templates/architecture.json"),
        picture: include_bytes!("../assets/templates/architecture.jpg"),
        opened: OnceLock::new(),
    },
    Template {
        name: "Third Person Game",
        short: "The camera follows a character",
        about: "A level in an old harbor, which can be played from start to end: sneak past the guards, take the \
                platform over the canal, find the key card and get out.",
        text: include_str!("../assets/templates/third-person.json"),
        picture: include_bytes!("../assets/templates/third-person.jpg"),
        opened: OnceLock::new(),
    },
    Template {
        name: "First Person Game",
        short: "Seen through the player's eyes",
        about: "A container yard where drones attack in waves. With a pistol that has to be loaded, barrels that \
                explode, and supplies to find.",
        text: include_str!("../assets/templates/first-person.json"),
        picture: include_bytes!("../assets/templates/first-person.jpg"),
        opened: OnceLock::new(),
    },
];

const LICENSES: &str = include_str!("../assets/templates/Licenses.txt");

macro_rules! files {
    ($($name:literal)*) => {
        &[$(($name, include_bytes!(concat!("../assets/templates/files/", $name)))),*]
    };
}

const FILES: &[(&str, &[u8])] = files! {
    "armchair.glb"
    "bar-stool.glb"
    "barrel.glb"
    "barrier.glb"
    "bowl.glb"
    "brick-color.jpg"
    "brick-normal.jpg"
    "brick-roughness.jpg"
    "bullet.glb"
    "cardboard-box.glb"
    "chest.glb"
    "coffee-table.glb"
    "concrete-color.jpg"
    "concrete-normal.jpg"
    "concrete-roughness.jpg"
    "dining-chair.glb"
    "drone.glb"
    "grass-color.jpg"
    "grass-normal.jpg"
    "grass-roughness.jpg"
    "ground-color.jpg"
    "ground-normal.jpg"
    "ground-roughness.jpg"
    "guard.glb"
    "iron-color.jpg"
    "iron-normal.jpg"
    "iron-roughness.jpg"
    "lounge-chair.glb"
    "marble-color.jpg"
    "marble-normal.jpg"
    "marble-roughness.jpg"
    "meadow.hdr"
    "medkit.glb"
    "oak-floor-color.jpg"
    "oak-floor-normal.jpg"
    "oak-floor-roughness.jpg"
    "pendant-lamp.glb"
    "pillows.glb"
    "pistol-hand.glb"
    "plant-small.glb"
    "plant-tall.glb"
    "plant-wide.glb"
    "plaster-color.jpg"
    "plaster-normal.jpg"
    "plaster-roughness.jpg"
    "shelf.glb"
    "sideboard.glb"
    "sofa.glb"
    "soldier.glb"
    "steel-color.jpg"
    "steel-normal.jpg"
    "steel-roughness.jpg"
    "vase.glb"
    "wall-lamp.glb"
    "walnut-color.jpg"
    "walnut-normal.jpg"
    "walnut-roughness.jpg"
};

impl Template {
    /// With paths from the folder of the templates.
    pub fn document(&self) -> &Document {
        self.opened.get_or_init(|| match self.text {
            "" => Document::default(),
            text => {
                let mut document = Document::parse(text).expect("the templates can be read");
                document.mixer = Document::default().mixer;
                document
            }
        })
    }

    pub fn find(name: &str) -> Option<&'static Self> {
        let mut all = TEMPLATES.iter();
        all.find(|one| one.name.eq_ignore_ascii_case(name))
    }

    /// If a folder with models and images belongs to it.
    pub fn has_files(&self) -> bool {
        !self.text.is_empty()
    }

    pub fn picture(&self) -> Option<egui::ColorImage> {
        let picture = image::load_from_memory(self.picture).ok()?.into_rgb8();
        let size = [picture.width() as usize, picture.height() as usize];
        Some(egui::ColorImage::from_rgb(size, picture.as_raw()))
    }

    pub fn names() -> impl Iterator<Item = &'static str> {
        TEMPLATES.iter().map(|template| template.name)
    }

    /// The cameras, by name.
    pub fn cameras(&self) -> impl Iterator<Item = &Object> {
        let objects = self.document().objects.iter();
        objects.filter(|object| object.shape == Shape::Camera)
    }

    /// The code files, each with the first sentence of what it says about itself.
    pub fn scripts(&self) -> impl Iterator<Item = (&str, String)> {
        let scripts = self.document().scripts.iter();
        scripts.map(|script| (&*script.name, about(&script.code)))
    }

    /// Writes the project and what it needs. Never replaces a file: if one is there, nothing is written.
    pub fn create(&self, file: &Path) -> Result<(), String> {
        if file.exists() {
            return Err(format!("{} exists already.", file.display()));
        }
        let mut document = self.document().clone();
        if !self.has_files() {
            make(&folder_of(file))?;
            return document.save(file).map(|_| ());
        }
        let files = files_folder(file);
        if files.exists() {
            return Err(format!("{} exists already.", files.display()));
        }
        make(&files)?;
        let written = self.write(&mut document, &files, file);
        if written.is_err() {
            // It was made above, so nothing of anybody else is in it.
            fs::remove_dir_all(&files).ok();
        }
        written
    }

    fn write(&self, document: &mut Document, files: &Path, file: &Path) -> Result<(), String> {
        let mut used: Vec<PathBuf> = Vec::new();
        document.change_files(&mut |path| {
            let name = path.file_name().unwrap_or_default().to_owned();
            *path = files.join(name);
            if !used.contains(path) {
                used.push(path.clone());
            }
        });
        for path in &used {
            let name = path.file_name().unwrap_or_default();
            let known = FILES.iter().find(|(known, _)| name == *known);
            let (_, data) = known.ok_or_else(|| format!("{} is missing.", name.display()))?;
            write(path, data)?;
        }
        write(&files.join("Licenses.txt"), LICENSES.as_bytes())?;
        document.save(file).map(|_| ())
    }
}

/// Where the models and images of a project go: beside its file, and named after it.
pub fn files_folder(file: &Path) -> PathBuf {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    file.with_file_name(format!("{name} Files"))
}

fn make(folder: &Path) -> Result<(), String> {
    fs::create_dir_all(folder)
        .map_err(|error| format!("Could not make {}: {error}", folder.display()))
}

fn write(path: &Path, data: &[u8]) -> Result<(), String> {
    fs::write(path, data).map_err(|error| format!("Could not write {}: {error}", path.display()))
}

/// The first sentence about what a code file makes.
fn about(code: &str) -> String {
    let made = code.find("! {\n").map_or("", |at| &code[at..]);
    let lines = made.lines().skip(1).map(str::trim);
    let text: Vec<_> = lines.map_while(|line| line.strip_prefix("/// ")).collect();
    let text = text.join(" ");
    let end = text.find(". ").or_else(|| text.find(": "));
    text[..end.unwrap_or(text.len())]
        .trim_end_matches('.')
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Library;
    use std::collections::BTreeSet;

    #[test]
    fn a_template_brings_all_of_its_files() {
        let folder = std::env::temp_dir().join(format!("maximus-templates-{}", std::process::id()));
        fs::remove_dir_all(&folder).ok();
        let mut all = BTreeSet::new();
        for template in &TEMPLATES {
            assert!(template.picture().is_some(), "{}", template.name);
            let file = folder.join(template.name).join("My Game.json");
            template.create(&file).unwrap();
            let document = Document::open(&file).unwrap();
            let problems = Library::new().load_with_steps(&document, &[]);
            assert_eq!(problems, Vec::<String>::new(), "{}", template.name);
            let files = files_folder(&file);
            assert_eq!(files.exists(), template.has_files());
            if !files.exists() {
                assert_eq!(&document.objects, &Document::default().objects);
                continue;
            }
            // Paths are written from the folder of the project, so that it can be moved.
            let text = fs::read_to_string(&file).unwrap();
            assert!(
                text.contains("\"My Game Files/") && !text.contains(&*folder.to_string_lossy())
            );
            let names = fs::read_dir(files).unwrap();
            let names = names.map(|file| file.unwrap().file_name().into_string().unwrap());
            all.extend(names.filter(|name| name != "Licenses.txt"));
        }
        // Nothing is in Maximus that no template needs.
        let known = FILES.iter().map(|(name, _)| name.to_string());
        assert_eq!(all, known.collect());
        let there = fs::read_dir("assets/templates/files").unwrap();
        let there = there.map(|file| file.unwrap().file_name().into_string().unwrap());
        assert_eq!(all, there.filter(|name| !name.starts_with('.')).collect());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_template_never_replaces_anything() {
        let folder = std::env::temp_dir().join(format!("maximus-taken-{}", std::process::id()));
        fs::remove_dir_all(&folder).ok();
        let file = folder.join("Game.json");
        fs::create_dir_all(files_folder(&file)).unwrap();
        fs::write(files_folder(&file).join("mine.txt"), "mine").unwrap();
        let house = Template::find("architecture").unwrap();
        assert!(house.create(&file).is_err() && !file.exists());
        let mine = fs::read_dir(files_folder(&file)).unwrap();
        assert_eq!(mine.count(), 1);
        TEMPLATES[0].create(&file).unwrap();
        assert!(TEMPLATES[0].create(&file).is_err());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_window_can_say_what_every_script_does() {
        for template in &TEMPLATES {
            for (name, about) in template.scripts() {
                assert!(
                    about.len() > 15 && !about.contains("///"),
                    "{name}: {about:?}"
                );
            }
        }
        let house = Template::find("Architecture").unwrap();
        assert!(house.cameras().count() >= 4);
    }
}
