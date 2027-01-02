//! What all scenes of a project have together: code files, sounds, attenuations, screens, the Mixer, how the game is exported, reusable objects with the
//! models they are made of, and the materials and images that those need or that were chosen for it.
//!
//! Every scene has its own copy of these lists, so that undo and everything else can go on working with
//! one scene. The open scene is right, and `Document::take_shared` brings another one up to date: when it
//! is opened, and when the project is saved. In files, only the first scene has the code, the
//! sounds, the attenuations, the screens, the Mixer and the reusable objects.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use crate::{
    document::{Document, Object},
    material_graph::{Graph, Kind, Value},
    materials::{ImageAsset, MaterialAsset, Source},
    procedural::Generation,
    scripts::{ScriptAsset, Start, tokens},
};

/// The first version whose scenes share their code.
pub const WITH_SHARED: u32 = 14;

/// The ids of what a scene shares with the others.
#[derive(Default, PartialEq, Debug)]
pub struct Shared {
    pub materials: HashSet<u32>,
    pub images: HashSet<u32>,
}

/// The graphs of a material, also with changes that wait.
fn graphs(material: &MaterialAsset) -> impl Iterator<Item = &Graph> {
    let (graph, draft) = match &material.source {
        Source::Nodes { graph, draft } => (Some(graph), draft.as_ref()),
        Source::Instance { .. } => (None, None),
    };
    graph.into_iter().chain(draft)
}

fn graphs_mut(material: &mut MaterialAsset) -> impl Iterator<Item = &mut Graph> {
    let (graph, draft) = match &mut material.source {
        Source::Nodes { graph, draft } => (Some(graph), draft.as_mut()),
        Source::Instance { .. } => (None, None),
    };
    graph.into_iter().chain(draft)
}

/// The material of an object, and of what it places if it is a generator.
fn with_placed(object: &mut Object) -> impl Iterator<Item = &mut Option<u32>> {
    let placed = object.generation.iter_mut();
    let placed = placed.flat_map(Generation::objects_mut);
    let inside = object.breaks.iter_mut().map(|breaks| &mut breaks.inside);
    std::iter::once(&mut object.material)
        .chain(inside)
        .chain(placed.map(|placed| &mut placed.material))
}

impl Document {
    /// What this scene shares, with everything that it needs.
    pub fn shared(&self) -> Shared {
        let chosen = self.materials.iter().filter(|known| known.shared);
        let used = self
            .reusables
            .iter()
            .flat_map(|known| {
                let inside = known.object.breaks.and_then(|breaks| breaks.inside);
                [known.object.material, inside]
            })
            .flatten();
        let mut waiting: Vec<u32> = chosen.map(|known| known.id).chain(used).collect();
        let mut shared = Shared::default();
        while let Some(id) = waiting.pop() {
            let Some(material) = self.material(id) else {
                continue;
            };
            if !shared.materials.insert(id) {
                continue;
            }
            if let Source::Instance { parent, .. } = &material.source {
                waiting.push(*parent);
            }
            waiting.extend(graphs(material).flat_map(Graph::called));
            shared.images.extend(graphs(material).flat_map(own_images));
            shared.images.extend(self.chosen_images(material));
        }
        let screens = self.screens.iter();
        (shared.images).extend(screens.flat_map(|screen| screen.images()));
        if self.screens.iter().any(|screen| screen.names_images()) {
            (shared.images).extend(self.images.iter().map(|image| image.id));
        }
        shared.images.remove(&0);
        shared
    }

