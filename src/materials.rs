//! The materials and images of a scene, which its objects share. Some belong to all scenes of the project: see shared.rs.

use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::{
    material_graph::{Graph, Value},
    scene::{Images, Material},
};

/// An image file that materials can use.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ImageAsset {
    /// Never 0, which stands for no image.
    pub id: u32,
    pub name: String,
    pub file: PathBuf,
    /// Which of `Document::asset_folders` it is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// What files are called that say how high a surface is.
const HEIGHTS: [&str; 5] = ["height", "heightmap", "disp", "displacement", "bump"];

impl ImageAsset {
    /// Its name and that of its file, to look for words in them.
    fn all_names(&self) -> String {
        let file = self.file.file_stem().unwrap_or_default().to_string_lossy();
        format!("{} {file}", self.name).to_lowercase()
    }

    /// Whether it says how high a surface is, going by its name.
    pub fn is_height(&self) -> bool {
        let name = self.all_names();
        let mut words = name.split(|letter: char| !letter.is_alphanumeric());
        words.any(|word| HEIGHTS.contains(&word))
    }

    /// How it is most likely meant, going by its name.
    pub fn reading(&self) -> &'static str {
        let name = self.all_names();
        let words = name.split(|letter: char| !letter.is_alphanumeric());
        let has = |known: &[&str]| words.clone().any(|word| known.contains(&word));
        if has(&HEIGHTS) {
            "Linear"
        } else if has(&["normal", "normals", "nor", "nrm", "norm"]) {
            "Normal"
        } else if has(&[
            "rough",
            "roughness",
            "metal",
            "metallic",
            "metalness",
            "ao",
            "arm",
            "orm",
            "mask",
            "opacity",
            "alpha",
            "gloss",
            "spec",
            "specular",
        ]) {
            "Linear"
        } else {
            "Color"
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct MaterialAsset {
    /// Never 0.
    pub id: u32,
    pub name: String,
    pub source: Source,
    /// Which of `Document::asset_folders` it is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Every scene of the project has it. Those that reusable objects need are shared anyway.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Nodes {
        /// What the scene shows.
        graph: Graph,
        /// Changes that were not applied yet.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft: Option<Graph>,
    },
    /// Looks like another material, but with other values for some of its parameters.
    Instance {
        parent: u32,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        values: BTreeMap<String, Value>,
    },
}

/// Finds what a document has under an id.
pub fn by_id(materials: &[Arc<MaterialAsset>], id: u32) -> Option<&Arc<MaterialAsset>> {
    materials.iter().find(|material| material.id == id)
}

impl MaterialAsset {
    /// The nodes as they are being edited. None for an instance.
    pub fn draft(&self) -> Option<&Graph> {
        match &self.source {
            Source::Nodes { graph, draft } => Some(draft.as_ref().unwrap_or(graph)),
            Source::Instance { .. } => None,
        }
    }

    /// The scene doesn't show all changes yet.
    pub fn is_waiting(&self) -> bool {
        matches!(&self.source, Source::Nodes { draft: Some(_), .. })
    }

    /// True if objects with it look the same, whatever changes wait to be applied.
    pub fn looks_like(&self, other: &Self) -> bool {
        self.id == other.id
            && match (&self.source, &other.source) {
                // Moving nodes must not make the scene again.
                (Source::Nodes { graph: a, .. }, Source::Nodes { graph: b, .. }) => {
                    a.differs_only_in_layout(b)
                }
                (a, b) => a == b,
            }
    }

    pub fn is_instance(&self) -> bool {
        matches!(self.source, Source::Instance { .. })
    }

    /// The material that has the nodes, and the values that differ from them.
    pub fn resolve<'a>(
        &'a self,
        all: &'a [Arc<Self>],
    ) -> Option<(&'a Self, &'a Graph, BTreeMap<&'a str, &'a Value>)> {
        let mut values = BTreeMap::new();
        let mut material = self;
        // Whoever has more parents than there are materials is in a loop.
        for _ in 0..=all.len() {
            match &material.source {
                Source::Nodes { graph, .. } => return Some((material, graph.real(), values)),
                Source::Instance {
                    parent,
                    values: own,
                } => {
                    for (name, value) in own {
                        // The closest one counts.
                        values.entry(name.as_str()).or_insert(value);
                    }
                    material = by_id(all, *parent)?;
                }
            }
        }
        None
    }
}

