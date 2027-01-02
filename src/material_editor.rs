//! What the material editor does: every change to materials, images and nodes, and which of them
//! are open.
//!
//! graph_ui.rs draws the nodes, and material_ui.rs everything around them.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf, absolute},
    sync::Arc,
};

use egui::{Pos2, TextureHandle};

use crate::{
    document::{Document, Shape},
    editor::{Below, Command, Editor, Level, Play},
    editor_ui::{
        CODE_FOLDER, IMAGE_FOLDER, MATERIAL_FOLDER, MODEL_FOLDER, REUSABLE_FOLDER, SCREEN_FOLDER,
        SKY_FOLDER, SOUND_FOLDER,
    },
    file_assets::FileKind,
    file_window::Purpose,
    graph_canvas::View,
    graph_ui::{Held, Menu},
    material_graph::{Blend, Checked, Compiled, Displacement, Graph, Kind, Pin, Shading, Value},
    material_preview::Shown,
    materials::{ImageAsset, MaterialAsset, Source, by_id},
    model::Image,
    read_files::ReadModel,
};

/// Everything that can be done with materials. Materials, images, nodes, inputs and outputs are
/// named by their id, and objects by their place in the list.
#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    /// Makes a material, without opening it. Objects can get it at once.
    New(Vec<usize>),
    /// Makes a material that shows an image, for objects.
    FromImage(u32, Vec<usize>),
    /// A material that others can use as a node.
    NewFunction,
    /// Makes a function of nodes of a material, which then uses it.
    Collapse(u32, Vec<u32>),
    /// Makes an instance of a material. Objects can get it at once.
    Instance(u32, Vec<usize>),
    Rename(u32, String),
    Duplicate(u32),
    Delete(u32),
    /// Lets every scene of the project use it, or only this one.
    Share(u32, bool),
    /// Gives objects a material, or their own simple color. Shapes without a material,
    /// such as lamps, stay as they are.
    Assign(Vec<usize>, Option<u32>),
    /// Makes an instance follow another material.
    SetParent(u32, u32),
    /// Changes a parameter of an instance. Without a value, it follows the parent again.
    SetValue(u32, String, Option<Value>),
    /// Asks for an image file, for the scene or also for a node of a material.
    Import(Option<(u32, u32)>),
    ImportFile(PathBuf),
    /// The image file that was chosen after `Import`, and the node that asked for it.
    ImportChosen(PathBuf, Option<(u32, u32)>),
    RenameImage(u32, String),
    DeleteImage(u32),
    /// Shows a material in a tab, or chooses it if it is an instance.
    Open(u32),
    /// Closes the tab of a material. Asks first if there are changes that were not applied.
    Close(u32),
    /// Goes back to the tab of the scene.
    ShowScene,
    /// Lets the scene show the changes.
    Apply(u32),
    /// Goes back to what the scene shows.
    Discard(u32),
    /// Changes the nodes of a material.
    Edit(u32, Edit),
}

/// A change to the nodes of a material.
#[derive(Clone, PartialEq, Debug)]
pub enum Edit {
    Add {
        kind: Kind,
        place: [f32; 2],
        settings: Vec<(String, Value)>,
        /// Connected to the first pin that fits.
        wire: Option<Pin>,
    },
    Remove(Vec<u32>),
    /// Adds copies of nodes, moved by some way.
    Paste(Graph, [f32; 2]),
    Place(Vec<(u32, [f32; 2])>),
    Set(u32, String, Value),
    Connect(Pin, Pin),
    /// Moves the end of a wire from an input to another.
    Reconnect(Pin, Pin),
    /// Removes all wires of an input or an output.
    Disconnect(Pin),
    /// Removes all wires of some nodes.
    DisconnectNodes(Vec<u32>),
    MakeParameter(u32),
    /// Gives a node a name. Without one, it is called what it is.
    Rename(u32, String),
    /// Writes something above a node.
    Note(u32, String),
    /// Lets the wire to an input go through a new point.
    Reroute(Pin, [f32; 2]),
    /// Gives a Reroute a name, by which it can be used elsewhere.
    NameReroute(u32),
    /// Puts the nodes of a function in the place of the node that uses it.
    Expand(u32),
    /// What a function does.
    About(String),
    /// How the displacement moves the surface.
    Displace(Displacement),
    /// What happens to what is behind it, and from which value of the mask on it has no hole.
    Blend(Blend, f32),
    TwoSided(bool),
    /// How light acts on it.
    Shade(Shading),
    /// How much light shines through, and how far it gets inside.
    Inside(f32, f32),
    /// Removes the nodes that change nothing.
    Clean,
}

/// Something in the assets that can be chosen, or dragged somewhere.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Asset {
    Shape(Shape),
    Material(u32),
    Image(u32),
    /// A file with code.
    Code(u32),
    Sound(u32),
    /// How sounds get quieter with the distance.
    Attenuation(u32),
    /// What players see over the game.
    Screen(u32),
    /// An object for all scenes.
    Reusable(u32),
    /// A group of the Mixer, which isn't in a folder.
    Group(u32),
    /// A 3D model or an HDRI.
    File(u32),
}

/// A short message below the nodes.
pub struct Note {
    pub text: String,
    pub is_error: bool,
}

/// What has to be worked out from the nodes of a graph to draw them and what is around them.
pub struct Facts {
    pub checked: Checked,
    pub compiled: Compiled,
    /// The ids of the images that it reads, each once.
    pub images: Vec<u32>,
    /// Some nodes change nothing.
    pub has_unused: bool,
    /// The names of the parameters, each with the node to go to for it: one in a function leads to the
    /// node that uses that.
    pub parameters: Vec<(u32, String)>,
}

impl Facts {
    fn of(graph: &Graph) -> Self {
        let mut images: Vec<_> = graph.images().collect();
        images.sort_unstable();
        images.dedup();
        let owners = graph.flat().owners;
        let parameters = graph.parameters().into_iter().map(|node| {
            let shown = owners.get(&node.id).copied();
            (shown.unwrap_or(node.id), node.title())
        });
        Self {
            checked: graph.check(),
            compiled: graph.compile(None),
            images,
            has_unused: !graph.unused().is_empty(),
            parameters: parameters.collect(),
        }
    }
}