    /// Takes over what another scene of the project shares. What this scene has for itself stays, and
    /// gets another number if that is taken. Returns if anything changed.
    pub fn take_shared(&mut self, from: &Self) -> bool {
        let theirs = from.shared();
        let mine = self.shared();
        if theirs == mine && self.has_same(from, &theirs) {
            return false;
        }
        self.scripts.clone_from(&from.scripts);
        self.sounds.clone_from(&from.sounds);
        self.attenuations.clone_from(&from.attenuations);
        self.screens.clone_from(&from.screens);
        self.mixer.clone_from(&from.mixer);
        self.export.clone_from(&from.export);
        let is_known = |id: u32| from.scripts.iter().any(|script| script.id == id);
        self.rules_off.retain(|id| is_known(*id));
        self.take_images(from, &theirs, &mine);
        self.take_materials(from, &theirs, &mine);
        let old = std::mem::replace(&mut self.reusables, from.reusables.clone());
        self.follow_all(&old);
        self.take_files(from);
        self.forget_sources();
        for object in &mut self.objects {
            object.scripts.retain(|given| is_known(given.script));
            object.keep_sounds(|id| from.sound(id).is_some());
            if let Some(own) = &mut object.sound {
                own.shared = own.shared.filter(|id| from.attenuation(*id).is_some());
                own.group = own.group.filter(|id| from.mixer.group(*id).is_some());
            }
        }
        self.take_folders();
        self.link_functions();
        true
    }

    /// If everything that is shared is the same one in both.
    fn has_same(&self, other: &Self, shared: &Shared) -> bool {
        let same_lists = is_same(&self.scripts, &other.scripts)
            && is_same(&self.reusables, &other.reusables)
            && is_same(&self.sounds, &other.sounds)
            && is_same(&self.attenuations, &other.attenuations)
            && is_same(&self.screens, &other.screens)
            && self.mixer == other.mixer
            && self.export == other.export;
        same_lists
            && (shared.materials.iter()).all(|id| self.material(*id) == other.material(*id))
            && (shared.images.iter()).all(|id| self.image(*id) == other.image(*id))
    }

    fn take_images(&mut self, from: &Self, theirs: &Shared, mine: &Shared) {
        for new in from
            .images
            .iter()
            .filter(|new| theirs.images.contains(&new.id))
        {
            let known = self.images.iter().position(|image| image.id == new.id);
            match known {
                Some(place)
                    if mine.images.contains(&new.id) || self.images[place].file == new.file =>
                {
                    self.images[place] = new.clone();
                }
                known => {
                    if let Some(place) = known {
                        let free = free_id([&self.images, &from.images], |image| image.id);
                        Arc::make_mut(&mut self.images[place]).id = free;
                        self.renumber_image(new.id, free);
                    }
                    self.images.push(new.clone());
                }
            }
        }
        // What another scene deleted goes, unless something here still needs it.
        let gone = mine.images.difference(&theirs.images);
        let gone: HashSet<u32> = gone
            .copied()
            .filter(|id| from.image(*id).is_none())
            .collect();
        if !gone.is_empty() {
            let used: HashSet<u32> = (self.materials.iter())
                .flat_map(|known| {
                    graphs(known)
                        .flat_map(own_images)
                        .chain(self.chosen_images(known))
                })
                .collect();
            self.images
                .retain(|image| !gone.contains(&image.id) || used.contains(&image.id));
        }
        rename_twins(&mut self.images, &theirs.images);
    }

    fn take_materials(&mut self, from: &Self, theirs: &Shared, mine: &Shared) {
        let shared = from.materials.iter();
        for new in shared.filter(|new| theirs.materials.contains(&new.id)) {
            let known = self.materials.iter().position(|known| known.id == new.id);
            match known {
                Some(place)
                    if mine.materials.contains(&new.id)
                        || (&self.materials[place].name, &self.materials[place].source)
                            == (&new.name, &new.source) =>
                {
                    self.materials[place] = new.clone();
                }
                known => {
                    if let Some(place) = known {
                        let free = free_id([&self.materials, &from.materials], |known| known.id);
                        Arc::make_mut(&mut self.materials[place]).id = free;
                        self.renumber_material(new.id, free);
                    }
                    self.materials.push(new.clone());
                }
            }
        }
        for id in mine.materials.difference(&theirs.materials) {
            let is_used = self.users(*id) > 0
                || self.instances(*id).next().is_some()
                || self.callers(*id).next().is_some();
            if from.material(*id).is_none() && !is_used {
                self.materials.retain(|known| known.id != *id);
            } else if let Some(own) = self.materials.iter_mut().find(|own| own.id == *id)
                && own.shared
            {
                Arc::make_mut(own).shared = false;
            }
        }
        rename_twins(&mut self.materials, &theirs.materials);
    }