/// The materials with nodes that a scene uses, ready for the graphics card.
#[derive(Clone, Default)]
pub struct Graphs {
    /// The same code means that the same shaders fit.
    code: String,
    count: u32,
    /// The settings of all materials, one after the other.
    pub parameters: Vec<[f32; 4]>,
    /// Some look different as time passes.
    pub change: bool,
    /// Some have an emissive color.
    pub glow: bool,
    /// Some have what only few materials have: see `Compiled::traits`.
    pub traits: bool,
    /// Some are hair.
    pub hair: bool,
    /// Some are see-through.
    pub see_through: bool,
    /// Light gets into some materials, also into those without nodes.
    pub scatters: bool,
    /// Something can be pressed in: see tracks.rs.
    pub soft: bool,
    /// Surfaces can be wet or have snow on them: see weather.rs.
    pub weather: bool,
}

impl Graphs {
    /// Adds the code of a graph, and returns its number. None if it has an error.
    pub fn add_code(&mut self, compiled: &crate::material_graph::Compiled) -> Option<u32> {
        if compiled.code.is_empty() {
            return None;
        }
        self.count += 1;
        self.code += &compiled.code.replace('#', &self.count.to_string());
        self.change |= compiled.changes;
        self.glow |= compiled.glows;
        self.traits |= compiled.traits;
        self.hair |= compiled.hair;
        self.see_through |= compiled.see_through;
        Some(self.count)
    }

    /// Whether the material with this number looks the same at any time and from every side. How far
    /// away it is can still matter. Also true for 0, which has no nodes.
    pub fn is_same_from_everywhere(&self, number: u32) -> bool {
        let start = format!("fn graph_{number}");
        let own = (self.code.match_indices(&start)).filter(|(at, _)| {
            let after = self.code[at + start.len()..].chars().next();
            !after.is_some_and(|letter| letter.is_ascii_digit())
        });
        let depends = [
            "p.view",
            "p.time",
            "p.front",
            "p.behind",
            "frame.",
            "graph_screen(",
            "graph_depth(",
            "graph_view_on_image(",
            "graph_fuzzy(",
            "graph_moved(",
        ];
        own.map(|(at, _)| {
            let rest = &self.code[at + 3..];
            &rest[..rest.find("\nfn ").unwrap_or(rest.len())]
        })
        .all(|code| !depends.iter().any(|name| code.contains(name)))
    }

    /// What comes between common.wgsl and a shader that uses materials.
    pub fn shader_code(&self) -> String {
        let mut colors = String::new();
        let mut masks = String::new();
        for number in 1..=self.count {
            let call =
                |name: &str| format!("case {number}u: {{ return graph_{number}{name}(p, v); }}\n");
            colors += &call("");
            if self.code.contains(&format!("fn graph_{number}_mask(")) {
                masks += &call("_mask");
            }
        }
        format!(
            "const HAS_WEATHER = {};\nconst HAS_TRAITS = {};\nconst HAS_GLASS = {};\nconst HAS_HAIR = {};\n{}\n{}
            fn run_graph(number: u32, v: u32, p: GraphPlace) -> GraphResult {{
                switch number {{
                    {colors}
                    default: {{}}
                }}
                // Never happens, but shaders have to use everything that is bound to them.
                var out = graph_plain();
                out.color = parameters[v].xyz;
                return out;
            }}
            fn graph_mask(number: u32, v: u32, p: GraphPlace) -> f32 {{
                if textureNumLayers(values) == 0u {{
                    return 1.0;
                }}
                switch number {{
                    {masks}
                    default: {{ return 1.0; }}
                }}
            }}
            fn graph_is_solid(number: u32, v: u32, p: GraphPlace) -> bool {{
                return graph_mask(number, v, p) >= parameters[v].x;
            }}\n",
            self.weather,
            self.traits || self.see_through,
            self.see_through,
            self.hair,
            include_str!("shaders/graph.wgsl"),
            self.code,
        )
    }

    /// The same for following light. What no material needs is left out, because the processor may
    /// take too long to get a larger shader ready.
    pub fn path_code(&self) -> String {
        format!(
            "const HAS_SCATTER = {};\nconst HAS_TRACKS = {};\n{}",
            self.scatters,
            self.soft,
            self.shader_code()
        )
    }
}

/// Puts the materials of a document into the form that the renderer needs, each only once.
pub struct Maker<'a> {
    materials: &'a [Arc<MaterialAsset>],
    images: &'a dyn Fn(u32) -> Option<usize>,
    pub graphs: Graphs,
    /// The number of the code for each graph, by the id of its material.
    codes: BTreeMap<u32, Option<(u32, Arc<crate::material_graph::Compiled>)>>,
    made: BTreeMap<u32, Option<Material>>,
}

impl<'a> Maker<'a> {
    /// `images` says where an image is in the scene's list of images.
    pub fn new(
        materials: &'a [Arc<MaterialAsset>],
        images: &'a dyn Fn(u32) -> Option<usize>,
    ) -> Self {
        Self {
            materials,
            images,
            graphs: Graphs::default(),
            codes: BTreeMap::new(),
            made: BTreeMap::new(),
        }
    }