/// The open materials, and how they are looked at. What they are is in the document.
#[derive(Default)]
pub struct MaterialTabs {
    /// The ids of the materials with a tab.
    pub open: Vec<u32>,
    /// The one that is seen instead of the scene.
    pub shown: Option<u32>,
    /// What was chosen in the assets.
    pub asset: Option<Asset>,
    /// To be scrolled to when it is next drawn.
    pub reveal: Option<Asset>,
    pub views: HashMap<u32, View>,
    /// The selected nodes.
    pub nodes: Vec<u32>,
    /// The preview shows only what this node gives.
    pub previewed: Option<u32>,
    pub note: Option<Note>,
    pub show_problems: bool,
    /// The material whose tab closes after an answer about its changes.
    pub closing: Option<u32>,
    pub copied: Option<Graph>,
    /// What the graph and the palette are searched for.
    pub searches: [String; 2],
    pub held: Option<Held>,
    pub menu: Option<Menu>,
    /// Where the mouse was last, in the graph.
    pub pointer: Option<[f32; 2]>,
    /// The first field in the details should get the keyboard.
    pub rename: bool,
    /// What the preview is put on: a ball, a cube or a plane.
    pub shape: usize,
    /// Nodes that have nothing to do with the selected ones are nearly invisible.
    pub only_related: bool,
    pub show_code: bool,
    /// How far it was turned, in radians.
    pub turned: [f32; 2],
    pub pictures: HashMap<u32, (Arc<Image>, TextureHandle)>,
    /// Each with what it was drawn of, by the file. None if there is nothing to see.
    pub model_pictures: HashMap<PathBuf, (Arc<ReadModel>, Option<TextureHandle>)>,
    /// The frame in which the last one was drawn.
    pub drew_model: Option<u64>,
    pub previews: Shown,
    /// See `Editor::shown_facts`. The material is what they were found out from.
    facts: RefCell<Option<(Arc<MaterialAsset>, Arc<Facts>)>>,
    /// The person goes on with something else, so nothing opens and nothing is chosen.
    pub quiet: bool,
}

impl MaterialTabs {
    /// Forgets what is no longer there.
    pub fn check(&mut self, document: &Document) {
        let has = |id: &u32| by_id(&document.materials, *id).is_some();
        self.open.retain(has);
        self.shown = self.shown.filter(has);
        self.closing = self.closing.filter(has);
        self.asset = self.asset.filter(|asset| match asset {
            Asset::Material(id) => has(id),
            Asset::Image(id) => document.image(*id).is_some(),
            Asset::Code(id) => document.script(*id).is_some(),
            Asset::Sound(id) => document.sound(*id).is_some(),
            Asset::Attenuation(id) => document.attenuation(*id).is_some(),
            Asset::Screen(id) => document.screen(*id).is_some(),
            Asset::Reusable(id) => document.reusable(*id).is_some(),
            Asset::Group(id) => document.mixer.group(*id).is_some(),
            Asset::File(id) => document.file(*id).is_some(),
            Asset::Shape(_) => true,
        });
        let shown = self.shown.and_then(|id| document.material(id)?.draft());
        let has_node = |id: &u32| shown.is_some_and(|graph| graph.node(*id).is_some());
        self.nodes.retain(has_node);
        self.previewed = self.previewed.filter(has_node);
        // Each picture of a model keeps the whole model in memory.
        let has_file = |file: &PathBuf| document.files.iter().any(|known| known.file == *file);
        self.model_pictures.retain(|file, _| has_file(file));
        self.pictures.retain(|id, _| document.image(*id).is_some());
    }

    pub fn say(&mut self, text: impl Into<String>, is_error: bool) {
        let text = text.into();
        self.note = Some(Note { text, is_error });
    }
}

impl Document {
    pub fn material(&self, id: u32) -> Option<&Arc<MaterialAsset>> {
        by_id(&self.materials, id)
    }

    pub fn material_mut(&mut self, id: u32) -> Result<&mut MaterialAsset, String> {
        let known = self.materials.iter_mut().find(|known| known.id == id);
        let known = known.ok_or_else(|| format!("There is no material {id}."))?;
        Ok(Arc::make_mut(known))
    }

    pub fn image(&self, id: u32) -> Option<&Arc<ImageAsset>> {
        self.images.iter().find(|image| image.id == id)
    }

    /// How many objects have a material. Reusable ones count too.
    pub fn users(&self, id: u32) -> usize {
        let objects = self.all_objects();
        objects.filter(|object| object.uses(id)).count()
    }

    /// The instances that follow a material directly.
    pub fn instances(&self, id: u32) -> impl Iterator<Item = &Arc<MaterialAsset>> {
        let follows = move |material: &&Arc<MaterialAsset>| matches!(material.source, Source::Instance { parent, .. } if parent == id);
        self.materials.iter().filter(follows)
    }

    /// The materials whose nodes read an image, also in changes that were not applied.
    pub fn readers(&self, image: u32) -> Vec<&str> {
        let reads = |graph: &Graph| graph.images().any(|id| id == image);
        let materials = self.materials.iter().filter(|material| {
            matches!(&material.source, Source::Nodes { graph, draft }
                if reads(graph) || draft.as_ref().is_some_and(reads))
                || self.chosen_images(material).any(|id| id == image)
        });
        materials.map(|material| material.name.as_str()).collect()
    }

    /// The images that a Material Instance has in place of those of its parent.
    pub fn chosen_images<'a>(&'a self, material: &'a MaterialAsset) -> impl Iterator<Item = u32> {
        let values = match &material.source {
            Source::Instance { values, .. } => Some(values),
            Source::Nodes { .. } => None,
        };
        let resolved = values.and_then(|_| material.resolve(&self.materials));
        let nodes = resolved.into_iter().flat_map(|(_, graph, _)| &graph.nodes);
        let nodes = nodes.filter(|node| node.kind == Kind::TextureParameter);
        nodes.filter_map(move |node| Some(values?.get(&node.title())?.number() as u32))
    }

    fn free_material_id(&self) -> u32 {
        let highest = self.materials.iter().map(|known| known.id).max();
        highest.unwrap_or(0) + 1
    }

    /// Adds a material under a name that no other has, and returns its id.
    pub fn add_material(&mut self, name: &str, source: Source) -> u32 {
        let id = self.free_material_id();
        let taken = self.materials.iter().map(|known| known.name.as_str());
        let name = free_name(name, &taken.collect::<Vec<_>>());
        let material = MaterialAsset {
            id,
            name,
            source,
            folder: None,
            shared: false,
        };
        self.materials.push(Arc::new(material));
        id
    }

    fn assign(&mut self, objects: &[usize], material: Option<u32>) -> Result<(), String> {
        if let Some(id) = material
            && self.material(id).is_none()
        {
            return Err(format!("There is no material {id}."));
        }
        let known = |index: &usize| self.objects.get(*index).ok_or("No such object.");
        let mut shapes = objects.iter().map(|index| Ok(known(index)?.shape));
        let shapes = shapes.by_ref().collect::<Result<Vec<_>, String>>()?;
        if !objects.is_empty() && !shapes.iter().any(|shape| shape.has_material()) {
            return Err(
                "Lamps, water, particles, cameras, generators, volumes and sounds have no material.".into(),
            );
        }
        for &index in objects {
            let object = &mut self.objects[index];
            if object.shape.has_material() {
                object.material = material;
            }
        }
        Ok(())
    }

    /// The parameters that a material has, each with the value it follows if it has none of its
    /// own, and its own.
    pub fn parameters(&self, id: u32) -> Vec<Parameter<'_>> {
        let Some((material, (_, graph, values))) = self
            .material(id)
            .and_then(|material| Some((material, material.resolve(&self.materials)?)))
        else {
            return Vec::new();
        };
        let above = match &material.source {
            Source::Instance { parent, .. } => (self.material(*parent))
                .and_then(|parent| parent.resolve(&self.materials))
                .map(|(.., values)| values),
            Source::Nodes { .. } => None,
        };
        let above = above.unwrap_or_default();
        let own = match &material.source {
            Source::Instance { values, .. } => values.clone(),
            Source::Nodes { .. } => BTreeMap::new(),
        };
        let nodes = graph.parameters().into_iter();
        let parameters = nodes.map(|node| {
            let name = node.title();
            let usual = above.get(name.as_str()).copied().cloned();
            let setting = node.kind.parameter().unwrap_or("value");
            let usual = usual.unwrap_or_else(|| node.get(setting));
            let value = values.get(name.as_str()).copied().cloned();
            Parameter {
                node,
                value: value.unwrap_or_else(|| usual.clone()),
                usual,
                is_own: own.contains_key(&name),
                name,
            }
        });
        parameters.collect()
    }
}