    /// Lets objects follow what changed about their reusable objects in another scene.
    fn follow_all(&mut self, old: &[Arc<crate::reusable::Reusable>]) {
        let Self {
            objects, reusables, ..
        } = self;
        let mut changed = HashMap::new();
        for new in reusables.iter() {
            let before = old.iter().find(|before| before.id == new.id);
            if let Some(before) = before.filter(|before| before.object != new.object) {
                changed.insert(new.id, (before, new));
            }
        }
        for object in objects {
            if let Some((before, new)) = object.reusable.and_then(|id| changed.get(&id)) {
                object.follow(&before.object, &new.object);
            }
        }
    }

    /// The folders of what came from elsewhere are here too.
    fn take_folders(&mut self) {
        let materials = self.materials.iter().map(|known| &known.folder);
        let images = self.images.iter().map(|known| &known.folder);
        let scripts = self.scripts.iter().map(|known| &known.folder);
        let reusables = self.reusables.iter().map(|known| &known.folder);
        let files = self.files.iter().map(|known| &known.folder);
        let named = materials.chain(images).chain(scripts);
        let named = named.chain(reusables).chain(files);
        let sounds = self.sounds.iter().map(|known| &known.folder);
        let attenuations = self.attenuations.iter().map(|known| &known.folder);
        let screens = self.screens.iter().map(|known| &known.folder);
        let named = named.chain(sounds).chain(attenuations).chain(screens);
        let mut missing: Vec<String> = Vec::new();
        for name in named.flatten() {
            if !self.asset_folders.contains(name) && !missing.contains(name) {
                missing.push(name.clone());
            }
        }
        self.asset_folders.extend(missing);
    }

    /// Everything that used the material `old` uses `new`.
    fn renumber_material(&mut self, old: u32, new: u32) {
        for object in &mut self.objects {
            for material in with_placed(object).filter(|material| **material == Some(old)) {
                *material = Some(new);
            }
        }
        for material in &mut self.materials {
            let follows =
                matches!(&material.source, Source::Instance { parent, .. } if *parent == old);
            let calls = graphs(material).any(|graph| graph.called().any(|id| id == old));
            if !follows && !calls {
                continue;
            }
            let material = Arc::make_mut(material);
            if let Source::Instance { parent, .. } = &mut material.source {
                *parent = new;
            }
            for graph in graphs_mut(material) {
                renumber(graph, "function", old, new, |kind| {
                    kind == Kind::MaterialFunction
                });
            }
        }
    }

    fn renumber_image(&mut self, old: u32, new: u32) {
        let chosen: Vec<(u32, Vec<String>)> = (self.materials.iter())
            .filter(|known| self.chosen_images(known).any(|id| id == old))
            .map(|known| (known.id, self.image_parameters(known)))
            .collect();
        for material in &mut self.materials {
            let names = chosen.iter().find(|(id, _)| *id == material.id);
            let reads = graphs(material).any(|graph| own_images(graph).any(|id| id == old));
            if names.is_none() && !reads {
                continue;
            }
            let material = Arc::make_mut(material);
            if let (Source::Instance { values, .. }, Some((_, names))) =
                (&mut material.source, names)
            {
                for name in names {
                    if let Some(value) = values.get_mut(name)
                        && value.number() as u32 == old
                    {
                        *value = Value::Number(new as f32);
                    }
                }
            }
            for graph in graphs_mut(material) {
                renumber(graph, "image", old, new, Kind::has_image);
            }
        }
    }

    /// The names of the values of a Material Instance that are images.
    fn image_parameters(&self, material: &MaterialAsset) -> Vec<String> {
        let resolved = material.resolve(&self.materials);
        let nodes = resolved
            .into_iter()
            .flat_map(|(_, graph, _)| &graph.real().nodes);
        let nodes = nodes.filter(|node| node.kind == Kind::TextureParameter);
        nodes.map(|node| node.title()).collect()
    }