    /// None if there is no such material, or it has an error.
    pub fn material(&mut self, id: u32) -> Option<Material> {
        if let Some(known) = self.made.get(&id) {
            return *known;
        }
        let made = self.make(id);
        self.made.insert(id, made);
        made
    }

    fn make(&mut self, id: u32) -> Option<Material> {
        let asset = by_id(self.materials, id)?;
        let (root, graph, values) = asset.resolve(self.materials)?;
        let code = self.codes.entry(root.id).or_insert_with(|| {
            let compiled = Arc::new(graph.compile(None));
            Some((self.graphs.add_code(&compiled)?, compiled))
        });
        let (number, compiled) = code.clone()?;
        Some(self.fill(number, &compiled, graph, &values))
    }

    /// One graph that is in no document, as it looks at one of its nodes if there is a `shown`.
    pub fn graph(&mut self, graph: &Graph, shown: Option<u32>) -> Option<Material> {
        let compiled = graph.compile(shown);
        let graph = graph.real();
        let number = self.graphs.add_code(&compiled)?;
        Some(self.fill(number, &compiled, graph, &BTreeMap::new()))
    }

    fn fill(
        &mut self,
        number: u32,
        compiled: &crate::material_graph::Compiled,
        graph: &Graph,
        values: &BTreeMap<&str, &Value>,
    ) -> Material {
        let first = self.graphs.parameters.len() as u32;
        self.graphs.parameters.push([graph.clip, 0.0, 0.0, 0.0]);
        for slot in &compiled.slots {
            let node = graph.node(slot.node).expect("slots are of known nodes");
            let own = node.get(slot.setting);
            let changed = (node.kind.parameter() == Some(slot.setting))
                .then(|| values.get(node.title().as_str()).copied())
                .flatten();
            let value = changed.unwrap_or(&own);
            self.graphs.parameters.push(match &own {
                _ if slot.setting == "image" => {
                    let image = (self.images)(value.number() as u32);
                    [image.map_or(0.0, |image| image as f32 + 1.0), 0.0, 0.0, 0.0]
                }
                Value::Color(_) => {
                    let [r, g, b] = value.color();
                    [r, g, b, 0.0]
                }
                _ => [value.number(), 0.0, 0.0, 0.0],
            });
        }
        let (translucent, subsurface) = graph.inside();
        Material {
            graph: number,
            parameters: first,
            translucent,
            scatter: subsurface / 1000.0,
            see_through: compiled.see_through,
            two_sided: compiled.two_sided,
            images: Images {
                cutoff: if compiled.masked { 1.0 } else { 0.0 },
                ..Images::NONE
            },
            ..Material::plain([0.6; 3], 0.6)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material_graph::Kind;

    #[test]
    fn instances_share_the_code_of_their_parent() {
        let mut graph = Graph::default();
        let node = graph.add(Kind::ScalarParameter, [0.0; 2]).unwrap();
        graph
            .set(node, "name", Value::Text("Shine".into()))
            .unwrap();
        graph.connect(node, "out", 1, "roughness").unwrap();
        let asset = |id, source| {
            Arc::new(MaterialAsset {
                id,
                name: "Test".into(),
                source,
                folder: None,
                shared: false,
            })
        };
        let instance = |id, parent, shine: Option<f32>| {
            let values = shine.map(|shine| ("Shine".into(), Value::Number(shine)));
            let values = values.into_iter().collect();
            asset(id, Source::Instance { parent, values })
        };
        let all = [
            asset(1, Source::Nodes { graph, draft: None }),
            instance(2, 1, Some(0.1)),
            instance(3, 2, None),
            // Parents of each other.
            instance(4, 5, None),
            instance(5, 4, None),
        ];
        let mut maker = Maker::new(&all, &|_| None);
        let made: Vec<_> = (1..=3).map(|id| maker.material(id).unwrap()).collect();
        assert!(made.iter().all(|material| material.graph == 1));
        // After the clip value and the plain base color, metal and specular.
        let shine = made.iter().map(|material| {
            let own = &maker.graphs.parameters[material.parameters as usize..];
            own[4][0]
        });
        assert_eq!(shine.collect::<Vec<_>>(), [0.5, 0.1, 0.1]);
        assert!(maker.material(4).is_none() && maker.material(9).is_none());
    }

    #[test]
    fn images_are_read_as_their_name_says() {
        let reading = |file: &str| {
            let (name, file) = (String::new(), file.into());
            let folder = None;
            ImageAsset {
                id: 1,
                name,
                file,
                folder,
            }
            .reading()
        };
        assert_eq!(reading("a/brick_nor_gl_1k.png"), "Normal");
        assert_eq!(reading("a/brick_rough_1k.jpg"), "Linear");
        assert_eq!(reading("rough/brick_diff_1k.jpg"), "Color");
        assert_eq!(reading("a/enormous.jpg"), "Color");
    }
}