/// A parameter of a material, as an instance sees it.
pub struct Parameter<'a> {
    pub node: &'a crate::material_graph::Node,
    pub name: String,
    pub value: Value,
    /// What the parent gives.
    pub usual: Value,
    /// The instance has a value of its own.
    pub is_own: bool,
}

fn known_folder(document: &Document, material: u32) -> Option<String> {
    let folder = document.asset_folder(Asset::Material(material));
    folder.map(String::from)
}

/// A name that is not taken yet, such as `Brick 2`.
pub fn free_name(name: &str, taken: &[&str]) -> String {
    let name = name.trim();
    let name = if name.is_empty() { "Unnamed" } else { name };
    if !taken.contains(&name) {
        return name.into();
    }
    let base = match name.rsplit_once(' ') {
        Some((base, end)) if end.parse::<u32>().is_ok() => base,
        _ => name,
    };
    (2..)
        .map(|number| format!("{base} {number}"))
        .find(|name| !taken.contains(&name.as_str()))
        .expect("there are more numbers than materials")
}

/// What an image is called, going by its file: `brick_wall_diff_1k.jpg` becomes `Brick Wall Diff 1k`.
pub fn image_name(file: &Path) -> String {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let words = name.split(['_', '-', ' ', '.']);
    let words = words.filter(|word| !word.is_empty());
    let words: Vec<_> = words.map(crate::editor_ui::capitalized).collect();
    words.join(" ")
}

/// The name of an image without what it is for, for a material.
fn plain_name(name: &str) -> String {
    const PURPOSES: [&str; 22] = [
        "color",
        "colour",
        "col",
        "diff",
        "diffuse",
        "albedo",
        "basecolor",
        "bumps",
        "normal",
        "nor",
        "gl",
        "rough",
        "roughness",
        "metal",
        "metallic",
        "glow",
        "1k",
        "2k",
        "4k",
        "8k",
        "arm",
        "ao",
    ];
    let mut words: Vec<_> = name.split(' ').collect();
    while words.len() > 1
        && let Some(last) = words.last()
        && PURPOSES.contains(&last.to_lowercase().as_str())
    {
        words.pop();
    }
    words.join(" ")
}

pub const IMAGE_FILES: (&str, &[&str]) = ("Image", &["png", "jpg", "jpeg"]);

pub fn is_image(path: &Path) -> bool {
    let ending = path.extension().unwrap_or_default().to_string_lossy();
    IMAGE_FILES.1.contains(&ending.to_lowercase().as_str())
}

impl Editor {
    /// The material whose nodes are seen, with its nodes as they are being edited.
    pub fn shown_graph(&self) -> Option<(u32, &Graph)> {
        let id = self.materials.shown?;
        Some((id, self.document.material(id)?.draft()?))
    }

    /// What is known about that graph. It is asked for several times in every frame, and only found out
    /// again after a change.
    pub fn shown_facts(&self) -> Option<Arc<Facts>> {
        let material = self.document.material(self.materials.shown?)?;
        let graph = material.draft()?;
        let mut known = self.materials.facts.borrow_mut();
        // As long as the material is kept here, every change makes another one.
        if let Some((known, facts)) = &*known
            && Arc::ptr_eq(known, material)
        {
            return Some(facts.clone());
        }
        let facts = Arc::new(Facts::of(graph));
        *known = Some((material.clone(), facts.clone()));
        Some(facts)
    }

    pub fn act(&mut self, act: Act) {
        self.commands.push(Command::Material(act));
    }

    /// Changes the nodes of the material that is seen.
    pub fn edit_nodes(&mut self, edit: Edit) {
        if let Some(id) = self.materials.shown {
            self.act(Act::Edit(id, edit));
        }
    }

    /// Does something for the person, and shows them if it went wrong.
    pub fn run_act(&mut self, act: Act) {
        let is_in_graph = matches!(act, Act::Edit(..) | Act::Apply(_));
        if is_in_graph {
            self.materials.note = None;
        }
        // Several files can go wrong at once, and there is only one note beside the nodes.
        let imports = matches!(act, Act::ImportFile(_) | Act::ImportChosen(..));
        if let Err(error) = self.act_now(act) {
            if self.materials.shown.is_some() && !imports {
                self.materials.say(error, true);
            } else {
                self.fail(error);
            }
        }
    }

    /// The same for an AI tool, which leaves alone what the person looks at.
    pub fn act_quietly(&mut self, act: Act) -> Result<Option<u32>, String> {
        self.materials.quiet = true;
        let result = self.act_now(act);
        self.materials.quiet = false;
        result
    }

    /// Does something with materials. Returns the id of what was made, if anything was.
    pub fn act_now(&mut self, act: Act) -> Result<Option<u32>, String> {
        let result = self.do_act(act);
        // What uses a function has to know how it is now.
        self.document.link_functions();
        result
    }