    /// Puts the code of all scenes of an older file into one list. Rules of the game go on running only
    /// where they did.
    pub fn join_code(&mut self) {
        let ids = |scripts: &[Arc<ScriptAsset>]| scripts.iter().map(|script| script.id).collect();
        let mut had: Vec<HashSet<u32>> = vec![ids(&self.scripts)];
        for other in &mut self.others {
            let numbers = join_scripts(&mut self.scripts, std::mem::take(&mut other.scripts));
            for given in other
                .objects
                .iter_mut()
                .flat_map(|object| &mut object.scripts)
            {
                // One that was in no list stays unknown, and is taken off later.
                given.script = numbers.get(&given.script).copied().unwrap_or(0);
            }
            had.push(numbers.into_values().collect());
        }
        let rules = self
            .scripts
            .iter()
            .filter(|script| script.is_kind(Start::Game));
        let rules: Vec<u32> = rules.map(|script| script.id).collect();
        let off = |had: &HashSet<u32>| {
            rules
                .iter()
                .copied()
                .filter(|id| !had.contains(id))
                .collect()
        };
        self.rules_off = off(&had[0]);
        for (other, had) in self.others.iter_mut().zip(&had[1..]) {
            other.rules_off = off(had);
        }
    }

    /// Gives the other scenes of a file what only the first one has there.
    pub fn spread_shared(&mut self) {
        for other in &mut self.others {
            other.scripts.clone_from(&self.scripts);
            other.reusables.clone_from(&self.reusables);
            other.sounds.clone_from(&self.sounds);
            other.attenuations.clone_from(&self.attenuations);
            other.screens.clone_from(&self.screens);
            other.mixer.clone_from(&self.mixer);
            other.export.clone_from(&self.export);
        }
    }

    /// The other way around, for a file that is going to be written.
    pub fn gather_shared(&mut self) {
        for other in &mut self.others {
            other.scripts.clear();
            other.shorten(&self.reusables);
            other.reusables.clear();
            other.sounds.clear();
            other.attenuations.clear();
            other.screens.clear();
            other.mixer = Default::default();
            other.export = Default::default();
        }
        let reusables = self.reusables.clone();
        self.shorten(&reusables);
    }
}

/// Mostly they are the very same ones, which is seen at once.
fn is_same<T: PartialEq>(a: &[Arc<T>], b: &[Arc<T>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
}

/// The images that the nodes of a graph read, without those in its functions.
fn own_images(graph: &Graph) -> impl Iterator<Item = u32> {
    let nodes = graph.nodes.iter().filter(|node| node.kind.has_image());
    let images = nodes.map(|node| node.get("image").number() as u32);
    images.filter(|image| *image != 0)
}

fn renumber(graph: &mut Graph, setting: &str, old: u32, new: u32, fits: impl Fn(Kind) -> bool) {
    for node in graph.nodes.iter_mut().filter(|node| fits(node.kind)) {
        if node.get(setting).number() as u32 == old {
            (node.settings).insert(setting.into(), Value::Number(new as f32));
        }
    }
}

fn free_id<T>(lists: [&Vec<Arc<T>>; 2], id: impl Fn(&T) -> u32) -> u32 {
    let ids = lists.into_iter().flatten().map(|known| id(known));
    ids.max().unwrap_or(0) + 1
}

/// Something in the assets with a name.
trait Named: Clone {
    fn id(&self) -> u32;
    fn name(&mut self) -> &mut String;
    fn is_called(&self) -> &str;
}

macro_rules! named {
    ($($kind:ident)*) => {$(
        impl Named for $kind {
            fn id(&self) -> u32 {
                self.id
            }
            fn name(&mut self) -> &mut String {
                &mut self.name
            }
            fn is_called(&self) -> &str {
                &self.name
            }
        }
    )*};
}

named!(MaterialAsset ImageAsset);

/// Two with the same name can't be told apart. The one that only this scene has gets a number.
fn rename_twins<T: Named>(all: &mut [Arc<T>], shared: &HashSet<u32>) {
    let mut taken: HashSet<String> = (all.iter())
        .filter(|known| shared.contains(&known.id()))
        .map(|known| known.is_called().to_string())
        .collect();
    for known in all.iter_mut().filter(|known| !shared.contains(&known.id())) {
        let name = known.is_called().to_string();
        let mut free = name.clone();
        let mut number = 2;
        while taken.contains(&free) {
            free = format!("{name} {number}");
            number += 1;
        }
        if free != name {
            Arc::make_mut(known).name().clone_from(&free);
        }
        taken.insert(free);
    }
}

/// Adds the files of another scene to a list. Returns which id each has there.
fn join_scripts(
    all: &mut Vec<Arc<ScriptAsset>>,
    mut more: Vec<Arc<ScriptAsset>>,
) -> HashMap<u32, u32> {
    // Other files name them, so those are changed too, and then they are not the same any more.
    let is_taken = |file: &ScriptAsset, all: &[Arc<ScriptAsset>]| {
        (all.iter()).any(|known| known.name == file.name && known.code != file.code)
    };
    let mut renamed: HashMap<String, String> = HashMap::new();
    loop {
        let clash = more.iter().find(|file| is_taken(file, all));
        let Some(old) = clash.map(|file| file.name.clone()) else {
            break;
        };
        let names: HashSet<&str> = (all.iter().chain(&more))
            .map(|known| known.name.as_str())
            .collect();
        let new = (2..)
            .map(|number| format!("{old}_{number}"))
            .find(|name| !names.contains(name.as_str()))
            .expect("there are more numbers than files");
        for file in &mut more {
            let file = Arc::make_mut(file);
            if file.name == old {
                file.name.clone_from(&new);
            }
            file.code = with_module(&file.code, &old, &new);
        }
        renamed.insert(old, new);
    }
    let mut numbers = HashMap::new();
    for file in more {
        let known = all.iter().find(|known| known.name == file.name);
        let id = match known {
            Some(known) => known.id,
            None => {
                let id = all.iter().map(|known| known.id).max().unwrap_or(0) + 1;
                all.push(Arc::new(ScriptAsset {
                    id,
                    ..ScriptAsset::clone(&file)
                }));
                id
            }
        };
        numbers.insert(file.id, id);
    }
    numbers
}

/// The code with `crate::old` as `crate::new`, also in `use crate::{old::Door, other::Key}`.
fn with_module(code: &str, old: &str, new: &str) -> String {
    let tokens = tokens(code);
    let word = |place: usize| tokens.get(place).map_or("", |token| token.1);
    // Where the name of the module is said.
    let mut places = Vec::new();
    for start in 0..tokens.len() {
        let is_path = matches!(word(start), "crate" | "super")
            && word(start + 1) == ":"
            && word(start + 2) == ":";
        if !is_path {
            continue;
        }
        if word(start + 3) != "{" {
            places.push(start + 3);
            continue;
        }
        let mut depth = 1;
        let mut place = start + 4;
        while depth > 0 && place < tokens.len() {
            if depth == 1 && matches!(word(place - 1), "{" | ",") {
                places.push(place);
            }
            match word(place) {
                "{" => depth += 1,
                "}" => depth -= 1,
                _ => {}
            }
            place += 1;
        }
    }
    let mut changed = String::new();
    let mut from = 0;
    for place in places.into_iter().filter(|place| word(*place) == old) {
        let at = tokens[place].0;
        changed += &code[from..at];
        changed += new;
        from = at + old.len();
        // The rest of the code goes on calling it what it did.
        if matches!(word(place + 1), ";" | "," | "}") {
            changed += &format!(" as {old}");
        } else if (1..=4)
            .map(|next| word(place + next))
            .eq([":", ":", "{", "self"])
            && word(place + 5) != "as"
        {
            let end = tokens[place + 4].0 + "self".len();
            changed += &code[from..end];
            changed += &format!(" as {old}");
            from = end;
        }
    }
    changed + &code[from..]
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::document::{Shape, VERSION};

    const RULES: &str = "use maximus::*;\ngame! { pub struct Rules {} }\nimpl Game for Rules {}";

    fn plain(shine: f32) -> Source {
        let mut graph = Graph::default();
        graph.set(1, "roughness", Value::Number(shine)).unwrap();
        Source::Nodes { graph, draft: None }
    }

    /// A scene with a reusable crate that has a material, and one that follows it.
    fn with_crate() -> (Document, u32) {
        let mut document = Document::default();
        let wood = document.add_material("Wood", plain(0.8));
        document.add(vec![Object {
            name: "Crate".into(),
            material: Some(wood),
            ..Object::new(Shape::Cube)
        }]);
        let id = document.save_reusable(document.objects.len() - 1).unwrap();
        (document, id)
    }

    #[test]
    fn a_module_gets_another_name_wherever_it_is_used() {
        for (code, wanted) in [
            ("use crate::door::Door;", "use crate::door_2::Door;"),
            (
                "use crate::{door::open, same::{door, one}, door};",
                "use crate::{door_2::open, same::{door, one}, door_2 as door};",
            ),
            (
                "use super::door; fn a() { door::open() }",
                "use super::door_2 as door; fn a() { door::open() }",
            ),
            (
                "use crate::door::{self, open}; use crate::{door::{self}};",
                "use crate::door_2::{self as door, open}; use crate::{door_2::{self as door}};",
            ),
            ("use crate::doors::door;", "use crate::doors::door;"),
        ] {
            assert_eq!(with_module(code, "door", "door_2"), wanted);
        }
    }

    #[test]
    fn a_change_in_one_scene_reaches_the_others() {
        let (mut first, id) = with_crate();
        let mut second = Document::default();
        // Its own material has the same number and the same name.
        let own = second.add_material("Wood", plain(0.1));
        second.objects[1].material = Some(own);
        assert!(second.take_shared(&first));
        assert!(!second.take_shared(&first));
        let name = |document: &Document, object: usize| {
            let id = document.objects[object].material.unwrap();
            document.material(id).unwrap().name.clone()
        };
        assert_eq!(name(&second, 1), "Wood 2");
        assert_eq!(second.materials.len(), 2);

        let mut placed = second.one_of(id, Vec3::X).unwrap();
        placed.mass = 3.0;
        second.add(vec![placed]);
        let last = second.objects.len() - 1;
        assert_eq!(name(&second, last), "Wood");
        let changed = first.objects.len() - 1;
        first.objects[changed].glow = 4.0;
        first.objects[changed].mass = 9.0;
        first.update_reusable(changed).unwrap();
        let wood = first.objects[changed].material.unwrap();
        first.material_mut(wood).unwrap().name = "Oak".into();
        assert!(second.take_shared(&first));
        let there = &second.objects[last];
        assert_eq!(
            (there.glow, there.mass, there.position),
            (4.0, 3.0, Vec3::X)
        );
        assert_eq!(name(&second, last), "Oak");
        assert_eq!(name(&second, 1), "Wood 2");

        // And back. What nobody needs any more is gone, and the rest is as before.
        second.delete_reusable(id).unwrap();
        second.objects.pop();
        assert!(first.take_shared(&second));
        assert!(first.reusables.is_empty());
        assert_eq!(first.objects[changed].reusable, None);
        assert_eq!(name(&first, changed), "Oak");
    }

    #[test]
    fn a_material_is_shared_with_what_it_needs() {
        let mut first = Document::default();
        let parent = first.add_material("Paint", plain(0.5));
        let values = Default::default();
        let red = first.add_material("Red", Source::Instance { parent, values });
        first.add_material("Other", plain(0.2));
        first.material_mut(red).unwrap().shared = true;
        let mut second = Document::default();
        second.take_shared(&first);
        let names: Vec<_> = second.materials.iter().map(|known| &known.name).collect();
        assert_eq!(names, ["Paint", "Red"]);
        second.objects[1].material = Some(red);
        // Not shared any more, the scene that uses it keeps it.
        first.material_mut(red).unwrap().shared = false;
        second.take_shared(&first);
        assert!(second.material(red).is_some_and(|known| !known.shared));
        assert!(!second.take_shared(&first));
    }

    #[test]
    fn the_code_of_older_projects_becomes_one_list() {
        let scene = |rules: &str, code: &str| {
            let mut scene = Document::default();
            let door = scene.add_script("door", Some(code));
            let same = scene.add_script("same", Some("pub fn one() {}"));
            scene.add_script(rules, Some(RULES));
            for script in [door, same] {
                let given = crate::scripts::AttachedScript::new(script);
                scene.objects[1].scripts.push(given);
            }
            scene
        };
        let mut file = scene("points", "use crate::same::one;");
        let other = "use crate::door; // crate::same\nuse crate::same::one; fn door() {}";
        file.others = vec![scene("waves", other)];
        file.others[0].scripts.reverse();
        let text = serde_json::to_string(&file).unwrap();
        let version = |number: u32| format!("\"version\":{number},");
        let text = text.replace(&version(VERSION), &version(WITH_SHARED - 1));
        let read = Document::parse(&text).unwrap();
        let names = |document: &Document| -> Vec<String> {
            document
                .scripts
                .iter()
                .map(|known| known.name.clone())
                .collect()
        };
        assert_eq!(names(&read), ["door", "same", "points", "waves", "door_2"]);
        let second = &read.others[0];
        assert_eq!(names(second), names(&read));
        let given = second.objects[1].scripts.iter();
        let given = given.map(|given| second.script(given.script).unwrap().name.as_str());
        assert_eq!(given.collect::<Vec<_>>(), ["door_2", "same"]);
        let code = &second.scripts[4].code;
        assert!(code.starts_with(
            "use crate::door_2 as door; // crate::same\nuse crate::same::one; fn door"
        ));
        // Each scene goes on having its own rules.
        let runs = |document: &Document| -> Vec<String> {
            let rules = document.scripts.iter().filter(|script| script.is_game());
            let rules = rules.filter(|script| document.runs_rules(script.id));
            rules.map(|script| script.name.clone()).collect()
        };
        assert_eq!(
            (runs(&read), runs(second)),
            (vec!["points".into()], vec!["waves".into()])
        );
    }

    #[test]
    fn a_file_has_everything_once() {
        let (mut first, id) = with_crate();
        first.add_script("rules", Some(RULES));
        let mut second = Document::default();
        second.name = "Second".into();
        second.take_shared(&first);
        let mut placed = second.one_of(id, Vec3::X).unwrap();
        placed.color = [1.0, 0.0, 0.0];
        second.add(vec![placed, second.one_of(id, Vec3::Y).unwrap()]);
        first.others = vec![second.clone()];
        let folder = std::env::temp_dir();
        let text = serde_json::to_string(&first.for_file(&folder.join("a.json"))).unwrap();
        assert_eq!(text.matches("struct Rules").count(), 1);
        assert_eq!(text.matches(r#""own":["color"]"#).count(), 1, "{text}");
        let read = Document::parse(&text).unwrap();
        assert!(read.others[0].objects == second.objects);
        assert!(read.others[0].reusables == first.reusables);
        assert!(read.objects == first.objects && read.scripts == first.scripts);
    }

    #[test]
    fn sounds_belong_to_every_scene() {
        use crate::sounds::{AttenuationAsset, ObjectSound, SoundAsset};
        let mut first = Document::default();
        first.attenuations.push(Arc::new(AttenuationAsset {
            id: 3,
            name: "Near".into(),
            settings: Default::default(),
            folder: Some("Noises".into()),
        }));
        let mut horn = SoundAsset::of_file("Horn".into(), "horn.ogg".into(), None);
        (horn.id, horn.attenuation) = (7, Some(3));
        first.sounds.push(Arc::new(horn));

        // A reusable object plays it, also where it is placed in another scene.
        first.objects[1].sound = Some(ObjectSound {
            sound: Some(7),
            shared: Some(3),
            ..ObjectSound::default()
        });
        let id = first.save_reusable(1).unwrap();
        let mut second = Document::default();
        second.name = "Second".into();
        assert!(second.take_shared(&first));
        assert!(!second.take_shared(&first));
        assert!(second.asset_folders.contains(&"Noises".to_string()));
        second.add(vec![second.one_of(id, Vec3::X).unwrap()]);
        first.others = vec![second.clone()];
        let path = std::env::temp_dir().join("a.json");
        let text = serde_json::to_string(&first.for_file(&path)).unwrap();
        assert_eq!(text.matches("horn.ogg").count(), 1);
        let read = Document::parse(&text).unwrap();
        assert!(read.others[0].objects == second.objects);
        assert!(read.others[0].sounds == first.sounds);

        // Without the sound, nothing plays it any more.
        first.sounds.clear();
        first.check_sounds().unwrap();
        assert!(second.take_shared(&first));
        let own = second.objects.last().unwrap().sound.as_ref().unwrap();
        assert_eq!((own.sound, own.shared), (None, Some(3)));
    }
}