    fn do_act(&mut self, act: Act) -> Result<Option<u32>, String> {
        let unknown = |id: u32| format!("There is no material {id}.");
        match act {
            Act::New(objects) => {
                let source = Source::Nodes {
                    graph: Graph::default(),
                    draft: None,
                };
                let folder = self.seen_asset_folder().filter(|_| !self.materials.quiet);
                let id = self.document.add_material("Material", source);
                self.document.material_mut(id)?.folder = folder.clone();
                self.give(&objects, id)?;
                // Its tab opens when it is double clicked, as with any file.
                if objects.is_empty() {
                    self.reveal_new(id);
                }
                return Ok(Some(id));
            }
            Act::NewFunction => {
                let source = Source::Nodes {
                    graph: Graph::new_function(),
                    draft: None,
                };
                let folder = self.seen_asset_folder().filter(|_| !self.materials.quiet);
                let id = self.document.add_material("Function", source);
                self.document.material_mut(id)?.folder = folder;
                self.reveal_new(id);
                return Ok(Some(id));
            }
            Act::Collapse(id, nodes) => {
                let known = self.document.material(id).ok_or_else(|| unknown(id))?;
                let mut next = known.draft().ok_or("An instance has no nodes.")?.clone();
                let folder = known.folder.clone();
                let new = self.document.free_material_id();
                if let Source::Nodes { graph, .. } = &known.source {
                    next.reserved = graph.highest_id();
                }
                let (graph, node) = next.collapse(&nodes, new)?;
                let source = Source::Nodes { graph, draft: None };
                let made = self.document.add_material("Function", source);
                self.document.material_mut(made)?.folder = folder;
                self.document.link(&mut next);
                self.take_graph(id, next)?;
                if self.materials.shown == Some(id) && !self.materials.quiet {
                    self.materials.nodes = vec![node];
                    self.materials.say("Made a function of these nodes", false);
                }
                return Ok(Some(made));
            }
            Act::FromImage(image, objects) => {
                let known = self
                    .document
                    .image(image)
                    .ok_or("There is no such image.")?;
                let (name, reading) = (plain_name(&known.name), known.reading());
                let mut graph = Graph::default();
                let node = graph.add(Kind::TextureSample, [-240.0, 0.0])?;
                graph.set(node, "image", Value::Number(image as f32))?;
                graph.set(node, "read_as", Value::Text(reading.into()))?;
                let (output, input) = match reading {
                    "Normal" => ("rgb", "normal"),
                    "Linear" if known.is_height() => ("r", "displacement"),
                    "Linear" => ("r", "roughness"),
                    _ => ("rgb", "base_color"),
                };
                graph.connect(node, output, 1, input)?;
                // A decal has the shape of its image.
                let is_decal = |&object: &usize| {
                    let object = self.document.objects.get(object);
                    object.is_some_and(|object| object.shape == Shape::Decal)
                };
                if input == "base_color" && !objects.is_empty() && objects.iter().all(is_decal) {
                    graph.blend = Blend::Masked;
                    graph.connect(node, "a", 1, "opacity_mask")?;
                }
                let source = Source::Nodes { graph, draft: None };
                let id = self.document.add_material(&name, source);
                self.give(&objects, id)?;
                if let [object] = objects[..]
                    && !self.materials.quiet
                {
                    self.commands.push(Command::Select(Some(object)));
                }
                return Ok(Some(id));
            }
            Act::Instance(parent, objects) => {
                let known = self.document.material(parent);
                let name = known.ok_or_else(|| unknown(parent))?.name.clone();
                if self.materials.shown == Some(parent) {
                    self.apply(parent)?;
                }
                let source = Source::Instance {
                    parent,
                    values: BTreeMap::new(),
                };
                let folder = known_folder(&self.document, parent);
                let name = format!("{name} Instance");
                let id = self.document.add_material(&name, source);
                self.document.material_mut(id)?.folder = folder;
                self.give(&objects, id)?;
                if objects.is_empty() {
                    self.choose(Asset::Material(id));
                }
                return Ok(Some(id));
            }
            Act::Rename(id, name) => {
                let others = self.document.materials.iter();
                let others = others.filter(|known| known.id != id);
                let others: Vec<_> = others.map(|known| known.name.as_str()).collect();
                let name = free_name(&name, &others);
                self.document.material_mut(id)?.name = name;
            }
            Act::Duplicate(id) => {
                let known = self.document.material(id).ok_or_else(|| unknown(id))?;
                let (name, source) = (known.name.clone(), known.source.clone());
                let folder = known.folder.clone();
                let id = self.document.add_material(&name, source);
                self.document.material_mut(id)?.folder = folder;
                self.choose(Asset::Material(id));
                return Ok(Some(id));
            }
            Act::Delete(id) => {
                let known = self.document.material(id).ok_or_else(|| unknown(id))?;
                let users = self.document.users(id);
                let children = self.document.instances(id).count();
                let callers = self.document.callers(id);
                let caller = callers.map(|known| known.name.clone()).next();
                let reason = match (users, children) {
                    _ if let Some(caller) = caller => Some(format!("{caller} uses it as a node")),
                    (0, 0) => None,
                    (0, 1) => Some("a Material Instance follows it".into()),
                    (0, _) => Some(format!("{children} Material Instances follow it")),
                    (1, _) => Some("an object uses it".into()),
                    _ => Some(format!("{users} objects use it")),
                };
                if let Some(reason) = reason {
                    return Err(format!("{} can't be deleted: {reason}.", known.name));
                }
                self.document.materials.retain(|known| known.id != id);
                self.materials.check(&self.document);
            }
            Act::Share(id, shared) => self.document.material_mut(id)?.shared = shared,
            Act::Assign(objects, material) => self.document.assign(&objects, material)?,
            Act::SetParent(id, parent) => {
                let mut next = self.document.clone();
                match &mut next.material_mut(id)?.source {
                    Source::Instance { parent: known, .. } => *known = parent,
                    Source::Nodes { .. } => {
                        return Err("Only a Material Instance has a parent.".into());
                    }
                }
                let asset = next.material(id).ok_or_else(|| unknown(id))?;
                if asset.resolve(&next.materials).is_none() {
                    return Err("That material follows this one, or doesn't exist.".into());
                }
                self.document = next;
            }
            Act::SetValue(id, name, value) => {
                let known = self.document.parameters(id);
                let known = known.iter().find(|known| known.name == name);
                let known = known.ok_or_else(|| format!("There is no parameter {name:?}."))?;
                let is_image = known.node.kind.has_image();
                if let Some(value) = &value
                    && is_image
                    && self.document.image(value.number() as u32).is_none()
                {
                    return Err("There is no such image.".into());
                }
                let value = match (&known.usual, value) {
                    (_, None) => None,
                    (Value::Flag(_), Some(value)) => Some(Value::Flag(value.number() > 0.5)),
                    (Value::Color(_), Some(value)) => Some(Value::Color(value.color())),
                    (_, Some(value)) => Some(Value::Number(value.number())),
                };
                let is_finite = |value: &Value| value.color().iter().all(|part| part.is_finite());
                if !value.as_ref().is_none_or(is_finite) {
                    return Err("That number is too large.".into());
                }
                match (&mut self.document.material_mut(id)?.source, value) {
                    (Source::Instance { values, .. }, Some(value)) => {
                        values.insert(name, value);
                    }
                    (Source::Instance { values, .. }, None) => {
                        values.remove(&name);
                    }
                    (Source::Nodes { .. }, _) => {
                        let text = "Only a Material Instance has values of its own. Change the \
                                    nodes instead.";
                        return Err(text.into());
                    }
                }
            }
            Act::Import(node) => self.ask_for_file(Purpose::Image(node)),
            Act::ImportChosen(path, node) => {
                let image = self.import_image(&path)?;
                if let Some((material, node)) = node {
                    self.act_now(Act::Edit(material, self.image_edit(node, image)))?;
                }
                return Ok(Some(image));
            }
            Act::ImportFile(path) => {
                let image = self.import_image(&path)?;
                // Dropped on the window while its nodes are seen, it is for those.
                if !self.materials.quiet
                    && self.is_in_graph()
                    && let Some(id) = self.materials.shown
                    && let Some(place) = self.free_place_for(Kind::TextureSample)
                {
                    self.act_now(Act::Edit(id, self.image_node(image, place)))?;
                }
                return Ok(Some(image));
            }
            Act::RenameImage(id, name) => {
                let others = self.document.images.iter();
                let others = others.filter(|known| known.id != id);
                let others: Vec<_> = others.map(|known| known.name.as_str()).collect();
                let name = free_name(&name, &others);
                let image = self.document.images.iter_mut().find(|image| image.id == id);
                Arc::make_mut(image.ok_or("There is no such image.")?).name = name;
            }
            Act::DeleteImage(id) => {
                let known = self.document.image(id).ok_or("There is no such image.")?;
                let screen = self.document.screens_with_image(id).next();
                if let Some(user) = self.document.readers(id).first().copied().or(screen) {
                    let name = &known.name;
                    return Err(format!("{name} can't be deleted: {user} uses it."));
                }
                self.document.images.retain(|image| image.id != id);
                self.materials.check(&self.document);
            }
            Act::Open(id) => {
                let known = self.document.material(id).ok_or_else(|| unknown(id))?;
                if known.is_instance() {
                    self.show_viewport();
                    self.choose(Asset::Material(id));
                } else {
                    self.open_material(id);
                }
            }
            Act::Close(id) => {
                let known = self.document.material(id);
                if known.is_some_and(|known| known.is_waiting()) {
                    self.materials.closing = Some(id);
                } else {
                    self.close_material(id);
                }
            }
            Act::ShowScene => self.show_viewport(),
            Act::Apply(id) => self.apply(id)?,
            Act::Discard(id) => {
                if let Source::Nodes { draft, .. } = &mut self.document.material_mut(id)?.source {
                    *draft = None;
                }
                self.materials.check(&self.document);
            }
            Act::Edit(id, edit) => return self.edit_graph(id, edit),
        }
        Ok(None)
    }

    /// Shows the person a material that was just made in the assets, because nothing else says so.
    fn reveal_new(&mut self, id: u32) {
        if !self.materials.quiet {
            self.choose(Asset::Material(id));
            self.open_below(Below::Assets);
            self.searches[1].clear();
        }
    }

    /// Gives objects a material that was just made. It is gone again if they can't have one.
    fn give(&mut self, objects: &[usize], id: u32) -> Result<(), String> {
        let in_it = self.seen_asset_folder().is_some()
            && self.document.asset_folder(Asset::Material(id))
                == self.seen_asset_folder().as_deref();
        if !self.materials.quiet && !in_it {
            self.folder = MATERIAL_FOLDER;
        }
        let given = self.document.assign(objects, Some(id));
        if given.is_err() {
            self.document.materials.pop();
        }
        given
    }

    /// What lets a node read another image.
    pub fn image_edit(&self, node: u32, image: u32) -> Edit {
        Edit::Set(node, "image".into(), Value::Number(image as f32))
    }

    fn edit_graph(&mut self, id: u32, edit: Edit) -> Result<Option<u32>, String> {
        let known = self.document.material(id);
        let known = known.ok_or_else(|| format!("There is no material {id}."))?;
        let draft = known.draft();
        let mut next = draft
            .ok_or("A Material Instance has no nodes. Open its parent.")?
            .clone();
        // A new node must not look like one that was deleted since the last Apply.
        if let Source::Nodes { graph, .. } = &known.source {
            next.reserved = graph.highest_id();
        }
        let mut selected = None;
        let mut made = None;
        // The person can give it a name right away.
        let rename = matches!(
            edit,
            Edit::MakeParameter(_)
                | Edit::NameReroute(_)
                | Edit::Add {
                    kind: Kind::Comment,
                    ..
                }
        );
        match edit {
            Edit::Add {
                kind,
                place,
                settings,
                wire,
            } => {
                let node = next.add(kind, place)?;
                for (setting, value) in settings {
                    next.set(node, &setting, value)?;
                }
                // Its function says which pins it has.
                self.document.link(&mut next);
                if let Some(pin) = wire {
                    let other = next.fitting(&pin, node);
                    next.join(&pin, &other.ok_or("Nothing of this node fits there.")?)?;
                }
                made = Some(node);
                selected = Some(vec![node]);
            }
            Edit::Remove(nodes) => {
                if nodes == [next.main().id] {
                    return Err("The Material node always stays.".into());
                }
                next.remove(&nodes);
            }
            Edit::Paste(part, moved) => selected = Some(next.paste(&part, moved)),
            Edit::Place(places) => next.place(&places),
            Edit::Set(node, setting, value) => {
                // An image also says how it is meant.
                let reading = (setting == "image")
                    .then(|| self.document.image(value.number() as u32))
                    .flatten()
                    .map(|image| image.reading());
                next.set(node, &setting, value)?;
                if let Some(reading) = reading {
                    next.set(node, "read_as", Value::Text(reading.into()))?;
                }
            }
            Edit::Connect(a, b) => next.join(&a, &b)?,
            Edit::Reconnect(from, to) => {
                let wire = next.wires.iter().find(|wire| from.has(wire)).cloned();
                let wire = wire.ok_or("There is no connection.")?;
                next.disconnect(wire.to, &wire.input);
                next.join(&Pin::output(wire.from, &wire.output), &to)?;
            }
            Edit::Disconnect(pin) => next.wires.retain(|wire| !pin.has(wire)),
            Edit::DisconnectNodes(nodes) => {
                let is_of = |id: &u32| nodes.contains(id);
                next.wires
                    .retain(|wire| !is_of(&wire.from) && !is_of(&wire.to));
            }
            Edit::MakeParameter(node) => {
                next.make_parameter(node)?;
                selected = Some(vec![node]);
            }
            Edit::Rename(node, name) => next.rename(node, &name)?,
            Edit::Note(node, note) => next.write_note(node, &note)?,
            Edit::Reroute(pin, at) => {
                let node = next.reroute(pin.node, &pin.id, at)?;
                made = Some(node);
                selected = Some(vec![node]);
            }
            Edit::NameReroute(node) => {
                next.name_reroute(node)?;
                selected = Some(vec![node]);
            }
            Edit::Expand(node) => selected = Some(next.expand(node)?),
            Edit::About(about) => next.about = about.trim().into(),
            Edit::Displace(displacement) => next.displacement = displacement.limited(),
            Edit::TwoSided(two_sided) => next.two_sided = two_sided,
            Edit::Blend(blend, clip) => {
                if !clip.is_finite() {
                    return Err("That number is too large.".into());
                }
                (next.blend, next.clip) = (blend, clip);
            }
            Edit::Inside(translucent, subsurface) => {
                if !translucent.is_finite() || !subsurface.is_finite() {
                    return Err("That number is too large.".into());
                }
                let subsurface = subsurface.clamp(0.0, crate::subsurface::FURTHEST);
                next.let_in(translucent.clamp(0.0, 1.0), subsurface);
            }
            Edit::Shade(shading) => next.shade(shading),
            Edit::Clean => {
                let unused = next.unused();
                next.remove(&unused);
                let nodes = if unused.len() == 1 { "node" } else { "nodes" };
                let text = format!("{} unused {nodes} removed", unused.len());
                if !self.materials.quiet {
                    self.materials.say(text, false);
                }
            }
        }
        self.document.link(&mut next);
        self.take_graph(id, next)?;
        if self.materials.shown == Some(id) {
            self.materials.check(&self.document);
            if let Some(nodes) = selected.filter(|_| !self.materials.quiet) {
                self.materials.nodes = nodes;
                self.materials.rename |= rename;
            }
        }
        Ok(made)
    }

    /// Gives a material other nodes, which wait to be applied if the scene would look different.
    fn take_graph(&mut self, id: u32, mut next: Graph) -> Result<(), String> {
        next.reserved = 0;
        let Source::Nodes { graph, draft } = &mut self.document.material_mut(id)?.source else {
            return Ok(());
        };
        // Nothing has to be applied if the scene looks the same. What the results of a function are
        // can't be seen in it.
        let is_function = graph.is_function() || next.is_function();
        // While nodes are dragged, this is much quicker than to compare how both look in every frame.
        if let Some(known) = draft
            && known.differs_only_in_layout(&next)
        {
            *known = next;
        } else if graph.differs_only_in_layout(&next) || !is_function && graph.looks_like(&next) {
            let renamed = next.renamed(graph);
            *graph = next;
            *draft = None;
            self.rename_everywhere(id, &renamed);
        } else {
            *draft = Some(next);
        }
        Ok(())
    }

    /// Lets instances keep the values of renamed parameters, also those of materials that use this
    /// one as a function.
    fn rename_everywhere(&mut self, id: u32, renamed: &[(String, String, bool)]) {
        if renamed.is_empty() {
            return;
        }
        let uses = |material: &&Arc<MaterialAsset>| {
            matches!(&material.source, Source::Nodes { graph, .. }
                if graph.linked.functions.contains_key(&id))
        };
        let users = self.document.materials.iter().filter(uses);
        let names = |material: &MaterialAsset| -> Vec<String> {
            let Source::Nodes { graph, .. } = &material.source else {
                return Vec::new();
            };
            let parameters = graph.parameters().into_iter();
            parameters.map(|node| node.title()).collect()
        };
        let users: Vec<(u32, Vec<String>)> = users
            .map(|material| (material.id, names(material)))
            .collect();
        self.document.rename_values(id, renamed);
        self.document.link_functions();
        for (user, before) in users {
            // It can have parameters of its own with the old name or the new one.
            let Some(known) = self.document.material(user) else {
                continue;
            };
            let names = names(known);
            let renamed: Vec<_> = renamed
                .iter()
                .filter(|(_, new, _)| {
                    let is_gone = renamed.iter().any(|(old, ..)| old == new);
                    is_gone || !before.contains(new)
                })
                .map(|(old, new, is_left)| {
                    (old.clone(), new.clone(), *is_left || names.contains(old))
                })
                .collect();
            self.document.rename_values(user, &renamed);
        }
    }

    fn apply(&mut self, id: u32) -> Result<(), String> {
        let material = self.document.material_mut(id)?;
        let Source::Nodes { graph, draft } = &mut material.source else {
            return Ok(());
        };
        let Some(next) = draft else { return Ok(()) };
        let problems = next.compile(None).problems;
        if let Some(problem) = problems.iter().find(|problem| problem.is_error) {
            return Err(format!("Not applied: {}", problem.text));
        }
        let renamed = next.renamed(graph);
        *graph = next.clone();
        *draft = None;
        self.rename_everywhere(id, &renamed);
        Ok(())
    }

    /// Applies the material that is seen, before the scene is saved.
    pub fn apply_before_saving(&mut self) {
        if let Some(id) = self.materials.shown
            && let Err(error) = self.apply(id)
        {
            self.materials.say(error, true);
        }
    }

    /// Answers the question about changes that were not applied.
    pub fn close_waiting(&mut self, apply: bool) {
        let Some(id) = self.materials.closing.take() else {
            return;
        };
        self.run_act(if apply {
            Act::Apply(id)
        } else {
            Act::Discard(id)
        });
        let known = self.document.material(id);
        if !known.is_some_and(|known| known.is_waiting()) {
            self.close_material(id);
        }
    }

    fn open_material(&mut self, id: u32) {
        if self.materials.quiet {
            return;
        }
        // From now on, the keys are for the nodes.
        self.editing = None;
        self.codes.shown = None;
        self.cues.shown = None;
        self.screens.shown = None;
        let tabs = &mut self.materials;
        if !tabs.open.contains(&id) {
            tabs.open.push(id);
        }
        if tabs.shown != Some(id) {
            tabs.shown = Some(id);
            tabs.nodes.clear();
            tabs.previewed = None;
            tabs.note = None;
            tabs.held = None;
            tabs.menu = None;
            tabs.searches[0].clear();
        }
        self.end_drag(false);
        self.timeline.select_nothing();
    }

    fn close_material(&mut self, id: u32) {
        let tabs = &mut self.materials;
        let place = tabs.open.iter().position(|open| *open == id);
        tabs.open.retain(|open| *open != id);
        tabs.views.remove(&id);
        if tabs.shown == Some(id) {
            tabs.shown = None;
            // The one that takes its place.
            let next = place.map(|place| place.min(tabs.open.len().saturating_sub(1)));
            if let Some(&next) = next.and_then(|next| tabs.open.get(next)) {
                self.open_material(next);
            }
        }
    }

    /// Shows something from the assets in the inspector.
    pub fn choose(&mut self, asset: Asset) {
        if self.materials.quiet {
            return;
        }
        self.run_now(Command::Select(None));
        // While nodes are seen, that only lets go of those.
        self.selected.clear();
        self.materials.asset = Some(asset);
        self.materials.reveal = Some(asset);
        match asset {
            // Its own folder shows it.
            _ if self.seen_asset_folder().as_deref() == self.document.asset_folder(asset)
                && self.seen_asset_folder().is_some() => {}
            Asset::Material(_) if self.folder != 0 => self.folder = MATERIAL_FOLDER,
            Asset::Image(_) if self.folder != 0 => self.folder = IMAGE_FOLDER,
            Asset::Code(_) if self.folder != 0 => self.folder = CODE_FOLDER,
            Asset::Sound(_) | Asset::Attenuation(_) if self.folder != 0 => {
                self.folder = SOUND_FOLDER;
            }
            Asset::Screen(_) if self.folder != 0 => self.folder = SCREEN_FOLDER,
            Asset::Reusable(_) if self.folder != 0 => self.folder = REUSABLE_FOLDER,
            Asset::File(id) if self.folder != 0 => {
                let kind = self.document.file(id).map(|file| file.kind);
                self.folder = match kind {
                    Some(FileKind::Hdri) => SKY_FOLDER,
                    _ => MODEL_FOLDER,
                };
            }
            _ => {}
        }
    }

    fn import_image(&mut self, path: &Path) -> Result<u32, String> {
        let path = absolute(path).map_err(|error| error.to_string())?;
        let before = self.library.image(&path).cloned();
        let image = self.library.load_image(&path)?;
        let is_same = before.is_some_and(|before| Arc::ptr_eq(&before, &image));
        // The file was changed, or is there again. The scene only has its name, which stays.
        if !is_same && self.document.images.iter().any(|known| known.file == path) {
            self.changed = true;
            self.materials.previews.forget();
        }
        let known = self.document.images.iter().find(|image| image.file == path);
        let id = match known {
            Some(known) => known.id,
            None => {
                let id = self.document.images.iter().map(|image| image.id).max();
                let id = id.unwrap_or(0) + 1;
                let taken = self.document.images.iter().map(|image| image.name.as_str());
                let name = free_name(&image_name(&path), &taken.collect::<Vec<_>>());
                self.say(Level::Info, format!("Imported {}", path.display()));
                let folder = self.seen_asset_folder();
                let image = ImageAsset {
                    id,
                    name,
                    file: path,
                    folder: folder.filter(|_| !self.materials.quiet),
                };
                self.document.images.push(Arc::new(image));
                id
            }
        };
        if !self.materials.quiet {
            self.choose(Asset::Image(id));
            if self.seen_asset_folder().is_none() {
                self.folder = IMAGE_FOLDER;
            }
        }
        Ok(id)
    }

    /// The object at a point in the window, if it can have a material.
    pub fn material_target(&self, point: Pos2) -> Option<usize> {
        let index = self.pick(point)?;
        let object = &self.document.objects[index];
        (object.shape.has_material()).then_some(index)
    }

    /// True while the nodes of a material are seen, and can be changed.
    pub fn is_in_graph(&self) -> bool {
        self.materials.shown.is_some() && self.play == Play::Stopped && self.example.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Object;

    /// Does something as the window does, with a frame after it.
    fn run(editor: &mut Editor, command: Command) {
        editor.run_now(command);
        for command in std::mem::take(&mut editor.commands) {
            editor.run_now(command);
        }
        editor.finish_frame(false);
    }

    fn act(editor: &mut Editor, act: Act) {
        run(editor, Command::Material(act));
    }

    fn set(node: u32, setting: &str, value: f32) -> Edit {
        Edit::Set(node, setting.into(), Value::Number(value))
    }

    /// An editor with a new material on the cube, whose id it gives.
    fn editor() -> (Editor, u32) {
        let mut editor = Editor::new(None, None);
        run(&mut editor, Command::New);
        act(&mut editor, Act::New(vec![1]));
        let id = editor.document.objects[1].material.unwrap();
        act(&mut editor, Act::Open(id));
        (editor, id)
    }

    #[test]
    fn what_is_known_about_a_graph_follows_its_changes() {
        let (mut editor, id) = editor();
        let first = editor.shown_facts().unwrap();
        assert!(Arc::ptr_eq(&first, &editor.shown_facts().unwrap()));
        assert!(!first.has_unused && first.parameters.is_empty());
        let edit = Edit::Add {
            kind: Kind::ScalarParameter,
            place: [-300.0, 0.0],
            settings: Vec::new(),
            wire: None,
        };
        act(&mut editor, Act::Edit(id, edit));
        assert!(editor.shown_facts().unwrap().has_unused);
        let node = editor.shown_graph().unwrap().1.highest_id();
        let wire = Edit::Connect(Pin::output(node, "out"), Pin::input(1, "roughness"));
        act(&mut editor, Act::Edit(id, wire));
        let facts = editor.shown_facts().unwrap();
        assert!(!facts.has_unused && facts.parameters[0].0 == node);
        run(&mut editor, Command::Undo);
        assert!(editor.shown_facts().unwrap().has_unused);
    }

    #[test]
    fn a_new_material_is_chosen_but_not_opened() {
        let (mut editor, _) = editor();
        act(&mut editor, Act::ShowScene);
        // Among the shapes, it would not be seen.
        editor.folder = 1;
        act(&mut editor, Act::New(Vec::new()));
        let id = editor.document.materials.last().unwrap().id;
        assert_eq!(editor.materials.asset, Some(Asset::Material(id)));
        assert!(editor.is_scene_seen() && !editor.materials.open.contains(&id));
        assert_eq!(editor.folder, MATERIAL_FOLDER);
        // It is seen in the assets, whatever was there, and also from the nodes of another.
        run(&mut editor, Command::Select(Some(0)));
        act(&mut editor, Act::Open(id));
        editor.below = Below::Console;
        editor.is_below_folded = true;
        editor.searches[1] = "cube".into();
        act(&mut editor, Act::New(Vec::new()));
        let second = editor.document.materials.last().unwrap().id;
        assert_eq!(editor.materials.shown, Some(id));
        assert_eq!(editor.materials.asset, Some(Asset::Material(second)));
        assert!(editor.below == Below::Assets && !editor.is_below_folded);
        assert!(editor.searches[1].is_empty());
        act(&mut editor, Act::Close(id));
        act(&mut editor, Act::ShowScene);
        // One for an object leaves that selected.
        run(&mut editor, Command::Select(Some(0)));
        act(&mut editor, Act::New(vec![0]));
        assert!(editor.is_scene_seen() && editor.materials.open.len() == 1);
        assert_eq!(editor.selected, [0]);
    }

    #[test]
    fn an_opened_material_can_be_undone() {
        let (mut editor, id) = editor();
        assert_eq!(editor.materials.shown, Some(id));
        assert!(!editor.is_scene_seen());
        run(&mut editor, Command::Undo);
        assert!(editor.document.materials.is_empty() && editor.materials.open.is_empty());
        assert!(editor.is_scene_seen() && editor.document.objects[1].material.is_none());
        run(&mut editor, Command::Redo);
        assert_eq!(editor.document.objects[1].material, Some(id));
    }

    #[test]
    fn the_scene_changes_with_apply() {
        let (mut editor, id) = editor();
        let seen = |editor: &Editor| match &editor.document.material(id).unwrap().source {
            Source::Nodes { graph, .. } => graph.main().get("metallic").number(),
            Source::Instance { .. } => unreachable!(),
        };
        let is_waiting = |editor: &Editor| editor.document.material(id).unwrap().is_waiting();
        // Something that looks the same needs no Apply.
        act(
            &mut editor,
            Act::Edit(id, Edit::Place(vec![(1, [9.0, 9.0])])),
        );
        assert!(!is_waiting(&editor));
        act(&mut editor, Act::Edit(id, set(1, "metallic", 1.0)));
        assert!(is_waiting(&editor) && seen(&editor) == 0.0);
        act(&mut editor, Act::Close(id));
        assert_eq!(editor.materials.closing, Some(id));
        editor.materials.closing = None;
        act(&mut editor, Act::Apply(id));
        assert!(!is_waiting(&editor) && seen(&editor) == 1.0);
        run(&mut editor, Command::Undo);
        assert!(is_waiting(&editor) && seen(&editor) == 0.0);
        act(&mut editor, Act::Discard(id));
        assert!(!is_waiting(&editor) && seen(&editor) == 0.0);
        act(&mut editor, Act::Edit(id, set(1, "metallic", 1.0)));
        act(&mut editor, Act::Close(id));
        editor.close_waiting(true);
        assert!(seen(&editor) == 1.0 && editor.materials.open.is_empty());
    }

    #[test]
    fn instances_keep_their_values_when_a_parameter_is_renamed() {
        let (mut editor, id) = editor();
        let add = Edit::Add {
            kind: Kind::ScalarParameter,
            place: [-300.0, 0.0],
            settings: vec![("name".into(), Value::Text("Wet".into()))],
            wire: Some(Pin::input(1, "roughness")),
        };
        act(&mut editor, Act::Edit(id, add));
        let first = editor.act_now(Act::Instance(id, vec![])).unwrap().unwrap();
        let second = editor.act_now(Act::Instance(first, vec![])).unwrap();
        let second = second.unwrap();
        let set = Act::SetValue(second, "Wet".into(), Some(Value::Number(0.25)));
        act(&mut editor, set);
        let graph = editor.document.material(id).unwrap().draft().unwrap();
        let node = graph.parameters()[0].id;
        act(
            &mut editor,
            Act::Edit(id, Edit::Rename(node, "Rain".into())),
        );
        act(&mut editor, Act::Apply(id));
        let instance = editor.document.material(second).unwrap();
        let (_, _, values) = instance.resolve(&editor.document.materials).unwrap();
        assert_eq!(values["Rain"], &Value::Number(0.25));
        assert_eq!(values.len(), 1);

        // Two that swap their names, which looks the same, and one that nothing uses.
        let names = |editor: &Editor| {
            let instance = editor.document.material(second).unwrap();
            let (_, _, values) = instance.resolve(&editor.document.materials).unwrap();
            let names = values.keys().map(|name| name.to_string());
            names.collect::<Vec<_>>()
        };
        let add = |name: &str, input: &str| Edit::Add {
            kind: Kind::ScalarParameter,
            place: [-300.0, 200.0],
            settings: vec![("name".into(), Value::Text(name.into()))],
            wire: Some(Pin::input(1, input)),
        };
        let other = editor.act_now(Act::Edit(id, add("Other", "metallic")));
        let other = other.unwrap().unwrap();
        act(&mut editor, Act::Apply(id));
        for (node, name) in [(node, "Third"), (other, "Rain"), (node, "Other")] {
            act(&mut editor, Act::Edit(id, Edit::Rename(node, name.into())));
        }
        act(&mut editor, Act::Apply(id));
        assert_eq!(names(&editor), ["Other"]);
        // One that takes the place of another isn't the same.
        act(&mut editor, Act::Edit(id, Edit::Remove(vec![other, node])));
        act(&mut editor, Act::Edit(id, add("New", "metallic")));
        act(&mut editor, Act::Apply(id));
        assert_eq!(names(&editor), ["Other"]);
    }

    #[test]
    fn keys_are_for_the_nodes_while_they_are_seen() {
        let (mut editor, id) = editor();
        let add = Edit::Add {
            kind: Kind::Constant,
            place: [-300.0, 0.0],
            settings: Vec::new(),
            wire: Some(Pin::input(1, "roughness")),
        };
        act(&mut editor, Act::Edit(id, add));
        let count = |editor: &Editor| {
            let nodes = editor.document.material(id).unwrap().draft().unwrap();
            (nodes.nodes.len(), editor.document.objects.len())
        };
        let objects = editor.document.objects.len();
        assert_eq!(editor.materials.nodes.len(), 1);
        run(&mut editor, Command::Duplicate);
        assert_eq!(count(&editor), (3, objects));
        run(&mut editor, Command::Delete);
        assert_eq!(count(&editor), (2, objects));
        run(&mut editor, Command::SelectAll);
        run(&mut editor, Command::Delete);
        assert_eq!(count(&editor), (1, objects));
        // The scene and its meshes can't be changed by accident.
        run(&mut editor, Command::Select(Some(1)));
        assert!(!editor.can_model());
    }

    #[test]
    fn opening_a_material_ends_editing_a_mesh() {
        let (mut editor, id) = editor();
        act(&mut editor, Act::ShowScene);
        run(&mut editor, Command::Select(Some(1)));
        run(
            &mut editor,
            Command::Mesh(crate::mesh_edit::MeshCommand::Toggle),
        );
        assert!(editor.editing.is_some());
        act(&mut editor, Act::Open(id));
        assert!(editor.editing.is_none());
    }

    #[test]
    fn only_what_nothing_uses_can_be_deleted() {
        let (mut editor, id) = editor();
        let instance = editor.act_now(Act::Instance(id, vec![0])).unwrap().unwrap();
        for (gone, reason) in [(id, "uses"), (instance, "uses")] {
            let error = editor.act_now(Act::Delete(gone)).unwrap_err();
            assert!(
                error.contains(reason) || error.contains("follows"),
                "{error}"
            );
        }
        editor.act_now(Act::Assign(vec![0, 1], None)).unwrap();
        let error = editor.act_now(Act::Delete(id)).unwrap_err();
        assert!(error.contains("follows"), "{error}");
        // A material can't follow itself, over any number of others.
        assert!(editor.act_now(Act::SetParent(instance, instance)).is_err());
        assert!(editor.act_now(Act::SetParent(id, instance)).is_err());
        let second = editor.act_now(Act::Instance(instance, vec![])).unwrap();
        let second = second.unwrap();
        assert!(editor.act_now(Act::SetParent(instance, second)).is_err());
        for gone in [second, instance, id] {
            editor.act_now(Act::Delete(gone)).unwrap();
        }
        assert!(editor.document.materials.is_empty());
    }

    #[test]
    fn lamps_and_cameras_get_no_material() {
        let (mut editor, id) = editor();
        editor.document.objects.push(Object::new(Shape::Camera));
        let objects = &editor.document.objects;
        let lamp = objects.iter().position(|o| o.shape == Shape::Lamp).unwrap();
        let without = [lamp, objects.len() - 1];
        for index in without {
            assert!(editor.act_now(Act::Assign(vec![index], Some(id))).is_err());
        }
        // With others, only those get it.
        editor
            .act_now(Act::Assign(vec![0, without[0], without[1]], Some(id)))
            .unwrap();
        assert_eq!(editor.document.objects[0].material, Some(id));
        for index in without {
            assert_eq!(editor.document.objects[index].material, None);
        }
    }

    #[test]
    fn names_say_what_a_file_is() {
        assert_eq!(
            image_name(Path::new("a/brick_wall-diff_1k.jpg")),
            "Brick Wall Diff 1k"
        );
        assert_eq!(plain_name("Brick Wall Diff 1k"), "Brick Wall");
        assert_eq!(plain_name("Color"), "Color");
        assert_eq!(free_name("Brick", &["Brick", "Brick 2"]), "Brick 3");
        assert_eq!(free_name("Brick 2", &["Brick 2"]), "Brick 3");
        assert!(is_image(Path::new("a.JPG")) && !is_image(Path::new("a.gltf")));
    }

    #[test]
    fn a_dropped_image_becomes_a_node_and_can_change() {
        let folder = std::env::temp_dir().join(format!("maximus-drop-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("bricks.png");
        let write = |size| {
            let picture = image::RgbaImage::from_pixel(size, size, image::Rgba([9, 9, 9, 255]));
            picture.save(&file).unwrap();
        };
        write(4);
        let (mut editor, id) = editor();
        act(&mut editor, Act::ImportFile(file.clone()));
        let graph = editor.document.material(id).unwrap().draft().unwrap();
        assert_eq!(graph.images().collect::<Vec<_>>(), [1]);
        editor.take_changed_scene();
        act(&mut editor, Act::ShowScene);
        editor.take_changed_scene();
        // The same file again, with something else in it.
        write(8);
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(9);
        let opened = std::fs::File::options().write(true).open(&file).unwrap();
        opened.set_modified(later).unwrap();
        act(&mut editor, Act::ImportFile(file.clone()));
        assert_eq!(editor.document.images.len(), 1);
        assert!(editor.take_changed_scene().is_some());
        // The same when it was missing at first.
        editor.library = crate::document::Library::new();
        act(&mut editor, Act::ImportFile(file.clone()));
        assert!(editor.take_changed_scene().is_some());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
