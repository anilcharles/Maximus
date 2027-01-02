//! Materials made of connected nodes, and how they become shader code.
//!
//! Numbers, colors and images stay outside the code, so changing one doesn't need a new shader.
//! Nodes, their inputs and their outputs are named by id, for the editor and for tools alike.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write,
    sync::Arc,
};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::material_functions::{MOST_NODES, Signature, TYPES, most_pins};

/// What the graphics card can tell apart in one material without getting slow.
pub const MOST_IMAGES: usize = 16;
const MOST_VALUES: usize = 256;
/// How many nodes in a row can compare neighboring pixels.
const MOST_DEEP: u8 = 4;

/// A setting of a node.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Flag(bool),
    Number(f32),
    Color([f32; 3]),
    Text(String),
}

impl Value {
    pub fn number(&self) -> f32 {
        match self {
            Self::Number(number) => *number,
            Self::Color([x, ..]) => *x,
            Self::Flag(on) => f32::from(*on),
            Self::Text(_) => 0.0,
        }
    }

    pub fn color(&self) -> [f32; 3] {
        match self {
            Self::Color(color) => *color,
            other => [other.number(); 3],
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            _ => "",
        }
    }

    /// Whether it can take the place of another without breaking anything.
    fn fits(&self, usual: &Self) -> bool {
        let is_finite = match self {
            Self::Number(number) => number.is_finite(),
            Self::Color(color) => color.iter().all(|part| part.is_finite()),
            _ => true,
        };
        is_finite && std::mem::discriminant(self) == std::mem::discriminant(usual)
    }
}

/// The usual value of a setting, which can be written down in a constant.
#[derive(Clone, Copy, PartialEq)]
pub enum Usual {
    Flag(bool),
    Number(f32),
    Color([f32; 3]),
    Text(&'static str),
}

impl Usual {
    pub fn value(self) -> Value {
        match self {
            Self::Flag(on) => Value::Flag(on),
            Self::Number(number) => Value::Number(number),
            Self::Color(color) => Value::Color(color),
            Self::Text(text) => Value::Text(text.into()),
        }
    }
}

/// How many values something gives or takes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Width {
    /// As many as the others of the node.
    Same,
    /// As many as there are.
    Free,
    Exactly(u8),
}

#[derive(PartialEq)]
pub struct Input {
    pub id: &'static str,
    pub name: &'static str,
    width: Width,
    /// What it is without a connection, unless that is a setting of the node.
    pub free: Option<Free>,
}

impl Input {
    /// How many values it takes, if that is always the same.
    pub fn takes(&self) -> Option<u8> {
        match self.width {
            Width::Exactly(width) => Some(width),
            _ => None,
        }
    }
}

/// What the shader knows about each point.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Free {
    Uv,
    Position,
    Time,
    /// Straight out of the surface, as in an image of bumps.
    Flat,
    /// The same as a direction in the scene.
    Facing,
    Up,
    /// Where the object is.
    Middle,
    /// What a function has to say itself.
    Nothing,
}

#[derive(PartialEq)]
pub struct Output {
    pub id: &'static str,
    pub name: &'static str,
    width: Width,
    part: &'static str,
}

/// Something that can be changed on a node. If an input has the same id, it only counts while
/// nothing is connected there.
#[derive(PartialEq)]
pub struct Setting {
    pub id: &'static str,
    pub name: &'static str,
    pub usual: Usual,
}

/// What there is to know about a kind of node.
pub struct Info {
    pub kind: Kind,
    pub name: &'static str,
    pub group: &'static str,
    /// Held while clicking, it adds one.
    pub key: &'static str,
    /// Other words that it can be found by.
    pub words: &'static str,
    pub about: &'static str,
    pub inputs: &'static [Input],
    pub outputs: &'static [Output],
    pub settings: &'static [Setting],
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Kind {
    Material,
    TextureSample,
    WorldAlignedTexture,
    BumpOffset,
    Flipbook,
    TextureCrop,
    Constant,
    Constant2Vector,
    Constant3Vector,
    Constant4Vector,
    ScalarParameter,
    VectorParameter,
    TextureParameter,
    SwitchParameter,
    TextureCoordinate,
    Panner,
    Rotator,
    WorldPosition,
    VertexNormal,
    CameraVector,
    ReflectionVector,
    VertexTangent,
    TwoSidedSign,
    CameraPosition,
    CameraDirection,
    ObjectPosition,
    ObjectScale,
    ObjectOrientation,
    PerInstanceRandom,
    Transform,
    TransformPosition,
    ScreenPosition,
    ViewSize,
    PixelDepth,
    SceneDepth,
    SceneColor,
    DepthFade,
    Multiply,
    Add,
    Subtract,
    Divide,
    Lerp,
    OneMinus,
    ConstantBiasScale,
    Remap,
    CheapContrast,
    Power,
    SquareRoot,
    Exponential,
    Logarithm2,
    Logarithm10,
    Min,
    Max,
    Clamp,
    Saturate,
    Abs,
    Floor,
    Ceil,
    Round,
    Truncate,
    Sign,
    Frac,
    Modulo,
    Sine,
    Cosine,
    Tangent,
    Arcsine,
    Arccosine,
    Arctangent,
    Arctangent2,
    If,
    Step,
    AntialiasedMask,
    Ddx,
    Ddy,
    SmoothStep,
    HeightBlend,
    Desaturation,
    HueShift,
    Blend,
    ThreeColorBlend,
    BlackBody,
    FuzzyShading,
    ComponentMask,
    Append,
    SplitComponents,
    Normalize,
    DotProduct,
    CrossProduct,
    Distance,
    Length,
    RotateAboutAxis,
    BlendNormals,
    NormalStrength,
    BlendAngleCorrectedNormals,
    DeriveNormalZ,
    NormalFromHeight,
    Noise,
    VectorNoise,
    Voronoi,
    Checkerboard,
    Gradient,
    SphereMask,
    Fresnel,
    Slope,
    WorldAlignedBlend,
    Time,
    Reroute,
    Comment,
    MaterialFunction,
    FunctionInput,
    FunctionOutput,
    NamedReroute,
    NamedRerouteUsage,
}

/// In the order of the palette.
pub const GROUPS: [&str; 10] = [
    "Texture",
    "Constants",
    "Parameters",
    "Coordinates",
    "Math",
    "Color",
    "Vectors",
    "Patterns",
    "Functions",
    "Notes",
];

const fn takes(id: &'static str, name: &'static str, width: Width) -> Input {
    Input {
        id,
        name,
        width,
        free: None,
    }
}

const fn knows(id: &'static str, name: &'static str, width: u8, free: Free) -> Input {
    Input {
        id,
        name,
        width: Width::Exactly(width),
        free: Some(free),
    }
}

/// An input of a function, whose name and width the function says.
const fn gets(id: &'static str) -> Input {
    Input {
        id,
        name: "Preview",
        width: Width::Free,
        free: Some(Free::Nothing),
    }
}

const fn gives(id: &'static str, name: &'static str, width: Width, part: &'static str) -> Output {
    Output {
        id,
        name,
        width,
        part,
    }
}

const fn setting(id: &'static str, name: &'static str, usual: Usual) -> Setting {
    Setting { id, name, usual }
}

const ONE: Width = Width::Exactly(1);
const TWO: Width = Width::Exactly(2);
const THREE: Width = Width::Exactly(3);
const SAME: Width = Width::Same;

const ANY: &[Output] = &[gives("out", "", SAME, "")];
const NUMBER: &[Output] = &[gives("out", "", ONE, "")];

pub const KINDS: [Info; 114] = [
    Info {
        kind: Kind::Material,
        name: "Material",
        group: "",
        key: "",
        words: "",
        about: "What the surface looks like. Everything that should be seen has to reach this node.",
        inputs: &[
            takes("base_color", "Base Color", THREE),
            takes("metallic", "Metallic", ONE),
            takes("specular", "Specular", ONE),
            takes("roughness", "Roughness", ONE),
            takes("anisotropy", "Anisotropy", ONE),
            takes("emissive_color", "Emissive Color", THREE),
            takes("opacity_mask", "Opacity Mask", ONE),
            takes("opacity", "Opacity", ONE),
            takes("refraction", "Refraction", ONE),
            takes("transmittance", "Transmittance", THREE),
            knows("normal", "Normal", 3, Free::Flat),
            takes("ambient_occlusion", "Ambient Occlusion", ONE),
            takes("subsurface_color", "Subsurface Color", THREE),
            takes("subsurface", "Subsurface", ONE),
            takes("clear_coat", "Clear Coat", ONE),
            takes("clear_coat_roughness", "Coat Roughness", ONE),
            takes("fuzz_color", "Fuzz Color", THREE),
            takes("cloth", "Cloth", ONE),
            takes("scatter", "Scatter", ONE),
            takes("backlit", "Backlit", ONE),
            // Without a connection, the surface stays where it is.
            takes("displacement", "Displacement", ONE),
        ],
        outputs: &[],
        settings: &[
            setting("base_color", "Base Color", Usual::Color([0.32; 3])),
            setting("metallic", "Metallic", Usual::Number(0.0)),
            setting("specular", "Specular", Usual::Number(0.5)),
            setting("roughness", "Roughness", Usual::Number(0.5)),
            setting("anisotropy", "Anisotropy", Usual::Number(0.0)),
            setting("emissive_color", "Emissive Color", Usual::Color([0.0; 3])),
            setting("opacity_mask", "Opacity Mask", Usual::Number(1.0)),
            setting("opacity", "Opacity", Usual::Number(0.3)),
            setting("refraction", "Refraction", Usual::Number(1.0)),
            setting("transmittance", "Transmittance", Usual::Color([1.0; 3])),
            setting("ambient_occlusion", "Ambient Occlusion", Usual::Number(1.0)),
            setting(
                "subsurface_color",
                "Subsurface Color",
                Usual::Color([1.0; 3]),
            ),
            setting("subsurface", "Subsurface", Usual::Number(1.0)),
            setting("clear_coat", "Clear Coat", Usual::Number(1.0)),
            setting("clear_coat_roughness", "Coat Roughness", Usual::Number(0.1)),
            setting("fuzz_color", "Fuzz Color", Usual::Color([0.5; 3])),
            setting("cloth", "Cloth", Usual::Number(1.0)),
            setting("scatter", "Scatter", Usual::Number(0.5)),
            setting("backlit", "Backlit", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::TextureSample,
        name: "Texture Sample",
        group: "Texture",
        key: "T",
        words: "image picture",
        about: "Reads an image. Its color is at the heading, and R, G, B and A are its single channels.",
        inputs: &[knows("uvs", "UVs", 2, Free::Uv)],
        outputs: &[
            gives("rgb", "RGB", THREE, "xyz"),
            gives("r", "R", ONE, "x"),
            gives("g", "G", ONE, "y"),
            gives("b", "B", ONE, "z"),
            gives("a", "A", ONE, "w"),
        ],
        settings: &[
            // The id of an image of the scene. 0 is none.
            setting("image", "Image", Usual::Number(0.0)),
            setting("read_as", "Read as", Usual::Text("Color")),
        ],
    },
    Info {
        kind: Kind::WorldAlignedTexture,
        name: "World Aligned Texture",
        group: "Texture",
        key: "W",
        words: "triplanar landscape terrain image picture",
        about: "Lays an image over the scene from the top and the sides, so that it is stretched \
                nowhere. For terrain and rocks. Vary hides that it repeats. Grows from is how many \
                meters away it starts to get larger, so that it doesn't repeat often on a mountain. \
                With 0 it never does.",
        inputs: &[knows("position", "Position", 3, Free::Position)],
        outputs: &[
            gives("rgb", "RGB", THREE, "xyz"),
            gives("r", "R", ONE, "x"),
            gives("g", "G", ONE, "y"),
            gives("b", "B", ONE, "z"),
            gives("a", "A", ONE, "w"),
        ],
        settings: &[
            // As in Texture Sample.
            setting("image", "Image", Usual::Number(0.0)),
            setting("read_as", "Read as", Usual::Text("Color")),
            setting("size", "Size in meters", Usual::Number(2.0)),
            setting("vary", "Vary", Usual::Flag(true)),
            setting("grows_from", "Grows from (m)", Usual::Number(0.0)),
        ],
    },
    Info {
        kind: Kind::BumpOffset,
        name: "Bump Offset",
        group: "Texture",
        key: "B",
        words: "parallax height depth",
        about: "Moves an image by how high it is, which makes it look deep. Connect it to the UVs of the other images.",
        inputs: &[
            knows("uvs", "UVs", 2, Free::Uv),
            takes("height", "Height", ONE),
        ],
        outputs: &[gives("out", "", TWO, "")],
        settings: &[
            setting("height", "Height", Usual::Number(0.5)),
            setting("height_ratio", "Height Ratio", Usual::Number(0.05)),
            setting("reference_plane", "Reference Plane", Usual::Number(0.5)),
        ],
    },
    Info {
        kind: Kind::Flipbook,
        name: "Flipbook",
        group: "Texture",
        key: "",
        words: "animation frames sprite sheet atlas subuv",
        about: "Plays the pictures of a sheet, one after the other. Phase 1 is once through all of them.",
        inputs: &[
            knows("uvs", "UVs", 2, Free::Uv),
            knows("phase", "Phase", 1, Free::Time),
        ],
        outputs: &[gives("out", "", TWO, "")],
        settings: &[
            setting("columns", "Columns", Usual::Number(4.0)),
            setting("rows", "Rows", Usual::Number(4.0)),
        ],
    },
    Info {
        kind: Kind::TextureCrop,
        name: "Texture Cropping",
        group: "Texture",
        key: "",
        words: "part cut atlas trim",
        about: "Uses only a part of an image. The edges are from 0 to 1.",
        inputs: &[knows("uvs", "UVs", 2, Free::Uv)],
        outputs: &[gives("out", "", TWO, "")],
        settings: &[
            setting("left", "Left", Usual::Number(0.0)),
            setting("top", "Top", Usual::Number(0.0)),
            setting("right", "Right", Usual::Number(0.5)),
            setting("bottom", "Bottom", Usual::Number(0.5)),
        ],
    },
    Info {
        kind: Kind::Constant,
        name: "Constant",
        group: "Constants",
        key: "1",
        words: "number value float",
        about: "One number that stays the same.",
        inputs: &[],
        outputs: NUMBER,
        settings: &[setting("value", "Value", Usual::Number(0.5))],
    },
    Info {
        kind: Kind::Constant2Vector,
        name: "Constant2Vector",
        group: "Constants",
        key: "2",
        words: "pair xy uv",
        about: "Two numbers that stay the same, for example a tiling.",
        inputs: &[],
        outputs: &[gives("out", "", TWO, "")],
        settings: &[
            setting("x", "X", Usual::Number(1.0)),
            setting("y", "Y", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::Constant3Vector,
        name: "Color",
        group: "Constants",
        key: "3",
        words: "constant3vector colour rgb red green blue vector",
        about: "One color that stays the same. Pick it, or set its red, green and blue.",
        inputs: &[],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[setting("value", "Color", Usual::Color([0.5; 3]))],
    },
    Info {
        kind: Kind::Constant4Vector,
        name: "Constant4Vector",
        group: "Constants",
        key: "4",
        words: "rgba color alpha four vector",
        about: "A color and a fourth number that stay the same.",
        inputs: &[],
        outputs: &[gives("out", "", Width::Exactly(4), "")],
        settings: &[
            setting("value", "Color", Usual::Color([0.5; 3])),
            setting("alpha", "Alpha", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::ScalarParameter,
        name: "Scalar Parameter",
        group: "Parameters",
        key: "S",
        words: "number value",
        about: "A number with a name. Material Instances can change it.",
        inputs: &[],
        outputs: NUMBER,
        settings: &[
            setting("name", "Name", Usual::Text("Value")),
            setting("value", "Default", Usual::Number(0.5)),
            setting("least", "Minimum", Usual::Number(0.0)),
            setting("most", "Maximum", Usual::Number(1.0)),
            setting("group", "Group", Usual::Text("")),
            // Those with a lower one come first in their group.
            setting("priority", "Sort Priority", Usual::Number(0.0)),
        ],
    },
    Info {
        kind: Kind::VectorParameter,
        name: "Vector Parameter",
        group: "Parameters",
        key: "V",
        words: "color colour",
        about: "A color with a name. Material Instances can change it.",
        inputs: &[],
        outputs: &[gives("out", "RGB", THREE, "")],
        settings: &[
            setting("name", "Name", Usual::Text("Color")),
            setting("value", "Default", Usual::Color([0.5; 3])),
            setting("group", "Group", Usual::Text("")),
            // Those with a lower one come first in their group.
            setting("priority", "Sort Priority", Usual::Number(0.0)),
        ],
    },
    Info {
        kind: Kind::TextureParameter,
        name: "Texture Parameter",
        group: "Parameters",
        key: "",
        words: "image picture texture sample",
        about: "An image with a name. Material Instances can choose another one.",
        inputs: &[knows("uvs", "UVs", 2, Free::Uv)],
        outputs: &[
            gives("rgb", "RGB", THREE, "xyz"),
            gives("r", "R", ONE, "x"),
            gives("g", "G", ONE, "y"),
            gives("b", "B", ONE, "z"),
            gives("a", "A", ONE, "w"),
        ],
        settings: &[
            setting("name", "Name", Usual::Text("Texture")),
            setting("image", "Default", Usual::Number(0.0)),
            setting("read_as", "Read as", Usual::Text("Color")),
            setting("group", "Group", Usual::Text("")),
            // Those with a lower one come first in their group.
            setting("priority", "Sort Priority", Usual::Number(0.0)),
        ],
    },
    Info {
        kind: Kind::SwitchParameter,
        name: "Switch Parameter",
        group: "Parameters",
        key: "",
        words: "static bool true false choose",
        about: "Gives On or Off. Material Instances can flip it.",
        inputs: &[takes("on", "On", SAME), takes("off", "Off", SAME)],
        outputs: ANY,
        settings: &[
            setting("name", "Name", Usual::Text("Switch")),
            setting("value", "Default", Usual::Flag(true)),
            setting("on", "On", Usual::Number(1.0)),
            setting("off", "Off", Usual::Number(0.0)),
            setting("group", "Group", Usual::Text("")),
            // Those with a lower one come first in their group.
            setting("priority", "Sort Priority", Usual::Number(0.0)),
        ],
    },
    Info {
        kind: Kind::TextureCoordinate,
        name: "Texture Coordinate",
        group: "Coordinates",
        key: "U",
        words: "uv texcoord tiling",
        about: "Where on an image each point lies. Tiling repeats the image.",
        inputs: &[],
        outputs: &[gives("out", "", TWO, "")],
        settings: &[
            setting("u_tiling", "U Tiling", Usual::Number(1.0)),
            setting("v_tiling", "V Tiling", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::Panner,
        name: "Panner",
        group: "Coordinates",
        key: "P",
        words: "move scroll",
        about: "Moves an image over the surface.",
        inputs: &[
            knows("coordinate", "Coordinate", 2, Free::Uv),
            knows("time", "Time", 1, Free::Time),
        ],
        outputs: &[gives("out", "", TWO, "")],
        settings: &[
            setting("speed_x", "Speed X", Usual::Number(0.1)),
            setting("speed_y", "Speed Y", Usual::Number(0.0)),
        ],
    },
    Info {
        kind: Kind::Rotator,
        name: "Rotator",
        group: "Coordinates",
        key: "",
        words: "turn spin angle rotate",
        about: "Turns an image around a point. Connect Time to Degrees to let it spin.",
        inputs: &[
            knows("coordinate", "Coordinate", 2, Free::Uv),
            takes("degrees", "Degrees", ONE),
        ],
        outputs: &[gives("out", "", TWO, "")],
        settings: &[
            setting("degrees", "Degrees", Usual::Number(45.0)),
            setting("center_x", "Center X", Usual::Number(0.5)),
            setting("center_y", "Center Y", Usual::Number(0.5)),
        ],
    },
    Info {
        kind: Kind::WorldPosition,
        name: "World Position",
        group: "Coordinates",
        key: "",
        words: "absolute height altitude place",
        about: "Where each point is in the scene, in meters. Y is how high it is.",
        inputs: &[],
        outputs: &[
            gives("xyz", "XYZ", THREE, "xyz"),
            gives("x", "X", ONE, "x"),
            gives("y", "Y", ONE, "y"),
            gives("z", "Z", ONE, "z"),
        ],
        settings: &[],
    },
    Info {
        kind: Kind::VertexNormal,
        name: "Vertex Normal",
        group: "Coordinates",
        key: "",
        words: "direction facing vertexnormalws",
        about: "Which way the surface faces in the scene, without small bumps.",
        inputs: &[],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[],
    },
    Info {
        kind: Kind::CameraVector,
        name: "Camera Vector",
        group: "Coordinates",
        key: "",
        words: "view direction eye",
        about: "The direction from the surface to the camera.",
        inputs: &[],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[],
    },
    Info {
        kind: Kind::ReflectionVector,
        name: "Reflection Vector",
        group: "Coordinates",
        key: "R",
        words: "mirror direction reflectionvectorws",
        about: "The direction in which the surface mirrors the camera's view, in the scene.",
        inputs: &[knows("normal", "Normal", 3, Free::Facing)],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[],
    },
    Info {
        kind: Kind::VertexTangent,
        name: "Vertex Tangent",
        group: "Coordinates",
        key: "",
        words: "direction right vertextangentws",
        about: "The direction in which an image goes to the right on the surface, in the scene.",
        inputs: &[],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[],
    },
    Info {
        kind: Kind::TwoSidedSign,
        name: "Two Sided Sign",
        group: "Coordinates",
        key: "",
        words: "back front face",
        about: "1 on the front of the surface and -1 on its back. For materials that are Two Sided.",
        inputs: &[],
        outputs: NUMBER,
        settings: &[],
    },
    Info {
        kind: Kind::CameraPosition,
        name: "Camera Position",
        group: "Coordinates",
        key: "",
        words: "eye view place camerapositionws",
        about: "Where the camera is in the scene, in meters.",
        inputs: &[],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[],
    },
    Info {
        kind: Kind::CameraDirection,
        name: "Camera Direction",
        group: "Coordinates",
        key: "",
        words: "view forward cameradirectionvector",
        about: "Which way the camera looks.",
        inputs: &[],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[],
    },
    Info {
        kind: Kind::ObjectPosition,
        name: "Object Position",
        group: "Coordinates",
        key: "",
        words: "pivot center actor",
        about: "Where the object is in the scene, in meters. The same for all of its points.",
        inputs: &[],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[],
    },
    Info {
        kind: Kind::ObjectScale,
        name: "Object Scale",
        group: "Coordinates",
        key: "",
        words: "size actor",
        about: "How much the object is scaled along each of its axes.",
        inputs: &[],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[],
    },
    Info {
        kind: Kind::ObjectOrientation,
        name: "Object Orientation",
        group: "Coordinates",
        key: "",
        words: "up direction turn actor",
        about: "Which way the top of the object points in the scene.",
        inputs: &[],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[],
    },
    Info {
        kind: Kind::PerInstanceRandom,
        name: "Per Instance Random",
        group: "Coordinates",
        key: "",
        words: "perinstancerandom seed variation vary",
        about: "A random number from 0 to 1 for each object, so that copies don't all look the same.",
        inputs: &[],
        outputs: NUMBER,
        settings: &[],
    },
    Info {
        kind: Kind::Transform,
        name: "Transform Vector",
        group: "Coordinates",
        key: "",
        words: "space local world tangent convert direction",
        about: "Turns a direction from one space into another. Tangent is that of the surface, as in an image of bumps.",
        inputs: &[knows("vector", "Vector", 3, Free::Flat)],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[
            setting("from", "From", Usual::Text("Tangent")),
            setting("to", "To", Usual::Text("World")),
        ],
    },
    Info {
        kind: Kind::TransformPosition,
        name: "Transform Position",
        group: "Coordinates",
        key: "",
        words: "space local world convert place",
        about: "Says where a place is in another space. In Object, it moves with the object.",
        inputs: &[knows("position", "Position", 3, Free::Position)],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[
            setting("from", "From", Usual::Text("World")),
            setting("to", "To", Usual::Text("Object")),
        ],
    },
    Info {
        kind: Kind::ScreenPosition,
        name: "Screen Position",
        group: "Coordinates",
        key: "",
        words: "viewport uv pixel",
        about: "Where each point is in the picture: from 0 to 1, to the right and down.",
        inputs: &[],
        outputs: &[gives("out", "", TWO, "")],
        settings: &[],
    },
    Info {
        kind: Kind::ViewSize,
        name: "View Size",
        group: "Coordinates",
        key: "",
        words: "resolution viewport pixels",
        about: "How many pixels the picture is wide and high.",
        inputs: &[],
        outputs: &[gives("out", "", TWO, "")],
        settings: &[],
    },
    Info {
        kind: Kind::PixelDepth,
        name: "Pixel Depth",
        group: "Coordinates",
        key: "",
        words: "distance camera far",
        about: "How far the surface is from the camera, in meters, straight ahead.",
        inputs: &[],
        outputs: NUMBER,
        settings: &[],
    },
    Info {
        kind: Kind::SceneDepth,
        name: "Scene Depth",
        group: "Coordinates",
        key: "",
        words: "distance behind far",
        about: "How far what is behind a see-through surface is from the camera, in meters.",
        inputs: &[],
        outputs: NUMBER,
        settings: &[],
    },
    Info {
        kind: Kind::SceneColor,
        name: "Scene Color",
        group: "Coordinates",
        key: "",
        words: "behind background picture",
        about: "The color of what is behind a see-through surface.",
        inputs: &[],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[],
    },
    Info {
        kind: Kind::DepthFade,
        name: "Depth Fade",
        group: "Coordinates",
        key: "",
        words: "soft intersection edge fog opacity",
        about: "Lets a see-through surface fade where it is close to what is behind it. Connect it to Opacity.",
        inputs: &[
            takes("opacity", "Opacity", ONE),
            takes("fade_distance", "Fade Distance", ONE),
        ],
        outputs: NUMBER,
        settings: &[
            setting("opacity", "Opacity", Usual::Number(1.0)),
            setting("fade_distance", "Fade Distance", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::Multiply,
        name: "Multiply",
        group: "Math",
        key: "M",
        words: "times *",
        about: "A times B.",
        inputs: &[takes("a", "A", SAME), takes("b", "B", SAME)],
        outputs: ANY,
        settings: &[
            setting("a", "A", Usual::Number(0.0)),
            setting("b", "B", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::Add,
        name: "Add",
        group: "Math",
        key: "A",
        words: "plus +",
        about: "A plus B.",
        inputs: &[takes("a", "A", SAME), takes("b", "B", SAME)],
        outputs: ANY,
        settings: &[
            setting("a", "A", Usual::Number(0.0)),
            setting("b", "B", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::Subtract,
        name: "Subtract",
        group: "Math",
        key: "",
        words: "minus -",
        about: "A minus B.",
        inputs: &[takes("a", "A", SAME), takes("b", "B", SAME)],
        outputs: ANY,
        settings: &[
            setting("a", "A", Usual::Number(1.0)),
            setting("b", "B", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::Divide,
        name: "Divide",
        group: "Math",
        key: "D",
        words: "over /",
        about: "A divided by B.",
        inputs: &[takes("a", "A", SAME), takes("b", "B", SAME)],
        outputs: ANY,
        settings: &[
            setting("a", "A", Usual::Number(1.0)),
            setting("b", "B", Usual::Number(2.0)),
        ],
    },
    Info {
        kind: Kind::Lerp,
        name: "Lerp",
        group: "Math",
        key: "L",
        words: "linear interpolate mix blend",
        about: "Mixes A and B. Alpha 0 gives A, 1 gives B.",
        inputs: &[
            takes("a", "A", SAME),
            takes("b", "B", SAME),
            takes("alpha", "Alpha", SAME),
        ],
        outputs: ANY,
        settings: &[
            setting("a", "A", Usual::Number(0.0)),
            setting("b", "B", Usual::Number(1.0)),
            setting("alpha", "Alpha", Usual::Number(0.5)),
        ],
    },
    Info {
        kind: Kind::OneMinus,
        name: "One Minus",
        group: "Math",
        key: "O",
        words: "invert 1-x",
        about: "1 minus the input. Turns black into white.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::ConstantBiasScale,
        name: "Constant Bias Scale",
        group: "Math",
        key: "",
        words: "bias scale -1 0",
        about: "Adds Bias, then multiplies by Scale. As it is, it turns -1 to 1 into 0 to 1.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[
            setting("bias", "Bias", Usual::Number(1.0)),
            setting("times", "Scale", Usual::Number(0.5)),
        ],
    },
    Info {
        kind: Kind::Remap,
        name: "Remap Value Range",
        group: "Math",
        key: "",
        words: "remapvaluerange levels inverse lerp map",
        about: "Turns the range from Input Low to Input High into that from Target Low to Target High.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[
            setting("input_low", "Input Low", Usual::Number(0.0)),
            setting("input_high", "Input High", Usual::Number(1.0)),
            setting("target_low", "Target Low", Usual::Number(0.0)),
            setting("target_high", "Target High", Usual::Number(1.0)),
            setting("clamped", "Clamp", Usual::Flag(true)),
        ],
    },
    Info {
        kind: Kind::CheapContrast,
        name: "Cheap Contrast",
        group: "Math",
        key: "",
        words: "levels sharpen",
        about: "Makes dark darker and bright brighter, and keeps both between 0 and 1.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[setting("contrast", "Contrast", Usual::Number(0.5))],
    },
    Info {
        kind: Kind::Power,
        name: "Power",
        group: "Math",
        key: "E",
        words: "contrast exponent",
        about: "Base to the power of Exp. More Exp gives more contrast.",
        inputs: &[takes("base", "Base", SAME), takes("exp", "Exp", SAME)],
        outputs: ANY,
        settings: &[setting("exp", "Exp", Usual::Number(2.0))],
    },
    Info {
        kind: Kind::SquareRoot,
        name: "Square Root",
        group: "Math",
        key: "",
        words: "sqrt",
        about: "The square root of the input. Below 0 it gives 0.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Exponential,
        name: "Exponential",
        group: "Math",
        key: "",
        words: "exp e",
        about: "e to the power of the input.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Logarithm2,
        name: "Logarithm 2",
        group: "Math",
        key: "",
        words: "log2 octaves",
        about: "How often 2 has to be multiplied to get the input.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Logarithm10,
        name: "Logarithm 10",
        group: "Math",
        key: "",
        words: "log10",
        about: "How often 10 has to be multiplied to get the input.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Min,
        name: "Min",
        group: "Math",
        key: "",
        words: "smaller least darken",
        about: "The smaller of A and B.",
        inputs: &[takes("a", "A", SAME), takes("b", "B", SAME)],
        outputs: ANY,
        settings: &[
            setting("a", "A", Usual::Number(0.0)),
            setting("b", "B", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::Max,
        name: "Max",
        group: "Math",
        key: "",
        words: "larger most lighten",
        about: "The larger of A and B.",
        inputs: &[takes("a", "A", SAME), takes("b", "B", SAME)],
        outputs: ANY,
        settings: &[
            setting("a", "A", Usual::Number(0.0)),
            setting("b", "B", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::Clamp,
        name: "Clamp",
        group: "Math",
        key: "",
        words: "limit saturate",
        about: "Keeps the input between Min and Max.",
        inputs: &[
            takes("input", "Input", SAME),
            takes("min", "Min", SAME),
            takes("max", "Max", SAME),
        ],
        outputs: ANY,
        settings: &[
            setting("min", "Min", Usual::Number(0.0)),
            setting("max", "Max", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::Saturate,
        name: "Saturate",
        group: "Math",
        key: "",
        words: "clamp limit 0-1",
        about: "Keeps the input between 0 and 1.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Abs,
        name: "Abs",
        group: "Math",
        key: "",
        words: "absolute positive",
        about: "The input without its sign.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Floor,
        name: "Floor",
        group: "Math",
        key: "",
        words: "round down steps",
        about: "Rounds down to a whole number.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Ceil,
        name: "Ceil",
        group: "Math",
        key: "",
        words: "round up steps",
        about: "Rounds up to a whole number.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Round,
        name: "Round",
        group: "Math",
        key: "",
        words: "nearest whole steps",
        about: "The nearest whole number.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Truncate,
        name: "Truncate",
        group: "Math",
        key: "",
        words: "trunc integer whole",
        about: "Leaves out what is behind the point.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Sign,
        name: "Sign",
        group: "Math",
        key: "",
        words: "negative positive",
        about: "1 above 0, -1 below 0, and 0 at 0.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Frac,
        name: "Frac",
        group: "Math",
        key: "",
        words: "fraction repeat rest",
        about: "What is behind the decimal point. Repeats from 0 to 1.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Modulo,
        name: "Modulo",
        group: "Math",
        key: "",
        words: "fmod remainder repeat",
        about: "What is left of A after dividing it by B.",
        inputs: &[takes("a", "A", SAME), takes("b", "B", SAME)],
        outputs: ANY,
        settings: &[
            setting("a", "A", Usual::Number(0.0)),
            setting("b", "B", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::Sine,
        name: "Sine",
        group: "Math",
        key: "",
        words: "sin wave repeat",
        about: "A wave between -1 and 1 that repeats every Period.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[setting("period", "Period", Usual::Number(1.0))],
    },
    Info {
        kind: Kind::Cosine,
        name: "Cosine",
        group: "Math",
        key: "",
        words: "cos wave repeat",
        about: "A wave between -1 and 1 that repeats every Period.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[setting("period", "Period", Usual::Number(1.0))],
    },
    Info {
        kind: Kind::Tangent,
        name: "Tangent",
        group: "Math",
        key: "",
        words: "tan trigonometry",
        about: "The tangent of the input. Period is how much of it makes one turn.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[setting("period", "Period", Usual::Number(1.0))],
    },
    Info {
        kind: Kind::Arcsine,
        name: "Arcsine",
        group: "Math",
        key: "",
        words: "asin trigonometry angle",
        about: "The angle with that sine, in radians.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Arccosine,
        name: "Arccosine",
        group: "Math",
        key: "",
        words: "acos trigonometry angle",
        about: "The angle with that cosine, in radians.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Arctangent,
        name: "Arctangent",
        group: "Math",
        key: "",
        words: "atan trigonometry angle",
        about: "The angle with that tangent, in radians.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Arctangent2,
        name: "Arctangent2",
        group: "Math",
        key: "",
        words: "atan2 angle direction",
        about: "The angle of the direction with X to the right and Y up, in radians.",
        inputs: &[takes("y", "Y", SAME), takes("x", "X", SAME)],
        outputs: ANY,
        settings: &[
            setting("y", "Y", Usual::Number(0.0)),
            setting("x", "X", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::If,
        name: "If",
        group: "Math",
        key: "I",
        words: "compare condition greater less equal",
        about: "Compares A with B, and gives one of three inputs.",
        inputs: &[
            takes("a", "A", ONE),
            takes("b", "B", ONE),
            takes("greater", "A > B", SAME),
            takes("equal", "A = B", SAME),
            takes("less", "A < B", SAME),
        ],
        outputs: ANY,
        settings: &[
            setting("a", "A", Usual::Number(0.0)),
            setting("b", "B", Usual::Number(0.5)),
            setting("greater", "A > B", Usual::Number(1.0)),
            setting("equal", "A = B", Usual::Number(1.0)),
            setting("less", "A < B", Usual::Number(0.0)),
        ],
    },
    Info {
        kind: Kind::Step,
        name: "Step",
        group: "Math",
        key: "",
        words: "threshold edge compare",
        about: "1 where X is at least Y, and 0 elsewhere.",
        inputs: &[takes("y", "Y", SAME), takes("x", "X", SAME)],
        outputs: ANY,
        settings: &[
            setting("y", "Y", Usual::Number(0.5)),
            setting("x", "X", Usual::Number(0.0)),
        ],
    },
    Info {
        kind: Kind::AntialiasedMask,
        name: "Antialiased Mask",
        group: "Math",
        key: "",
        words: "antialiasedtexturemask threshold edge sharp",
        about: "1 where the input is above the threshold and 0 elsewhere, with an edge that is one pixel soft.",
        inputs: &[takes("input", "Input", ONE)],
        outputs: NUMBER,
        settings: &[
            setting("input", "Input", Usual::Number(0.0)),
            setting("threshold", "Threshold", Usual::Number(0.5)),
        ],
    },
    Info {
        kind: Kind::Ddx,
        name: "DDX",
        group: "Math",
        key: "",
        words: "derivative change",
        about: "How much the input changes from a pixel to the next one on the right. 0 in path tracing.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Ddy,
        name: "DDY",
        group: "Math",
        key: "",
        words: "derivative change",
        about: "How much the input changes from a pixel to the next one below. 0 in path tracing.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::SmoothStep,
        name: "Smooth Step",
        group: "Math",
        key: "",
        words: "smoothstep edge range mask",
        about: "0 below Min, 1 above Max, and a soft change in between.",
        inputs: &[
            takes("min", "Min", ONE),
            takes("max", "Max", ONE),
            takes("value", "Value", ONE),
        ],
        outputs: NUMBER,
        settings: &[
            setting("min", "Min", Usual::Number(0.0)),
            setting("max", "Max", Usual::Number(1.0)),
            setting("value", "Value", Usual::Number(0.5)),
        ],
    },
    Info {
        kind: Kind::HeightBlend,
        name: "Height Blend",
        group: "Math",
        key: "",
        words: "landscape layer heightlerp terrain",
        about: "The alpha for a Lerp in which B first fills the gaps of A, as sand between stones. \
                Heights are from 0 to 1.",
        inputs: &[
            takes("alpha", "Alpha", ONE),
            takes("height_a", "Height A", ONE),
            takes("height_b", "Height B", ONE),
        ],
        outputs: NUMBER,
        settings: &[
            setting("alpha", "Alpha", Usual::Number(0.5)),
            setting("height_a", "Height A", Usual::Number(0.5)),
            setting("height_b", "Height B", Usual::Number(0.5)),
            setting("sharpness", "Sharpness", Usual::Number(0.8)),
        ],
    },
    Info {
        kind: Kind::Desaturation,
        name: "Desaturation",
        group: "Color",
        key: "",
        words: "saturation gray grey color",
        about: "Takes the color out of a color. Fraction 1 gives gray.",
        inputs: &[
            takes("color", "Color", THREE),
            takes("fraction", "Fraction", ONE),
        ],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[
            setting("color", "Color", Usual::Color([0.5; 3])),
            setting("fraction", "Fraction", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::HueShift,
        name: "Hue Shift",
        group: "Color",
        key: "",
        words: "color tint rotate",
        about: "Turns a color around the color wheel. Shift 1 is once around.",
        inputs: &[takes("color", "Color", THREE), takes("shift", "Shift", ONE)],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[
            setting("color", "Color", Usual::Color([0.5; 3])),
            setting("shift", "Shift", Usual::Number(0.5)),
        ],
    },
    Info {
        kind: Kind::Blend,
        name: "Blend",
        group: "Color",
        key: "",
        words: "overlay screen soft light hard light color burn dodge darken lighten difference exclusion linear pin layer photoshop",
        about: "Lays one color over another, as the layers of a picture. Mode says how.",
        inputs: &[
            takes("base", "Base", THREE),
            takes("blend", "Blend", THREE),
            takes("alpha", "Alpha", ONE),
        ],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[
            setting("base", "Base", Usual::Color([0.5; 3])),
            setting("blend", "Blend", Usual::Color([0.5; 3])),
            setting("alpha", "Alpha", Usual::Number(1.0)),
            setting("mode", "Mode", Usual::Text("Overlay")),
        ],
    },
    Info {
        kind: Kind::ThreeColorBlend,
        name: "3 Color Blend",
        group: "Color",
        key: "",
        words: "3colorblend gradient ramp lerp",
        about: "Alpha 0 gives A, 0.5 gives B and 1 gives C.",
        inputs: &[
            takes("a", "A", THREE),
            takes("b", "B", THREE),
            takes("c", "C", THREE),
            takes("alpha", "Alpha", ONE),
        ],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[
            setting("a", "A", Usual::Color([0.0; 3])),
            setting("b", "B", Usual::Color([0.5; 3])),
            setting("c", "C", Usual::Color([1.0; 3])),
            setting("alpha", "Alpha", Usual::Number(0.5)),
        ],
    },
    Info {
        kind: Kind::BlackBody,
        name: "Black Body",
        group: "Color",
        key: "",
        words: "temperature kelvin fire lava hot",
        about: "The light of something this hot, in kelvins. A candle has about 1900, and the sun 5800.",
        inputs: &[takes("temperature", "Temperature", ONE)],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[setting("temperature", "Temperature", Usual::Number(2000.0))],
    },
    Info {
        kind: Kind::FuzzyShading,
        name: "Fuzzy Shading",
        group: "Color",
        key: "",
        words: "moss velvet peach cloth",
        about: "Darkens the middle of a color and brightens its edges, as on moss or velvet.",
        inputs: &[
            takes("color", "Color", THREE),
            knows("normal", "Normal", 3, Free::Facing),
        ],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[
            setting("color", "Color", Usual::Color([0.5; 3])),
            setting("core_darkness", "Core Darkness", Usual::Number(0.8)),
            setting("power", "Power", Usual::Number(6.0)),
            setting("edge_brightness", "Edge Brightness", Usual::Number(0.5)),
        ],
    },
    Info {
        kind: Kind::ComponentMask,
        name: "Component Mask",
        group: "Vectors",
        key: "Shift C",
        words: "channel swizzle",
        about: "Lets only the ticked channels through.",
        inputs: &[takes("input", "Input", Width::Free)],
        outputs: ANY,
        settings: &[
            setting("r", "R", Usual::Flag(true)),
            setting("g", "G", Usual::Flag(true)),
            setting("b", "B", Usual::Flag(false)),
            setting("a", "A", Usual::Flag(false)),
        ],
    },
    Info {
        kind: Kind::Append,
        name: "Append",
        group: "Vectors",
        key: "",
        words: "appendvector combine join",
        about: "Joins A and B, for example two single values to a pair.",
        inputs: &[takes("a", "A", Width::Free), takes("b", "B", Width::Free)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::SplitComponents,
        name: "Split Components",
        group: "Vectors",
        key: "",
        words: "breakout break separate channels",
        about: "Gives each part of the input on its own. The first is at the heading.",
        inputs: &[takes("input", "Input", Width::Free)],
        outputs: &[
            gives("r", "R", ONE, "x"),
            gives("g", "G", ONE, "y"),
            gives("b", "B", ONE, "z"),
            gives("a", "A", ONE, "w"),
        ],
        settings: &[],
    },
    Info {
        kind: Kind::Normalize,
        name: "Normalize",
        group: "Vectors",
        key: "N",
        words: "length direction",
        about: "Makes the input 1 long and keeps its direction.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::DotProduct,
        name: "Dot Product",
        group: "Vectors",
        key: "",
        words: "angle",
        about: "1 if two directions are the same, 0 if they are at a right angle.",
        inputs: &[takes("a", "A", SAME), takes("b", "B", SAME)],
        outputs: NUMBER,
        settings: &[],
    },
    Info {
        kind: Kind::CrossProduct,
        name: "Cross Product",
        group: "Vectors",
        key: "",
        words: "perpendicular",
        about: "The direction at a right angle to A and B.",
        inputs: &[takes("a", "A", THREE), takes("b", "B", THREE)],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[],
    },
    Info {
        kind: Kind::Distance,
        name: "Distance",
        group: "Vectors",
        key: "",
        words: "length far",
        about: "How far A is from B.",
        inputs: &[takes("a", "A", SAME), takes("b", "B", SAME)],
        outputs: NUMBER,
        settings: &[
            setting("a", "A", Usual::Number(0.0)),
            setting("b", "B", Usual::Number(0.0)),
        ],
    },
    Info {
        kind: Kind::Length,
        name: "Length",
        group: "Vectors",
        key: "",
        words: "size magnitude",
        about: "How long the input is.",
        inputs: &[takes("input", "Input", SAME)],
        outputs: NUMBER,
        settings: &[],
    },
    Info {
        kind: Kind::RotateAboutAxis,
        name: "Rotate About Axis",
        group: "Vectors",
        key: "",
        words: "turn spin position",
        about: "Turns a place around a line through Pivot that points along Axis. Without wires, the line goes up through the middle of the object.",
        inputs: &[
            knows("position", "Position", 3, Free::Position),
            knows("axis", "Axis", 3, Free::Up),
            knows("pivot", "Pivot", 3, Free::Middle),
            takes("degrees", "Degrees", ONE),
        ],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[setting("degrees", "Degrees", Usual::Number(45.0))],
    },
    Info {
        kind: Kind::BlendNormals,
        name: "Blend Normals",
        group: "Vectors",
        key: "",
        words: "bumps detail combine",
        about: "Adds the bumps of Detail to those of Base.",
        inputs: &[
            knows("base", "Base", 3, Free::Flat),
            knows("detail", "Detail", 3, Free::Flat),
        ],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[],
    },
    Info {
        kind: Kind::NormalStrength,
        name: "Normal Strength",
        group: "Vectors",
        key: "",
        words: "flatten bumps intensity",
        about: "Makes bumps weaker or stronger. 0 is flat.",
        inputs: &[
            knows("normal", "Normal", 3, Free::Flat),
            takes("strength", "Strength", ONE),
        ],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[setting("strength", "Strength", Usual::Number(1.0))],
    },
    Info {
        kind: Kind::BlendAngleCorrectedNormals,
        name: "Blend Angle Corrected Normals",
        group: "Vectors",
        key: "",
        words: "bumps detail reoriented combine",
        about: "Lays the bumps of Detail on those of Base. More exact than Blend Normals where Base is steep.",
        inputs: &[
            knows("base", "Base", 3, Free::Flat),
            knows("detail", "Detail", 3, Free::Flat),
        ],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[],
    },
    Info {
        kind: Kind::DeriveNormalZ,
        name: "Derive Normal Z",
        group: "Vectors",
        key: "",
        words: "bumps reconstruct xy",
        about: "Finds the third part of a normal from its first two.",
        inputs: &[takes("xy", "XY", TWO)],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[setting("xy", "XY", Usual::Number(0.0))],
    },
    Info {
        kind: Kind::NormalFromHeight,
        name: "Normal From Height",
        group: "Vectors",
        key: "",
        words: "normalfromheightmap bumps slope",
        about: "Makes bumps for Normal from a height. Depth is how many meters high 1 is.",
        inputs: &[takes("height", "Height", ONE)],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[
            setting("height", "Height", Usual::Number(0.0)),
            setting("depth", "Depth", Usual::Number(0.02)),
        ],
    },
    Info {
        kind: Kind::Noise,
        name: "Noise",
        group: "Patterns",
        key: "",
        words: "random cloud",
        about: "Soft random spots. They follow the place in the scene, so objects side by side match.",
        inputs: &[knows("position", "Position", 3, Free::Position)],
        outputs: NUMBER,
        settings: &[
            setting("function", "Function", Usual::Text("Value")),
            setting("scale", "Scale", Usual::Number(1.0)),
            setting("levels", "Levels", Usual::Number(4.0)),
            setting("output_min", "Output Min", Usual::Number(-1.0)),
            setting("output_max", "Output Max", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::VectorNoise,
        name: "Vector Noise",
        group: "Patterns",
        key: "",
        words: "random cells three color",
        about: "Three random numbers for each place, for example to move an image with.",
        inputs: &[knows("position", "Position", 3, Free::Position)],
        outputs: &[gives("out", "", THREE, "")],
        settings: &[
            setting("function", "Function", Usual::Text("Smooth")),
            setting("scale", "Scale", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::Voronoi,
        name: "Voronoi",
        group: "Patterns",
        key: "",
        words: "cells stones cracks worley",
        about: "Cells of random shapes. The heading gives how far their middle is, and Cell a random number for each.",
        inputs: &[knows("position", "Position", 3, Free::Position)],
        outputs: &[gives("out", "", ONE, "x"), gives("cell", "Cell", ONE, "y")],
        settings: &[setting("scale", "Scale", Usual::Number(1.0))],
    },
    Info {
        kind: Kind::Checkerboard,
        name: "Checkerboard",
        group: "Patterns",
        key: "",
        words: "chess tiles squares",
        about: "Squares that are 0 and 1 in turns.",
        inputs: &[knows("uvs", "UVs", 2, Free::Uv)],
        outputs: NUMBER,
        settings: &[setting("scale", "Scale", Usual::Number(8.0))],
    },
    Info {
        kind: Kind::Gradient,
        name: "Gradient",
        group: "Patterns",
        key: "",
        words: "radial linear diamond vignette radialgradientexponential",
        about: "Goes from 0 to 1 over the image. Shape says how.",
        inputs: &[knows("uvs", "UVs", 2, Free::Uv)],
        outputs: NUMBER,
        settings: &[setting("shape", "Shape", Usual::Text("Radial"))],
    },
    Info {
        kind: Kind::SphereMask,
        name: "Sphere Mask",
        group: "Patterns",
        key: "",
        words: "ball radius gradient",
        about: "1 inside a ball in the scene and 0 outside. More Hardness gives a sharper edge.",
        inputs: &[knows("position", "Position", 3, Free::Position)],
        outputs: NUMBER,
        settings: &[
            setting("x", "X", Usual::Number(0.0)),
            setting("y", "Y", Usual::Number(0.0)),
            setting("z", "Z", Usual::Number(0.0)),
            setting("radius", "Radius", Usual::Number(1.0)),
            setting("hardness", "Hardness", Usual::Number(0.5)),
        ],
    },
    Info {
        kind: Kind::Fresnel,
        name: "Fresnel",
        group: "Patterns",
        key: "",
        words: "edge rim",
        about: "0 where you look straight at the surface, 1 at its edges.",
        inputs: &[
            takes("exponent", "Exponent", ONE),
            takes("base_reflect", "Base Reflect", ONE),
            knows("normal", "Normal", 3, Free::Facing),
        ],
        outputs: NUMBER,
        settings: &[
            setting("exponent", "Exponent", Usual::Number(5.0)),
            setting("base_reflect", "Base Reflect", Usual::Number(0.04)),
        ],
    },
    Info {
        kind: Kind::Slope,
        name: "Slope",
        group: "Patterns",
        key: "",
        words: "steep angle normal cliff",
        about: "How steep the surface is: 0 is level, 0.5 is 45 degrees and 1 is upright.",
        inputs: &[],
        outputs: NUMBER,
        settings: &[],
    },
    Info {
        kind: Kind::WorldAlignedBlend,
        name: "World Aligned Blend",
        group: "Patterns",
        key: "",
        words: "snow moss top up",
        about: "1 on what faces up and 0 on what faces down, for snow or moss. More Contrast gives a sharper edge, more Bias covers more.",
        inputs: &[knows("normal", "Normal", 3, Free::Facing)],
        outputs: NUMBER,
        settings: &[
            setting("contrast", "Contrast", Usual::Number(4.0)),
            setting("bias", "Bias", Usual::Number(0.0)),
        ],
    },
    Info {
        kind: Kind::Time,
        name: "Time",
        group: "Patterns",
        key: "",
        words: "animate seconds",
        about: "Counts the seconds. Use it to make things move.",
        inputs: &[],
        outputs: NUMBER,
        settings: &[],
    },
    Info {
        kind: Kind::MaterialFunction,
        name: "Material Function",
        group: "Functions",
        key: "",
        words: "call reuse group",
        about: "Nodes that were made once, for use in any material. Choose which ones in Details.",
        inputs: &[
            gets("in1"),
            gets("in2"),
            gets("in3"),
            gets("in4"),
            gets("in5"),
            gets("in6"),
            gets("in7"),
            gets("in8"),
        ],
        outputs: &[
            gives("out1", "", Width::Free, ""),
            gives("out2", "", Width::Free, ""),
            gives("out3", "", Width::Free, ""),
            gives("out4", "", Width::Free, ""),
        ],
        // The id of a material that has Function Outputs. 0 is none.
        settings: &[setting("function", "Function", Usual::Number(0.0))],
    },
    Info {
        kind: Kind::FunctionInput,
        name: "Function Input",
        group: "Functions",
        key: "",
        words: "parameter argument",
        about: "Something that a material gives to this function. Without a connection there, it is what is connected to Preview here, or else X, Y, Z and W.",
        inputs: &[gets("preview")],
        outputs: &[gives("out", "", Width::Free, "")],
        settings: &[
            setting("name", "Name", Usual::Text("In")),
            setting("type", "Type", Usual::Text("Vector3")),
            // Which pin it is, from the top.
            setting("number", "Place", Usual::Number(1.0)),
            setting("x", "X", Usual::Number(0.0)),
            setting("y", "Y", Usual::Number(0.0)),
            setting("z", "Z", Usual::Number(0.0)),
            setting("w", "W", Usual::Number(0.0)),
        ],
    },
    Info {
        kind: Kind::FunctionOutput,
        name: "Function Output",
        group: "Functions",
        key: "",
        words: "result return",
        about: "A result of this function. A material with one of these can be used as a node in others.",
        inputs: &[takes("input", "Result", SAME)],
        outputs: &[],
        settings: &[
            setting("name", "Name", Usual::Text("Result")),
            setting("number", "Place", Usual::Number(1.0)),
        ],
    },
    Info {
        kind: Kind::NamedReroute,
        name: "Named Reroute",
        group: "Notes",
        key: "",
        words: "declaration wire variable",
        about: "Gives a value a name. It can be used anywhere in the graph by that name, without a wire.",
        inputs: &[takes("input", "", SAME)],
        outputs: ANY,
        settings: &[setting("name", "Name", Usual::Text("Named"))],
    },
    Info {
        kind: Kind::NamedRerouteUsage,
        name: "Named Reroute Usage",
        group: "Notes",
        key: "",
        words: "wire variable",
        about: "The value of the Named Reroute that has this name.",
        inputs: &[],
        outputs: ANY,
        settings: &[setting("name", "Name", Usual::Text(""))],
    },
    Info {
        kind: Kind::Reroute,
        name: "Reroute",
        group: "Notes",
        key: "",
        words: "dot wire knot",
        about: "A point that a wire goes through, to keep the graph tidy. Double click a wire to add one.",
        inputs: &[takes("input", "", SAME)],
        outputs: ANY,
        settings: &[],
    },
    Info {
        kind: Kind::Comment,
        name: "Comment",
        group: "Notes",
        key: "C",
        words: "note box group",
        about: "A box with a title around nodes. Moving it moves what is inside.",
        inputs: &[],
        outputs: &[],
        settings: &[
            setting("text", "Text", Usual::Text("Comment")),
            setting("width", "Width", Usual::Number(320.0)),
            setting("height", "Height", Usual::Number(160.0)),
            // One of the colors that the editor has for it.
            setting("tint", "Color", Usual::Number(0.0)),
        ],
    },
];

/// How the numbers of an image can be understood.
pub const READINGS: [&str; 3] = ["Color", "Linear", "Normal"];
pub const BLENDS: [&str; 14] = [
    "Color Burn",
    "Color Dodge",
    "Darken",
    "Difference",
    "Exclusion",
    "Hard Light",
    "Lighten",
    "Linear Burn",
    "Linear Dodge",
    "Linear Light",
    "Overlay",
    "Pin Light",
    "Screen",
    "Soft Light",
];
/// Places have no tangent space, so that one is last.
pub const SPACES: [&str; 4] = ["World", "Object", "Camera", "Tangent"];

impl Kind {
    pub fn info(self) -> &'static Info {
        const ALL: &[Info; KINDS.len()] = &KINDS;
        /// Where each kind is in `KINDS`, whose order is that of the menus. It is asked for so often
        /// that searching takes too long.
        const PLACES: [usize; KINDS.len()] = {
            let mut places = [usize::MAX; KINDS.len()];
            let mut index = 0;
            while index < KINDS.len() {
                let place = &mut places[ALL[index].kind as usize];
                assert!(*place == usize::MAX, "a kind is described twice");
                *place = index;
                index += 1;
            }
            places
        };
        &ALL[PLACES[self as usize]]
    }

    pub fn has_image(self) -> bool {
        matches!(
            self,
            Self::TextureSample | Self::WorldAlignedTexture | Self::TextureParameter
        )
    }

    /// What a setting can be, if it is one of a few words. Those are part of the code.
    pub fn choices(self, setting: &str) -> Option<&'static [&'static str]> {
        Some(match (self, setting) {
            (_, "read_as") => &READINGS,
            (Self::Blend, "mode") => &BLENDS,
            (Self::FunctionInput, "type") => &TYPES,
            (Self::Noise, "function") => &["Value", "Gradient", "Turbulence"],
            (Self::VectorNoise, "function") => &["Smooth", "Cells"],
            (Self::Gradient, "shape") => &["Radial", "Diamond", "Across", "Down", "Around"],
            (Self::Transform, "from" | "to") => &SPACES,
            (Self::TransformPosition, "from" | "to") => &SPACES[..3],
            _ => return None,
        })
    }

    /// Nodes with a name in their settings that no other of the same class has.
    fn class(self) -> Option<u8> {
        match self {
            kind if kind.is_parameter() => Some(0),
            Self::FunctionInput => Some(1),
            Self::FunctionOutput => Some(2),
            Self::NamedReroute => Some(3),
            _ => None,
        }
    }

    /// Whether its name is one of its settings.
    pub fn names_itself(self) -> bool {
        self.class().is_some() || matches!(self, Self::Comment | Self::NamedRerouteUsage)
    }

    pub fn is_parameter(self) -> bool {
        self.parameter().is_some()
    }

    /// The setting that instances can change.
    pub fn parameter(self) -> Option<&'static str> {
        match self {
            Self::ScalarParameter | Self::VectorParameter | Self::SwitchParameter => Some("value"),
            Self::TextureParameter => Some("image"),
            _ => None,
        }
    }

    /// The kind of parameter that it can be made into.
    pub fn as_parameter(self) -> Option<Self> {
        Some(match self {
            Self::Constant => Self::ScalarParameter,
            Self::Constant3Vector => Self::VectorParameter,
            Self::TextureSample => Self::TextureParameter,
            _ => return None,
        })
    }
}

impl Info {
    pub fn input(&self, id: &str) -> Option<&'static Input> {
        self.inputs.iter().find(|input| input.id == id)
    }

    pub fn output(&self, id: &str) -> Option<&'static Output> {
        self.outputs.iter().find(|output| output.id == id)
    }

    fn usual(&self, id: &str) -> Option<Usual> {
        let known = self.settings.iter().find(|setting| setting.id == id);
        known.map(|setting| setting.usual)
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Node {
    pub id: u32,
    pub kind: Kind,
    /// Its top left corner in the graph, in points.
    #[serde(default)]
    pub place: [f32; 2],
    /// Only what is not as usual.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, Value>,
    /// What a person called it. Parameters and comments have a setting for that instead.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// What is written above it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// What a Material Function node shows of its function. See `Graph::link`.
    #[serde(skip)]
    pub call: Option<Arc<Signature>>,
}

impl Node {
    pub fn new(id: u32, kind: Kind, place: [f32; 2]) -> Self {
        Self {
            id,
            kind,
            place,
            settings: BTreeMap::new(),
            label: String::new(),
            note: String::new(),
            call: None,
        }
    }

    /// Its inputs with their names. For a function, only those that it has.
    pub fn inputs(&self) -> impl Iterator<Item = (&'static Input, &str)> {
        let inputs = self.kind.info().inputs.iter();
        inputs.filter_map(|input| {
            if self.kind != Kind::MaterialFunction {
                return Some((input, input.name));
            }
            let mut known = self.call.as_ref()?.inputs.iter();
            let (_, name, _) = known.find(|(id, ..)| *id == input.id)?;
            Some((input, name.as_str()))
        })
    }

    pub fn outputs(&self) -> impl Iterator<Item = (&'static Output, &str)> {
        let outputs = self.kind.info().outputs.iter();
        outputs.filter_map(|output| {
            if self.kind != Kind::MaterialFunction {
                return Some((output, output.name));
            }
            let mut known = self.call.as_ref()?.outputs.iter();
            let (_, name) = known.find(|(id, _)| *id == output.id)?;
            Some((output, name.as_str()))
        })
    }

    /// Whether a Function Input has so many values that one of its settings counts.
    pub fn has_part(&self, id: &str) -> bool {
        let mut ids = ["x", "y", "z", "w"]
            .into_iter()
            .take(self.choice("type") + 1);
        ids.any(|known| known == id)
    }

    /// How many values an input takes, if that is always the same.
    pub fn takes(&self, input: &Input) -> Option<u8> {
        let known = self.call.as_ref().map(|call| call.inputs.iter());
        let known = known.and_then(|mut known| known.find(|(id, ..)| *id == input.id));
        known.map(|(.., width)| *width).or(input.takes())
    }

    pub fn get(&self, id: &str) -> Value {
        let known = self.settings.get(id).cloned();
        let usual = || self.kind.info().usual(id).map(Usual::value);
        known.or_else(usual).unwrap_or(Value::Number(0.0))
    }

    /// Which of the `choices` of a setting it is.
    pub fn choice(&self, id: &str) -> usize {
        let (known, choices) = (self.get(id), self.kind.choices(id).unwrap_or_default());
        let found = choices.iter().position(|choice| *choice == known.text());
        found.unwrap_or(0)
    }

    pub fn title(&self) -> String {
        let named = match self.kind {
            Kind::Comment => self.get("text"),
            kind if kind.names_itself() => self.get("name"),
            _ if !self.label.is_empty() => return self.label.clone(),
            Kind::Blend => return format!("Blend {}", self.get("mode").text()),
            Kind::MaterialFunction if let Some(call) = &self.call => return call.name.clone(),
            _ => return self.kind.info().name.into(),
        };
        named.text().into()
    }
}

/// An input or an output of a node.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Pin {
    pub node: u32,
    pub id: String,
    pub is_output: bool,
}

impl Pin {
    /// The output and the input of a wire between two pins, or why there can't be one.
    fn in_order<'a>(a: &'a Self, b: &'a Self) -> Result<(&'a Self, &'a Self), String> {
        let (from, to) = match (a.is_output, b.is_output) {
            (true, false) => (a, b),
            (false, true) => (b, a),
            (true, true) => return Err("Both are outputs.".into()),
            (false, false) => return Err("Both are inputs.".into()),
        };
        if from.node == to.node {
            return Err("A node can't feed itself.".into());
        }
        Ok((from, to))
    }

    pub fn input(node: u32, id: &str) -> Self {
        let id = id.into();
        let is_output = false;
        Self {
            node,
            id,
            is_output,
        }
    }

    pub fn output(node: u32, id: &str) -> Self {
        let id = id.into();
        let is_output = true;
        Self {
            node,
            id,
            is_output,
        }
    }

    pub fn has(&self, wire: &Wire) -> bool {
        match self.is_output {
            true => wire.from == self.node && wire.output == self.id,
            false => wire.to == self.node && wire.input == self.id,
        }
    }
}

/// From an output of a node to an input of another. Each input has at most one.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Wire {
    pub from: u32,
    pub output: String,
    pub to: u32,
    pub input: String,
}

/// How a surface and what is behind it are put together.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, JsonSchema)]
pub enum Blend {
    /// Nothing behind it is seen.
    #[default]
    Opaque,
    /// There is nothing where the Opacity Mask is less than the clip value.
    Masked,
    /// Lets through what its Opacity leaves, as glass does.
    Translucent,
    /// Adds its light to what is behind it, as fire and holograms do.
    Additive,
}

impl Blend {
    pub const ALL: [Self; 4] = [
        Self::Opaque,
        Self::Masked,
        Self::Translucent,
        Self::Additive,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Opaque => "Opaque",
            Self::Masked => "Masked",
            Self::Translucent => "Translucent",
            Self::Additive => "Additive",
        }
    }

    /// What it is for, in a few words.
    pub fn about(self) -> &'static str {
        match self {
            Self::Opaque => "solid things",
            Self::Masked => "with holes",
            Self::Translucent => "glass, plastic",
            Self::Additive => "fire, holograms",
        }
    }

    /// What is behind it can be seen.
    pub fn is_see_through(self) -> bool {
        matches!(self, Self::Translucent | Self::Additive)
    }
}

impl<'de> Deserialize<'de> for Blend {
    /// Older files only say whether it is masked.
    fn deserialize<D: serde::Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Known {
            Masked(bool),
            Name(String),
        }
        match Known::deserialize(source)? {
            Known::Masked(false) => Ok(Self::Opaque),
            Known::Masked(true) => Ok(Self::Masked),
            Known::Name(name) => (Self::ALL.into_iter())
                .find(|blend| blend.name() == name)
                .ok_or_else(|| serde::de::Error::custom(format!("no blend mode {name:?}"))),
        }
    }
}

/// How light and a surface act on each other.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize, JsonSchema)]
pub enum Shading {
    /// Most things: metal, stone, wood, plastic.
    #[default]
    DefaultLit,
    /// Only shows its Emissive Color. No light or shadow falls on it.
    Unlit,
    /// Light gets inside and comes out nearby, as in skin, wax and marble.
    Subsurface,
    /// Light shines through to the other side, as in leaves and paper.
    Foliage,
    /// A second, clear layer that mirrors, as on car paint and lacquered wood.
    ClearCoat,
    /// Soft fibers that are bright at the edges, as on velvet and wool.
    Cloth,
    /// Strands that mirror light in two bands, one of them in their own color, and let it shine through.
    /// They run from the top of the image to its bottom.
    Hair,
}

impl Shading {
    pub const ALL: [Self; 7] = [
        Self::DefaultLit,
        Self::Unlit,
        Self::Subsurface,
        Self::Foliage,
        Self::ClearCoat,
        Self::Cloth,
        Self::Hair,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::DefaultLit => "Default Lit",
            Self::Unlit => "Unlit",
            Self::Subsurface => "Subsurface",
            Self::Foliage => "Two Sided Foliage",
            Self::ClearCoat => "Clear Coat",
            Self::Cloth => "Cloth",
            Self::Hair => "Hair",
        }
    }

    /// What it is for, in a few words.
    pub fn about(self) -> &'static str {
        match self {
            Self::DefaultLit => "most things",
            Self::Unlit => "only its own light",
            Self::Subsurface => "skin, wax, marble",
            Self::Foliage => "leaves, paper",
            Self::ClearCoat => "car paint, lacquer",
            Self::Cloth => "velvet, wool",
            Self::Hair => "hair, fur",
        }
    }

    fn is_usual(&self) -> bool {
        *self == Self::default()
    }
}

/// How the Displacement of a material moves its surface.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Displacement {
    /// How far it is from a place where the value is 0 to one where it is 1, in meters.
    pub height: f32,
    /// The value that stays where it is. Less goes in, and more comes out.
    pub center: f32,
    /// About how many triangles an object gets for it, in thousands.
    pub detail: f32,
}

impl Displacement {
    pub const HIGHEST: f32 = 10.0;
    pub const DETAILS: [f32; 2] = [1.0, 1000.0];

    fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    /// The nearest values that work.
    pub fn limited(self) -> Self {
        let usual = Self::default();
        let or = |value: f32, usual: f32| if value.is_finite() { value } else { usual };
        let [least, most] = Self::DETAILS;
        Self {
            height: or(self.height, usual.height).clamp(-Self::HIGHEST, Self::HIGHEST),
            center: or(self.center, usual.center).clamp(0.0, 1.0),
            detail: or(self.detail, usual.detail).clamp(least, most),
        }
    }
}

impl Default for Displacement {
    fn default() -> Self {
        Self {
            height: 0.05,
            center: 0.5,
            detail: 150.0,
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Graph {
    #[serde(alias = "masked")]
    pub blend: Blend,
    /// With `Blend::Masked`, there is nothing where the opacity mask is less than this.
    pub clip: f32,
    /// The back of it is seen too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub two_sided: bool,
    #[serde(skip_serializing_if = "Shading::is_usual")]
    pub shading: Shading,
    /// How much of the light shines through to the other side, and how far it gets inside, in
    /// millimeters. As in `Object`. The first only counts for `Foliage`, the second for `Subsurface`.
    pub translucent: f32,
    pub subsurface: f32,
    #[serde(skip_serializing_if = "Displacement::is_usual")]
    pub displacement: Displacement,
    pub nodes: Vec<Node>,
    pub wires: Vec<Wire>,
    /// False in files from before nodes had their values in them. Those need more room.
    #[serde(default)]
    pub roomy: bool,
    /// New nodes get higher ids than this. Only while a graph is edited, so that a new node isn't
    /// taken for one that the applied graph still has under that id.
    #[serde(skip)]
    pub reserved: u32,
    /// What a function does, for those that use it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
    #[serde(skip)]
    pub linked: Box<Linked>,
}

/// What a graph has from others: see material_functions.rs.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Linked {
    /// Every function that it uses, also through others, by the id of its material.
    pub functions: BTreeMap<u32, Arc<Graph>>,
    /// The graph without functions.
    pub flat: Option<Arc<Graph>>,
}

impl Default for Graph {
    /// Only the node that everything has to reach.
    fn default() -> Self {
        Self {
            blend: Blend::default(),
            clip: 0.333,
            two_sided: false,
            shading: Shading::default(),
            translucent: 0.0,
            subsurface: 0.0,
            displacement: Displacement::default(),
            nodes: vec![Node::new(1, Kind::Material, [0.0; 2])],
            wires: Vec::new(),
            roomy: true,
            reserved: 0,
            about: String::new(),
            linked: Box::default(),
        }
    }
}

/// Something about a graph that a person should know.
#[derive(Clone, PartialEq, Debug)]
pub struct Problem {
    pub node: u32,
    pub text: String,
    pub is_error: bool,
}

/// How many values there are, in words.
pub const WORDS: [&str; 5] = [
    "no values",
    "one value",
    "two values",
    "three values",
    "four values",
];

impl Graph {
    pub fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.iter().find(|node| node.id == id)
    }

    fn node_mut(&mut self, id: u32) -> Result<&mut Node, String> {
        let known = self.nodes.iter_mut().find(|node| node.id == id);
        known.ok_or_else(|| format!("There is no node {id}."))
    }

    /// The node that everything has to reach.
    pub fn main(&self) -> &Node {
        let mut nodes = self.nodes.iter();
        let main = nodes.find(|node| node.kind == Kind::Material);
        main.expect("a graph always has its main node")
    }

    pub fn wire_to(&self, node: u32, input: &str) -> Option<&Wire> {
        let mut wires = self.wires.iter();
        wires.find(|wire| wire.to == node && wire.input == input)
    }

    pub fn highest_id(&self) -> u32 {
        self.nodes.iter().map(|node| node.id).max().unwrap_or(0)
    }

    fn free_id(&self) -> u32 {
        self.highest_id().max(self.reserved) + 1
    }

    /// The parameters that have another name than in an earlier version: the old name, the new one,
    /// and whether something still has the old one.
    pub fn renamed(&self, old: &Self) -> Vec<(String, String, bool)> {
        let name = |graph: &Self, id| {
            let node = graph.node(id).filter(|node| node.kind.is_parameter());
            node.map(Node::title)
        };
        let names = self.nodes.iter().map(|node| node.id);
        let names = names.filter_map(|id| Some((name(old, id)?, name(self, id)?)));
        let names: Vec<_> = names.collect();
        let changed = names.iter().filter(|(before, after)| before != after);
        let is_left = |name| names.iter().any(|(a, b)| a == name && b == name);
        changed
            .map(|(before, after)| (before.clone(), after.clone(), is_left(before)))
            .collect()
    }

    /// A name that no other parameter has, or no other node of the same class.
    fn free_name(&self, class: Option<u8>, name: &str, except: Option<u32>) -> String {
        let taken = |name: &str| {
            let mut others = self.nodes.iter();
            others.any(|node| {
                node.kind.class() == class && Some(node.id) != except && node.title() == name
            })
        };
        if !taken(name) {
            return name.into();
        }
        (2..)
            .map(|number| format!("{name} {number}"))
            .find(|name| !taken(name))
            .expect("there are more numbers than parameters")
    }

    /// Adds a node and returns its id. There is only one main node, so another can't be added.
    pub fn add(&mut self, kind: Kind, place: [f32; 2]) -> Result<u32, String> {
        if kind == Kind::Material {
            return Err("A material has only one Material node.".into());
        }
        let id = self.free_id();
        let mut node = Node::new(id, kind, place);
        if kind.class().is_some() {
            let name = self.free_name(kind.class(), &node.title(), None);
            node.settings.insert("name".into(), Value::Text(name));
        }
        if matches!(kind, Kind::FunctionInput | Kind::FunctionOutput) {
            let number = self.free_number(kind)?;
            node.settings
                .insert("number".into(), Value::Number(number as f32));
        }
        self.nodes.push(node);
        Ok(id)
    }

    /// The first place of a function that no other input or output has.
    fn free_number(&self, kind: Kind) -> Result<usize, String> {
        let most = most_pins(kind);
        let nodes = self.nodes.iter().filter(|node| node.kind == kind);
        let taken: Vec<_> = nodes
            .map(|node| node.get("number").number() as usize)
            .collect();
        let mut numbers = 1..=most;
        let free = numbers.find(|number| !taken.contains(number));
        let name = kind.info().name;
        free.ok_or_else(|| format!("A function has no more than {most} {name} nodes."))
    }

    /// Removes nodes with all their wires. The main node stays.
    pub fn remove(&mut self, ids: &[u32]) {
        let main = self.main().id;
        let gone = |id: u32| id != main && ids.contains(&id);
        self.nodes.retain(|node| !gone(node.id));
        self.wires.retain(|wire| !gone(wire.from) && !gone(wire.to));
    }

    /// Adds copies of nodes, with the wires between them, and returns the ids of the copies.
    pub fn paste(&mut self, from: &Self, moved: [f32; 2]) -> Vec<u32> {
        let mut new: Vec<_> = self.paste_all(from, moved).into_values().collect();
        new.sort_unstable();
        new
    }

    /// The same, with the id of the copy for each node.
    pub fn paste_all(&mut self, from: &Self, moved: [f32; 2]) -> HashMap<u32, u32> {
        let mut ids = HashMap::new();
        let mut names = HashMap::new();
        for node in &from.nodes {
            if node.kind == Kind::Material {
                continue;
            }
            let mut node = node.clone();
            if matches!(node.kind, Kind::FunctionInput | Kind::FunctionOutput) {
                let Ok(number) = self.free_number(node.kind) else {
                    continue;
                };
                let number = Value::Number(number as f32);
                node.settings.insert("number".into(), number);
            }
            let id = self.free_id();
            ids.insert(node.id, id);
            node.id = id;
            node.place = [node.place[0] + moved[0], node.place[1] + moved[1]];
            if node.kind.class().is_some() {
                let name = self.free_name(node.kind.class(), &node.title(), None);
                if node.kind == Kind::NamedReroute {
                    names.insert(node.title(), name.clone());
                }
                node.settings.insert("name".into(), Value::Text(name));
            }
            self.nodes.push(node);
        }
        // Copies of both lead to each other.
        for node in &mut self.nodes {
            if node.kind == Kind::NamedRerouteUsage
                && ids.values().any(|id| *id == node.id)
                && let Some(name) = names.get(&node.title())
            {
                let name = Value::Text(name.clone());
                node.settings.insert("name".into(), name);
            }
        }
        for wire in &from.wires {
            if let (Some(&from), Some(&to)) = (ids.get(&wire.from), ids.get(&wire.to)) {
                self.wires.push(Wire {
                    from,
                    to,
                    ..wire.clone()
                });
            }
        }
        ids
    }

    /// Only some of the nodes, and the wires between them.
    pub fn part(&self, ids: &[u32]) -> Self {
        let nodes = self.nodes.iter().filter(|node| ids.contains(&node.id));
        let wires = self.wires.iter();
        let wires = wires.filter(|wire| ids.contains(&wire.from) && ids.contains(&wire.to));
        Self {
            nodes: nodes.cloned().collect(),
            wires: wires.cloned().collect(),
            ..Self::default()
        }
    }

    /// Changes a setting of a node.
    pub fn set(&mut self, node: u32, setting: &str, value: Value) -> Result<(), String> {
        let kind = self.node_mut(node)?.kind;
        let name = kind.info().name;
        let usual = kind.info().usual(setting);
        let usual = usual.ok_or_else(|| format!("{name} has no setting {setting:?}."))?;
        // A number can stand for a gray.
        let value = match (usual, value) {
            (Usual::Color(_), Value::Number(gray)) => Value::Color([gray; 3]),
            (_, value) => value,
        };
        if !value.fits(&usual.value()) {
            return Err(format!("That is not a value for {setting:?} of {name}."));
        }
        if let Some(choices) = kind.choices(setting)
            && !choices.contains(&value.text())
        {
            return Err(format!("{setting:?} is one of {}.", choices.join(", ")));
        }
        let value = match value {
            Value::Text(text) if setting == "name" && kind.class().is_some() => {
                let text = text.trim();
                if text.is_empty() {
                    return Err(format!("A {name} needs a name."));
                }
                let text = self.free_name(kind.class(), text, Some(node));
                if kind == Kind::NamedReroute {
                    self.rename_uses(node, &text);
                }
                Value::Text(text)
            }
            Value::Number(number)
                if setting == "number"
                    && matches!(kind, Kind::FunctionInput | Kind::FunctionOutput) =>
            {
                let number = Value::Number(number.round().clamp(1.0, most_pins(kind) as f32));
                let old = self.node_mut(node)?.get("number");
                // The one that had this place gets the other.
                let mut others = self.nodes.iter_mut();
                if let Some(other) =
                    others.find(|other| other.kind == kind && other.get("number") == number)
                {
                    other.settings.insert("number".into(), old);
                }
                number
            }
            value => value,
        };
        let node = self.node_mut(node)?;
        if value == usual.value() {
            node.settings.remove(setting);
        } else {
            node.settings.insert(setting.into(), value);
        }
        Ok(())
    }

    /// Where a Named Reroute is used, its new name has to be known too.
    fn rename_uses(&mut self, node: u32, name: &str) {
        let Some(known) = self.node(node).map(Node::title) else {
            return;
        };
        for node in &mut self.nodes {
            if node.kind == Kind::NamedRerouteUsage && node.title() == known {
                node.settings
                    .insert("name".into(), Value::Text(name.into()));
            }
        }
    }

    /// Connects an output to an input, in place of what was connected there. Says why if they
    /// don't fit.
    pub fn connect(&mut self, from: u32, output: &str, to: u32, input: &str) -> Result<(), String> {
        *self = self.connected(from, output, to, input, None)?;
        Ok(())
    }

    /// The same as a new graph. `before` is what was wrong without the wire, if that is known and the
    /// input is free.
    fn connected(
        &self,
        from: u32,
        output: &str,
        to: u32,
        input: &str,
        before: Option<&[Problem]>,
    ) -> Result<Self, String> {
        let gone = |id| format!("There is no node {id}.");
        let source = self.node(from).ok_or_else(|| gone(from))?;
        let target = self.node(to).ok_or_else(|| gone(to))?;
        let missing = |node: &Node, what, id, known: Vec<&str>| {
            let known = match known.is_empty() {
                true => "none".into(),
                false => known.join(", "),
            };
            format!("{} has no {what} {id:?}, only: {known}.", node.title())
        };
        let known: Vec<_> = source.outputs().map(|(known, _)| known.id).collect();
        if !known.contains(&output) {
            return Err(missing(source, "output", output, known));
        }
        let known: Vec<_> = target.inputs().map(|(known, _)| known.id).collect();
        if !known.contains(&input) {
            return Err(missing(target, "input", input, known));
        }
        let mut next = self.clone();
        let was_free = !next.disconnect(to, input);
        let own;
        let before = match before.filter(|_| was_free) {
            Some(known) => known,
            None => {
                own = next.check().problems;
                &own[..]
            }
        };
        next.wires.push(Wire {
            from,
            output: output.into(),
            to,
            input: input.into(),
        });
        let mut after = next.check().problems.into_iter();
        if let Some(new) = after.find(|problem| problem.is_error && !before.contains(problem)) {
            return Err(new.text);
        }
        Ok(next)
    }

    /// Connects two pins, in any order.
    pub fn join(&mut self, a: &Pin, b: &Pin) -> Result<(), String> {
        let (from, to) = Pin::in_order(a, b)?;
        self.connect(from.node, &from.id, to.node, &to.id)
    }

    /// Which of some pins another can be connected to, in place of what is connected there.
    /// Quicker than trying each with `join`.
    pub fn fitting_pins<'a>(
        &self,
        pin: &'a Pin,
        others: impl IntoIterator<Item = Pin> + 'a,
    ) -> impl Iterator<Item = Pin> + 'a {
        let mut free = self.clone();
        // Then an input is free for each of them.
        if !pin.is_output {
            free.disconnect(pin.node, &pin.id);
        }
        let before = free.check().problems;
        let fits = move |other: &Pin| {
            Pin::in_order(pin, other).is_ok_and(|(from, to)| {
                let next = free.connected(from.node, &from.id, to.node, &to.id, Some(&before));
                next.is_ok()
            })
        };
        others.into_iter().filter(fits)
    }

    /// The first pin of a node that another can be connected to.
    pub fn fitting(&self, pin: &Pin, node: u32) -> Option<Pin> {
        let own = self.node(node)?;
        let pins: Vec<Pin> = match pin.is_output {
            true => (own.inputs())
                .map(|(input, _)| Pin::input(node, input.id))
                .collect(),
            false => (own.outputs())
                .map(|(output, _)| Pin::output(node, output.id))
                .collect(),
        };
        self.fitting_pins(pin, pins).next()
    }

    /// The ids of the images that it reads, some more than once.
    pub fn images(&self) -> impl Iterator<Item = u32> {
        let nodes = self.real().nodes.iter();
        let nodes = nodes.filter(|node| node.kind.has_image());
        let images = nodes.map(|node| node.get("image").number() as u32);
        images.filter(|image| *image != 0)
    }

    /// The nodes that change nothing, because they reach neither the main node nor a result of a
    /// function.
    pub fn unused(&self) -> Vec<u32> {
        let mut used = vec![self.main().id];
        let results = self.nodes.iter();
        let results = results.filter(|node| node.kind == Kind::FunctionOutput);
        used.extend(results.map(|node| node.id));
        let named = |id: u32| {
            let name = self.node(id);
            let name = name.filter(|node| node.kind == Kind::NamedRerouteUsage)?;
            let mut nodes = self.nodes.iter();
            let found =
                nodes.find(|node| node.kind == Kind::NamedReroute && node.title() == name.title());
            Some(found?.id)
        };
        let mut next = 0;
        while let Some(&node) = used.get(next) {
            used.extend(named(node).filter(|id| !used.contains(id)));
            for wire in self.wires.iter().filter(|wire| wire.to == node) {
                if !used.contains(&wire.from) {
                    used.push(wire.from);
                }
            }
            next += 1;
        }
        let nodes = self.nodes.iter();
        let nodes = nodes.filter(|node| node.kind != Kind::Comment && !used.contains(&node.id));
        nodes.map(|node| node.id).collect()
    }

    /// True if at most comments and the places, names and notes of nodes differ. Unlike `looks_like`, it is quick
    /// enough to ask in every frame.
    pub fn differs_only_in_layout(&self, other: &Self) -> bool {
        let look = |graph: &Self| {
            (
                (graph.blend, graph.clip, graph.shading),
                (graph.translucent, graph.subsurface, graph.two_sided),
                graph.displacement,
            )
        };
        fn nodes(graph: &Graph) -> impl Iterator<Item = (u32, Kind, &BTreeMap<String, Value>)> {
            let nodes = graph.nodes.iter();
            let nodes = nodes.filter(|node| node.kind != Kind::Comment);
            nodes.map(|node| (node.id, node.kind, &node.settings))
        }
        let (own, others) = (self.real(), other.real());
        look(self) == look(other) && own.wires == others.wires && nodes(own).eq(nodes(others))
    }

    /// True if nobody can tell the two apart in the scene, or in what instances can change.
    pub fn looks_like(&self, other: &Self) -> bool {
        let look = |graph: &Self| {
            let compiled = graph.compile(None);
            let slots = compiled.slots.iter().map(|slot| {
                let node = graph.node(slot.node).expect("slots are of known nodes");
                (*slot, node.get(slot.setting))
            });
            let parameters = graph.parameters().into_iter();
            let parameters = parameters.map(|node| node.settings.clone());
            (
                slots.collect::<Vec<_>>(),
                parameters.collect::<Vec<_>>(),
                (graph.blend, graph.clip, graph.shading),
                (graph.translucent, graph.subsurface, graph.displacement),
                graph.displacing().map(|graph| {
                    let nodes = graph.nodes.into_iter();
                    let nodes = nodes.map(|node| (node.id, node.kind, node.settings));
                    (nodes.collect::<Vec<_>>(), graph.wires)
                }),
                compiled.code,
            )
        };
        let (own, others) = (look(self.real()), look(other.real()));
        // Without code there is an error, which may be another one.
        own == others && !own.5.is_empty()
    }

    /// As text for the clipboard, to put nodes into another material.
    pub fn to_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Nodes from the clipboard. None if it holds something else.
    pub fn from_text(text: &str) -> Option<Self> {
        let mut graph: Self = serde_json::from_str(text).ok()?;
        graph.nodes.retain(|node| node.kind != Kind::Material);
        if graph.nodes.is_empty() {
            return None;
        }
        let main = Node {
            id: graph
                .nodes
                .iter()
                .map(|node| node.id)
                .max()?
                .checked_add(1)?,
            ..Self::default().nodes.remove(0)
        };
        graph.nodes.push(main);
        graph.repair().ok()?;
        Some(graph)
    }

    /// Moves nodes to places.
    pub fn place(&mut self, places: &[(u32, [f32; 2])]) {
        for (id, place) in places {
            if let Ok(node) = self.node_mut(*id)
                && place.iter().all(|x| x.is_finite())
            {
                node.place = *place;
            }
        }
    }

    /// Removes the wire to an input. Returns false if there was none.
    pub fn disconnect(&mut self, node: u32, input: &str) -> bool {
        let count = self.wires.len();
        self.wires
            .retain(|wire| wire.to != node || wire.input != input);
        self.wires.len() < count
    }

    /// Makes a constant or a Texture Sample into a parameter of the same value, for instances to change.
    pub fn make_parameter(&mut self, id: u32) -> Result<(), String> {
        let node = self.node_mut(id)?;
        let kind = node.kind.as_parameter();
        let kind =
            kind.ok_or("Only a constant, a color or a Texture Sample can become a parameter.")?;
        let value = node.get("value");
        node.kind = kind;
        // A name that it has already stays.
        let label = std::mem::take(&mut node.label);
        let name = if label.is_empty() {
            node.title()
        } else {
            label
        };
        if kind == Kind::ScalarParameter {
            let number = value.number();
            for (id, number) in [("least", number.min(0.0)), ("most", number.max(1.0))] {
                node.settings.insert(id.into(), Value::Number(number));
            }
        }
        let name = self.free_name(kind.class(), &name, Some(id));
        self.set(id, "name", Value::Text(name))
    }

    /// Gives a node a name. Without one, it is called what it is again.
    pub fn rename(&mut self, id: u32, name: &str) -> Result<(), String> {
        let node = self.node_mut(id)?;
        let name = name.trim();
        match node.kind {
            Kind::Material => Err("The Material node has no name of its own.".into()),
            Kind::Comment => self.set(id, "text", Value::Text(name.into())),
            kind if kind.names_itself() => self.set(id, "name", Value::Text(name.into())),
            kind => {
                node.label = match name == kind.info().name {
                    true => String::new(),
                    false => name.into(),
                };
                Ok(())
            }
        }
    }

    /// Writes something above a node, or nothing.
    pub fn write_note(&mut self, id: u32, note: &str) -> Result<(), String> {
        self.node_mut(id)?.note = note.trim().into();
        Ok(())
    }

    /// Lets a wire go through a new node, which is in the middle of `at`.
    pub fn reroute(&mut self, to: u32, input: &str, at: [f32; 2]) -> Result<u32, String> {
        let wire = self.wire_to(to, input).cloned();
        let wire = wire.ok_or("There is no connection.")?;
        let size = crate::graph_ui::REROUTE;
        let node = self.add(Kind::Reroute, [at[0] - size.x / 2.0, at[1] - size.y / 2.0])?;
        self.connect(wire.from, &wire.output, node, "input")?;
        self.connect(node, "out", to, input)?;
        Ok(node)
    }

    /// The same nodes, with the values of an instance in its parameters.
    pub fn with_values(&self, values: &BTreeMap<&str, &Value>) -> Self {
        let mut graph = self.clone();
        for node in &mut graph.nodes {
            if let Some(setting) = node.kind.parameter()
                && let Some(value) = values.get(node.title().as_str())
                && value.fits(&node.get(setting))
            {
                node.settings.insert(setting.into(), (*value).clone());
            }
        }
        graph
    }

    /// Only the nodes that move the surface, if any do and there is no error.
    pub fn displacing(&self) -> Option<Self> {
        if self.linked.flat.is_some() {
            return self.real().displacing();
        }
        let main = self.main().id;
        self.wire_to(main, "displacement")?;
        if self.displacement.height == 0.0 {
            return None;
        }
        let mut builder = Builder::new(self);
        builder.input(self.main(), self.main().kind.info().input("displacement")?)?;
        let mut used = builder.used;
        used.push(main);
        let mut part = self.part(&used);
        part.wires
            .retain(|wire| wire.to != main || wire.input == "displacement");
        part.displacement = self.displacement;
        Some(part)
    }

    /// Why an input of the Material node changes nothing, because of how the material is set.
    pub fn why_idle(&self, input: &str) -> Option<String> {
        use Shading::{ClearCoat, Cloth, Foliage, Hair, Subsurface, Unlit};
        let blends = |known: &[Blend]| {
            let names: Vec<_> = known.iter().map(|blend| blend.name()).collect();
            let text = format!("Blend Mode is {}", names.join(" or "));
            (!known.contains(&self.blend)).then_some(text)
        };
        let only = |known: &[Shading]| {
            let names: Vec<_> = known.iter().map(|shading| shading.name()).collect();
            let text = format!("Shading Model is {}", names.join(" or "));
            (!known.contains(&self.shading)).then_some(text)
        };
        let lit = || (self.shading == Unlit).then(|| "Shading Model isn't Unlit".into());
        match input {
            "opacity_mask" => blends(&[Blend::Masked]),
            "opacity" => blends(&[Blend::Translucent, Blend::Additive]),
            "refraction" | "transmittance" => blends(&[Blend::Translucent]),
            "subsurface_color" | "subsurface" => {
                only(&[Subsurface, Foliage]).or_else(|| blends(&[Blend::Opaque, Blend::Masked]))
            }
            "clear_coat" | "clear_coat_roughness" => only(&[ClearCoat]),
            "fuzz_color" | "cloth" => only(&[Cloth]),
            "scatter" | "backlit" => {
                only(&[Hair]).or_else(|| blends(&[Blend::Opaque, Blend::Masked]))
            }
            "metallic" | "anisotropy" if self.shading == Hair => {
                Some("Shading Model isn't Hair".into())
            }
            "emissive_color" | "displacement" => None,
            _ => lit(),
        }
    }

    /// How much light shines through, and how far it gets inside in millimeters, as it counts.
    pub fn inside(&self) -> (f32, f32) {
        match self.shading {
            _ if self.blend.is_see_through() => (0.0, 0.0),
            Shading::Foliage => (self.translucent, 0.0),
            Shading::Subsurface => (0.0, self.subsurface),
            _ => (0.0, 0.0),
        }
    }

    /// Changes how light acts on it. What that needs gets a usual value if it has none.
    pub fn shade(&mut self, shading: Shading) {
        self.shading = shading;
        // What is left of another choice would count again with `let_in`, or with the file.
        if shading != Shading::Foliage {
            self.translucent = 0.0;
        }
        if shading != Shading::Subsurface {
            self.subsurface = 0.0;
        }
        if shading == Shading::Foliage && self.translucent == 0.0 {
            self.translucent = 0.4;
        }
        if shading == Shading::Subsurface && self.subsurface == 0.0 {
            self.subsurface = 4.0;
        }
    }

    /// Changes how much light gets through or inside, and with it the shading that this needs.
    pub fn let_in(&mut self, translucent: f32, subsurface: f32) {
        (self.translucent, self.subsurface) = (translucent, subsurface);
        let is_inside = matches!(self.shading, Shading::Foliage | Shading::Subsurface);
        if is_inside || self.shading == Shading::DefaultLit {
            // As it was before there was a choice: with both, nothing shines through.
            self.shading = match (translucent > 0.0, subsurface > 0.0) {
                (_, true) => Shading::Subsurface,
                (true, false) => Shading::Foliage,
                (false, false) => Shading::DefaultLit,
            };
        }
    }

    /// Whether the G-buffer needs more than usual for it.
    /// True if it can look different where images lie on the surface another way, without reading where.
    fn turns_with_images(&self) -> bool {
        let main = self.main();
        let is_set =
            |id: &str| main.settings.contains_key(id) || self.wire_to(main.id, id).is_some();
        // Hair and brushed metal shine along their images.
        self.shading == Shading::Hair
            || is_set("anisotropy")
            || is_set("normal") && !self.has_even_normal(main.id, "normal", &mut HashSet::new())
    }

    /// True if the bumps that arrive at an input are those of images in the scene, or have no side.
    fn has_even_normal(&self, node: u32, input: &str, seen: &mut HashSet<u32>) -> bool {
        let Some(from) = self
            .wire_to(node, input)
            .and_then(|wire| self.node(wire.from))
        else {
            return self
                .node(node)
                .is_some_and(|node| !node.settings.contains_key(input));
        };
        if !seen.insert(from.id) {
            return true;
        }
        let mut all = |inputs: &[&str]| {
            inputs
                .iter()
                .all(|input| self.has_even_normal(from.id, input, seen))
        };
        match from.kind {
            Kind::WorldAlignedTexture => true,
            Kind::Constant3Vector => {
                let [x, y, _] = from.get("value").color();
                x == y
            }
            Kind::Lerp | Kind::Add | Kind::Multiply => all(&["a", "b"]),
            Kind::BlendNormals | Kind::BlendAngleCorrectedNormals => all(&["base", "detail"]),
            Kind::NormalStrength => all(&["normal"]),
            _ => false,
        }
    }

    fn has_traits(&self) -> bool {
        let main = self.main();
        let differs = |id: &str| {
            let is_set = main.settings.contains_key(id);
            self.why_idle(id).is_none() && (is_set || self.wire_to(main.id, id).is_some())
        };
        let coats = matches!(
            self.shading,
            Shading::ClearCoat | Shading::Cloth | Shading::Hair
        );
        // Less than the usual specular has room elsewhere.
        let shines = self.wire_to(main.id, "specular").is_some() && differs("specular")
            || differs("specular") && main.get("specular").number() > 0.5;
        let more = ["anisotropy", "ambient_occlusion", "subsurface_color"];
        coats || shines || more.into_iter().any(differs)
    }

    /// Repairs what a file says, or tells what is wrong with it.
    pub fn repair(&mut self) -> Result<(), String> {
        let mut ids = HashSet::new();
        if !self.nodes.iter().all(|node| ids.insert(node.id)) {
            return Err("two nodes have the same id".into());
        }
        let mains = self.nodes.iter();
        if mains.filter(|node| node.kind == Kind::Material).count() != 1 {
            return Err("it doesn't have exactly one Material node".into());
        }
        if !self.clip.is_finite()
            || !self
                .nodes
                .iter()
                .all(|n| n.place.iter().all(|x| x.is_finite()))
        {
            return Err("it has a number that is too large".into());
        }
        self.displacement = self.displacement.limited();
        if self.shading == Shading::DefaultLit && (self.translucent > 0.0 || self.subsurface > 0.0)
        {
            // From before there was a choice.
            self.let_in(self.translucent, self.subsurface);
        }
        for node in &mut self.nodes {
            let info = node.kind.info();
            node.settings.retain(|id, value| {
                let usual = info.usual(id);
                usual.is_some_and(|usual| value.fits(&usual.value()))
            });
        }
        let known = |id| self.nodes.iter().find(|node| node.id == id);
        let mut inputs = HashSet::new();
        self.wires.retain(|wire| {
            let from = known(wire.from).and_then(|node| node.kind.info().output(&wire.output));
            let to = known(wire.to).and_then(|node| node.kind.info().input(&wire.input));
            from.is_some() && to.is_some() && inputs.insert((wire.to, wire.input.clone()))
        });
        if !std::mem::replace(&mut self.roomy, true) {
            crate::graph_ui::give_room(self);
        }
        Ok(())
    }

    /// The parameters that change the material, in the order of their groups, their Sort Priority and
    /// their names.
    pub fn parameters(&self) -> Vec<&Node> {
        let graph = self.real();
        let used = graph.compile(None).used;
        let nodes = graph.nodes.iter();
        let mut found: Vec<_> = nodes
            .filter(|node| node.kind.is_parameter() && used.contains(&node.id))
            .collect();
        found.sort_by_key(|node| {
            let group = node.get("group").text().to_owned();
            let priority = (node.get("priority").number() * 1000.0) as i64;
            (group.is_empty(), group, priority, node.title())
        });
        // A function that is used twice still has the same parameters.
        let mut names = HashSet::new();
        found.retain(|node| names.insert(node.title()));
        found
    }

    /// Looks at every node, also those that don't reach the main node.
    pub fn check(&self) -> Checked {
        let flat = self.flat();
        let graph = &flat.graph;
        let mut builder = Builder::new(graph);
        // What is in functions is only looked at as far as it is used.
        let results = flat.results.values().filter_map(|(id, _)| graph.node(*id));
        let own = graph.nodes.iter();
        let own = own.filter(|node| !flat.owners.contains_key(&node.id));
        for node in own.chain(results) {
            if !matches!(node.kind, Kind::Material | Kind::Comment) {
                builder.visit(node);
            }
        }
        let main = graph.main();
        for input in main.kind.info().inputs {
            if graph.wire_to(main.id, input.id).is_some() {
                builder.input(main, input);
            }
        }
        let mut widths = builder.widths();
        for ((node, output), (from, own)) in &flat.results {
            let known = self.node(*node).map(|node| node.kind.info());
            let output = known.and_then(|info| info.output(output));
            let width = width_in(&widths, *from, own);
            if let (Some(output), Some(width)) = (output, width) {
                widths.insert((*node, output.id), width);
            }
        }
        let mut problems = builder.problems;
        flat.show(&mut problems, self);
        Checked { problems, widths }
    }

    /// Makes shader code. With `shown`, the material is the plain first output of that node.
    pub fn compile(&self, shown: Option<u32>) -> Compiled {
        let flat = self.flat();
        let shown = shown.map(|id| {
            let output = self.node(id).and_then(|node| node.outputs().next());
            let output = output.map_or("out", |(output, _)| output.id);
            let own = (id, output.to_string());
            flat.results.get(&own).cloned().unwrap_or(own)
        });
        let mut compiled = flat.graph.compile_plain(shown, &flat.owners);
        flat.show(&mut compiled.problems, self);
        compiled
    }

    /// For a function that has nothing in its Material node yet: what gives its first result.
    fn first_result(&self) -> Option<(u32, String)> {
        let main = self.main().id;
        if self.wires.iter().any(|wire| wire.to == main) {
            return None;
        }
        let results = self.nodes.iter();
        let results = results.filter(|node| node.kind == Kind::FunctionOutput);
        let first = results.min_by(|a, b| {
            let number = |node: &Node| node.get("number").number();
            number(a).total_cmp(&number(b))
        })?;
        let wire = self.wire_to(first.id, "input")?;
        Some((wire.from, wire.output.clone()))
    }

    /// The same for a graph without functions. `owners` has the nodes that come from some.
    fn compile_plain(&self, shown: Option<(u32, String)>, owners: &HashMap<u32, u32>) -> Compiled {
        let mut builder = Builder::new(self);
        let main = self.main();
        let mut results = Vec::new();
        let shown = shown.or_else(|| self.first_result());
        let shown = shown.and_then(|(id, output)| Some((self.node(id)?, output)));
        if let Some((node, output)) = &shown {
            if let Some(found) = builder.visit(node) {
                let mut outputs = node.kind.info().outputs.iter();
                let index = outputs.position(|known| known.id == *output);
                let found = found.output(node, index.unwrap_or(0));
                results.push(("shown", found.cast(3)));
            }
        } else {
            for input in main.kind.info().inputs {
                if input.id == "displacement" {
                    continue;
                }
                let is_idle = self.why_idle(input.id).is_some();
                if is_idle && self.wire_to(main.id, input.id).is_none() {
                    continue;
                }
                if let Some(found) = builder.input(main, input) {
                    results.push((input.id, found));
                }
            }
            self.check_displacement(&mut builder);
        }
        for node in self.nodes.iter().filter(|n| n.kind == Kind::FunctionOutput) {
            let mut own = Builder::new(self);
            own.visit(node);
            let problems = own.problems.into_iter();
            builder.problems.extend(problems);
            let used: Vec<_> = own.used.into_iter().collect();
            let used = used.into_iter().filter(|id| !builder.used.contains(id));
            let used: Vec<_> = used.collect();
            builder.used.extend(used);
        }
        let mut names = HashSet::new();
        for id in &builder.used {
            let node = self.node(*id).expect("only known nodes are used");
            let is_own = node.kind.is_parameter() && !owners.contains_key(id);
            if is_own && !names.insert(node.title()) {
                builder.problems.push(Problem {
                    node: *id,
                    text: format!(
                        "Two parameters are called {}. Give each its own name.",
                        node.title()
                    ),
                    is_error: true,
                });
            }
        }
        for input in main.kind.info().inputs {
            if self.wire_to(main.id, input.id).is_some()
                && let Some(when) = self.why_idle(input.id)
            {
                let text = format!(
                    "{} only counts if {when}. Choose that in Details.",
                    input.name
                );
                builder.problems.push(Problem {
                    node: main.id,
                    text,
                    is_error: false,
                });
            }
        }
        if builder.slots.len() > MOST_VALUES {
            builder.error(
                main,
                "This graph has too many values for one material.".into(),
            );
        }
        let masked = self.blend == Blend::Masked && shown.is_none();
        let see_through = self.blend.is_see_through() && shown.is_none();
        let is_right = !builder.problems.iter().any(|problem| problem.is_error);
        let code = if is_right {
            let traits = shown.is_none() && self.has_traits();
            builder.code(
                &results,
                masked,
                traits,
                shown.as_ref().map(|(node, _)| node.id),
            )
        } else {
            String::new()
        };
        Compiled {
            placed: !self.turns_with_images()
                && !["p.uv", "_tangents(", "_on_image(", "_world("]
                    .iter()
                    .any(|name| code.contains(name)),
            code,
            slots: builder.slots,
            masked,
            // What is see-through is drawn later, so the G-buffer doesn't need this for it.
            glows: !see_through
                && (self.wire_to(main.id, "emissive_color").is_some()
                    || main.get("emissive_color").color() != [0.0; 3]),
            hair: self.shading == Shading::Hair && !see_through,
            traits: !see_through && shown.is_none() && self.has_traits(),
            see_through,
            two_sided: self.two_sided,
            changes: builder.changes,
            used: builder.used,
            problems: builder.problems,
        }
    }
}

impl Graph {
    /// Displacement is no part of the shader: displacement.rs moves the points of the mesh. But its
    /// nodes count, and so does what is wrong with them.
    fn check_displacement(&self, builder: &mut Builder) {
        let main = self.main();
        if self.wire_to(main.id, "displacement").is_none() {
            return;
        }
        let input = main.kind.info().input("displacement");
        let mut own = Builder {
            images: std::mem::take(&mut builder.images),
            ..Builder::new(self)
        };
        own.input(main, input.expect("the Material node has it"));
        builder.images = own.images;
        for problem in own.problems {
            if !builder.problems.contains(&problem) {
                builder.problems.push(problem);
            }
        }
        const STILL: [Kind; 14] = [
            Kind::Time,
            Kind::Fresnel,
            Kind::CameraVector,
            Kind::CameraPosition,
            Kind::CameraDirection,
            Kind::ReflectionVector,
            Kind::FuzzyShading,
            Kind::ScreenPosition,
            Kind::ViewSize,
            Kind::PixelDepth,
            Kind::SceneDepth,
            Kind::SceneColor,
            Kind::DepthFade,
            Kind::BumpOffset,
        ];
        let still = own.used.iter().filter_map(|id| self.node(*id));
        let moves = |node: &&Node| {
            let input = match node.kind {
                Kind::Panner => Some("time"),
                Kind::Flipbook => Some("phase"),
                _ => None,
            };
            let runs = input.is_some_and(|input| self.wire_to(node.id, input).is_none());
            let turns = matches!(node.kind, Kind::Transform | Kind::TransformPosition)
                && ["from", "to"]
                    .iter()
                    .any(|id| node.get(id).text() == "Camera");
            runs || turns || STILL.contains(&node.kind)
        };
        if let Some(node) = { still }.find(moves) {
            builder.problems.push(Problem {
                node: node.id,
                text: format!(
                    "{}: Displacement doesn't follow the time or the camera, so this stands still \
                     there.",
                    node.title()
                ),
                is_error: false,
            });
        }
        for id in own.used {
            if !builder.used.contains(&id) {
                builder.used.push(id);
            }
        }
    }
}

/// What is wrong in a graph, and how many values each output gives.
pub struct Checked {
    pub problems: Vec<Problem>,
    widths: HashMap<(u32, &'static str), u8>,
}

impl Checked {
    pub fn width(&self, node: u32, output: &str) -> u8 {
        width_in(&self.widths, node, output).unwrap_or(1)
    }
}

fn width_in<'a>(widths: &HashMap<(u32, &'a str), u8>, node: u32, output: &'a str) -> Option<u8> {
    widths.get(&(node, output)).copied()
}

/// A value that the code reads from outside: a setting of a node.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Slot {
    pub node: u32,
    pub setting: &'static str,
}

/// A graph as shader code.
pub struct Compiled {
    /// Functions whose names have `#` where the number of the graph goes. Empty if there is an
    /// error.
    pub code: String,
    pub slots: Vec<Slot>,
    pub masked: bool,
    /// What is behind it can be seen.
    pub see_through: bool,
    /// The back of it is seen too.
    pub two_sided: bool,
    /// It has an emissive color.
    pub glows: bool,
    /// It has something that only few materials have, such as clear varnish: see `pack_traits` in
    /// common.wgsl.
    pub traits: bool,
    /// Light acts on it as on hair.
    pub hair: bool,
    /// It doesn't matter how images lie on the surface, only where in the scene it is: see apart.rs.
    pub placed: bool,
    /// It looks different as time passes.
    pub changes: bool,
    pub used: Vec<u32>,
    pub problems: Vec<Problem>,
}

/// About how much work the code of a material is for each pixel.
pub struct Cost {
    /// Operators and functions in it.
    pub steps: usize,
    /// How often it reads an image.
    pub reads: usize,
}

impl Compiled {
    pub fn cost(&self) -> Cost {
        let (mut steps, mut reads) = (0, 0);
        for line in self.code.lines().filter(|line| !line.contains("fn ")) {
            let words = line.split_whitespace();
            steps += words
                .filter(|word| ["+", "-", "*", "/", ">", "<", "=="].contains(word))
                .count();
            // What is in front of each bracket, such as the name of a function.
            let mut parts: Vec<_> = line.split('(').collect();
            parts.pop();
            for part in parts {
                let end = part.rsplit(|letter: char| !letter.is_alphanumeric() && letter != '_');
                let name = end.into_iter().next().unwrap_or_default();
                match name {
                    "graph_image" => reads += 1,
                    // From three sides.
                    "graph_world_image" => reads += 3,
                    name if name.is_empty() || name.starts_with("vec") || name == "u32" => {}
                    _ => steps += 1,
                }
            }
        }
        Cost { steps, reads }
    }
}

/// A piece of code that gives `width` values.
#[derive(Clone)]
struct Part {
    width: u8,
    code: String,
    /// It depends on an image.
    has_image: bool,
}

impl Part {
    fn new(width: u8, code: impl Into<String>) -> Self {
        Self {
            width,
            code: code.into(),
            has_image: false,
        }
    }

    /// One value becomes many alike. Of too many, the first ones stay.
    fn cast(self, width: u8) -> Self {
        let code = match self.width {
            own if own == width => return self,
            1 => format!("vec{width}f({})", self.code),
            own if own > width => format!("{}.{}", self.code, &"xyzw"[..width as usize]),
            _ => format!("vec3f({}, 0.0)", self.code),
        };
        Self {
            width,
            code,
            has_image: self.has_image,
        }
    }

    fn output(&self, node: &Node, index: usize) -> Self {
        let output = &node.kind.info().outputs[index];
        match output.width {
            Width::Exactly(width) if !output.part.is_empty() => Self {
                width,
                code: format!("{}.{}", self.code, output.part),
                has_image: self.has_image,
            },
            _ => self.clone(),
        }
    }
}

/// The code of one node.
struct Line {
    node: u32,
    code: String,
    has_image: bool,
}

/// Something to divide by.
fn not_zero(part: &Part) -> String {
    let [zero, small] = ["0.0", "1e-6"].map(|text| Part::new(1, text).cast(part.width).code);
    format!("select({0}, {small}, {0} == {zero})", part.code)
}

struct Builder<'a> {
    graph: &'a Graph,
    lines: Vec<Line>,
    /// Functions that say where images are read, to know how far that moves within a pixel.
    places: Vec<String>,
    known: HashMap<u32, Option<Part>>,
    /// The nodes that are being looked at, to find loops.
    open: Vec<u32>,
    slots: Vec<Slot>,
    images: Vec<u32>,
    used: Vec<u32>,
    problems: Vec<Problem>,
    changes: bool,
    /// How many functions of `place_function` this is in.
    deep: u8,
}

impl Line {
    fn text(&self) -> String {
        format!("let n{} = {};", self.node, self.code)
    }
}

impl<'a> Builder<'a> {
    fn new(graph: &'a Graph) -> Self {
        Self {
            graph,
            lines: Vec::new(),
            places: Vec::new(),
            known: HashMap::new(),
            open: Vec::new(),
            slots: Vec::new(),
            images: Vec::new(),
            used: Vec::new(),
            problems: Vec::new(),
            changes: false,
            deep: 0,
        }
    }

    fn error(&mut self, node: &Node, text: String) {
        let problem = Problem {
            node: node.id,
            text,
            is_error: true,
        };
        if !self.problems.contains(&problem) {
            self.problems.push(problem);
        }
    }

    fn widths(&self) -> HashMap<(u32, &'static str), u8> {
        let mut widths = HashMap::new();
        for node in &self.graph.nodes {
            for (index, output) in node.kind.info().outputs.iter().enumerate() {
                let width = match (self.known.get(&node.id), output.width) {
                    (_, Width::Exactly(width)) => width,
                    (Some(Some(part)), _) => part.output(node, index).width,
                    _ => 1,
                };
                widths.insert((node.id, output.id), width);
            }
        }
        widths
    }

    /// Reads a setting from outside the code.
    fn slot(&mut self, node: &Node, setting: &'static str) -> Part {
        let slot = Slot {
            node: node.id,
            setting,
        };
        let known = self.slots.iter().position(|known| *known == slot);
        let index = known.unwrap_or_else(|| {
            self.slots.push(slot);
            self.slots.len() - 1
        });
        // The first place says where the material is cut out.
        let place = index + 1;
        match node.get(setting) {
            Value::Color(_) => Part::new(3, format!("parameters[v + {place}u].xyz")),
            _ => Part::new(1, format!("parameters[v + {place}u].x")),
        }
    }

    fn input(&mut self, node: &'a Node, input: &'static Input) -> Option<Part> {
        let found = if let Some(wire) = self.graph.wire_to(node.id, input.id) {
            let source = self.graph.node(wire.from)?;
            let outputs = source.kind.info().outputs;
            let index = outputs.iter().position(|o| o.id == wire.output)?;
            self.visit(source)?.output(source, index)
        } else if let Some(free) = input.free {
            self.changes |= free == Free::Time;
            match free {
                Free::Uv => Part::new(2, "p.uv"),
                Free::Position => Part::new(3, "p.position"),
                Free::Time => Part::new(1, "p.time"),
                Free::Flat => Part::new(3, "vec3f(0.0, 0.0, 1.0)"),
                Free::Facing => Part::new(3, "p.normal"),
                Free::Up => Part::new(3, "vec3f(0.0, 1.0, 0.0)"),
                Free::Middle => Part::new(3, "graph_middle(p)"),
                Free::Nothing => Part::new(1, "0.0"),
            }
        } else if node.kind.info().usual(input.id).is_some() {
            self.slot(node, input.id)
        } else {
            let text = format!("{}: {} has no connection.", node.title(), input.name);
            self.error(node, text);
            return None;
        };
        let Width::Exactly(width) = input.width else {
            return Some(found);
        };
        if found.width == width || found.width == 1 || (width, found.width) == (3, 4) {
            return Some(found.cast(width));
        }
        let what = WORDS[found.width as usize].split(' ').next().unwrap_or("");
        let help = match width {
            1 => "Connect a single channel such as R, or add a Component Mask.",
            2 => "Add a Component Mask with R and G ticked.",
            _ => "Use Append to add the missing ones.",
        };
        let takes = WORDS[width as usize];
        let text = format!(
            "{} takes {takes}, but this gives {what}. {help}",
            input.name
        );
        self.error(node, text);
        None
    }

    fn visit(&mut self, node: &'a Node) -> Option<Part> {
        if let Some(known) = self.known.get(&node.id) {
            return known.clone();
        }
        if self.open.contains(&node.id) {
            self.error(node, format!("{} is part of a loop.", node.title()));
            return None;
        }
        self.open.push(node.id);
        self.used.push(node.id);
        let part = self.build(node);
        self.open.pop();
        self.known.insert(node.id, part.clone());
        part
    }

    fn build(&mut self, node: &'a Node) -> Option<Part> {
        let info = node.kind.info();
        let mut inputs = Vec::new();
        // All of them, so that every problem is found at once.
        for input in info.inputs {
            inputs.push(self.input(node, input));
        }
        let mut inputs: Vec<Part> = inputs.into_iter().collect::<Option<_>>()?;
        let is_same = |index: usize| info.inputs[index].width == Width::Same;
        if info.inputs.iter().any(|input| input.width == Width::Same) {
            let of_same = |(index, _): &(usize, &Part)| is_same(*index);
            let same = || inputs.iter().enumerate().filter(of_same);
            let most = same().map(|(_, part)| part.width).max().unwrap_or(1);
            let wrong = |(_, part): &(usize, &Part)| part.width != 1 && part.width != most;
            if let Some((b, _)) = same().find(wrong) {
                let (a, _) = same().find(|(_, part)| part.width == most)?;
                let (a, b) = (a.min(b), a.max(b));
                let what = |index: usize| {
                    let width = WORDS[inputs[index].width as usize];
                    format!("{width} in {}", info.inputs[index].name)
                };
                let text = format!(
                    "{} can't combine {} with {}. Both need the same number, or one of them a \
                     single value.",
                    info.name,
                    what(a),
                    what(b)
                );
                self.error(node, text);
                return None;
            }
            let inputs_now = inputs.into_iter().enumerate();
            let cast = inputs_now.map(|(index, part)| match is_same(index) {
                true => part.cast(most),
                false => part,
            });
            inputs = cast.collect();
        }
        let has_image = node.kind.has_image() || inputs.iter().any(|part| part.has_image);
        let part = self.formula(node, &inputs)?;
        let name = format!("n{}", node.id);
        self.lines.push(Line {
            node: node.id,
            code: part.code,
            has_image,
        });
        Some(Part {
            width: part.width,
            code: name,
            has_image,
        })
    }

    fn formula(&mut self, node: &'a Node, inputs: &[Part]) -> Option<Part> {
        let code = |index: usize| inputs[index].code.as_str();
        let width = inputs.first().map_or(1, |part| part.width);
        Some(match node.kind {
            Kind::Material | Kind::Comment => return None,
            Kind::Constant
            | Kind::Constant3Vector
            | Kind::ScalarParameter
            | Kind::VectorParameter => self.slot(node, "value"),
            Kind::Constant2Vector => {
                let (x, y) = (self.slot(node, "x"), self.slot(node, "y"));
                Part::new(2, format!("vec2f({}, {})", x.code, y.code))
            }
            Kind::SwitchParameter => {
                let on = self.slot(node, "value").code;
                Part::new(
                    width,
                    format!("select({}, {}, {on} > 0.5)", code(1), code(0)),
                )
            }
            Kind::TextureSample | Kind::TextureParameter => return self.image(node, &inputs[0]),
            Kind::WorldAlignedTexture => return self.world_image(node, &inputs[0]),
            Kind::WorldPosition => Part::new(3, "p.position"),
            Kind::Slope => {
                let text = "acos(saturate(abs(p.normal.y))) * (2.0 / PI)";
                Part::new(1, text)
            }
            Kind::SmoothStep => {
                // Also if both ends are the same.
                let (low, high) = (code(0), code(1));
                let text = format!("graph_smooth_step({low}, {high}, {})", code(2));
                Part::new(1, text)
            }
            Kind::HeightBlend => {
                let sharp = self.slot(node, "sharpness").code;
                let inputs = [0, 1, 2].map(code).join(", ");
                Part::new(1, format!("graph_height_blend({inputs}, {sharp})"))
            }
            Kind::TextureCoordinate => {
                let (u, v) = (self.slot(node, "u_tiling"), self.slot(node, "v_tiling"));
                Part::new(2, format!("p.uv * vec2f({}, {})", u.code, v.code))
            }
            Kind::Panner => {
                let (x, y) = (self.slot(node, "speed_x"), self.slot(node, "speed_y"));
                let speed = format!("vec2f({}, {})", x.code, y.code);
                Part::new(2, format!("{} + {} * {speed}", code(0), code(1)))
            }
            Kind::Rotator => {
                let (x, y) = (self.slot(node, "center_x"), self.slot(node, "center_y"));
                let center = format!("vec2f({}, {})", x.code, y.code);
                let text = format!("graph_turned({}, {}, {center})", code(0), code(1));
                Part::new(2, text)
            }
            Kind::VertexNormal => Part::new(3, "p.normal"),
            Kind::CameraVector => Part::new(3, "p.view"),
            Kind::Reroute | Kind::NamedReroute | Kind::FunctionOutput => inputs[0].clone(),
            Kind::NamedRerouteUsage => {
                let text = match node.title().as_str() {
                    "" => "Choose which Named Reroute this is.".into(),
                    name => format!("No Named Reroute is called {name}."),
                };
                self.error(node, text);
                return None;
            }
            Kind::MaterialFunction => {
                let text = match &node.call {
                    None => "Choose a function for this node in Details.".into(),
                    Some(call) if call.name.is_empty() => format!(
                        "A function can't use itself, or have more than {MOST_NODES} nodes in it."
                    ),
                    Some(call) => {
                        format!("Nothing is connected to that result in {}.", call.name)
                    }
                };
                self.error(node, text);
                return None;
            }
            Kind::FunctionInput => {
                let width = node.choice("type") as u8 + 1;
                if self.graph.wire_to(node.id, "preview").is_none() {
                    let ids = ["x", "y", "z", "w"].into_iter().take(width.into());
                    let parts: Vec<_> = ids.map(|id| self.slot(node, id).code).collect();
                    return Some(match width {
                        1 => Part::new(1, parts[0].clone()),
                        _ => Part::new(width, format!("vec{width}f({})", parts.join(", "))),
                    });
                }
                let found = inputs[0].clone();
                match (found.width, width) {
                    (own, width) if own == width || own == 1 || (own, width) == (4, 3) => {
                        found.cast(width)
                    }
                    // A color is opaque.
                    (3, 4) => Part::new(4, format!("vec4f({}, 1.0)", found.code)),
                    (own, _) => {
                        let text = format!(
                            "{} takes {}, but this gives {}.",
                            node.title(),
                            WORDS[usize::from(width)],
                            WORDS[usize::from(own)],
                        );
                        self.error(node, text);
                        return None;
                    }
                }
            }
            Kind::Subtract => Part::new(width, format!("{} - {}", code(0), code(1))),
            Kind::Divide => Part::new(width, format!("{} / {}", code(0), not_zero(&inputs[1]))),
            Kind::Modulo => {
                let (a, b) = (code(0), not_zero(&inputs[1]));
                Part::new(width, format!("{a} - {b} * floor({a} / {b})"))
            }
            Kind::Min => Part::new(width, format!("min({}, {})", code(0), code(1))),
            Kind::Max => Part::new(width, format!("max({}, {})", code(0), code(1))),
            Kind::Saturate => Part::new(width, format!("saturate({})", code(0))),
            Kind::Abs => Part::new(width, format!("abs({})", code(0))),
            Kind::Floor => Part::new(width, format!("floor({})", code(0))),
            Kind::Ceil => Part::new(width, format!("ceil({})", code(0))),
            Kind::Frac => Part::new(width, format!("fract({})", code(0))),
            Kind::SquareRoot => {
                let zero = Part::new(1, "0.0").cast(width).code;
                Part::new(width, format!("sqrt(max({}, {zero}))", code(0)))
            }
            Kind::Sine | Kind::Cosine => {
                let name = if node.kind == Kind::Sine {
                    "sin"
                } else {
                    "cos"
                };
                let period = self.slot(node, "period").code;
                let text = format!("{name}({} * (2.0 * PI / max({period}, 1e-4)))", code(0));
                Part::new(width, text)
            }
            Kind::If => {
                let (a, b) = (code(0), code(1));
                let text = format!(
                    "select(select({}, {}, abs({a} - {b}) <= 1e-5), {}, {a} - {b} > 1e-5)",
                    code(4),
                    code(3),
                    code(2)
                );
                Part::new(inputs[2].width, text)
            }
            Kind::Desaturation => {
                let gray = format!("vec3f(dot({}, vec3f(0.2126, 0.7152, 0.0722)))", code(0));
                Part::new(3, format!("mix({}, {gray}, {})", code(0), code(1)))
            }
            Kind::HueShift => Part::new(3, format!("graph_hue({}, {})", code(0), code(1))),
            Kind::Normalize => {
                let text = format!("{0} / max(length({0}), 1e-6)", code(0));
                Part::new(width, text)
            }
            Kind::DotProduct if width == 1 => Part::new(1, format!("{} * {}", code(0), code(1))),
            Kind::DotProduct => Part::new(1, format!("dot({}, {})", code(0), code(1))),
            Kind::CrossProduct => Part::new(3, format!("cross({}, {})", code(0), code(1))),
            Kind::Distance => Part::new(1, format!("distance({}, {})", code(0), code(1))),
            Kind::BlendNormals => {
                let (a, b) = (code(0), code(1));
                let text = format!("normalize(vec3f({a}.xy + {b}.xy, max({a}.z * {b}.z, 0.001)))");
                Part::new(3, text)
            }
            Kind::NormalStrength => {
                let (normal, strength) = (code(0), code(1));
                let text =
                    format!("normalize(vec3f({normal}.xy * {strength}, max({normal}.z, 0.001)))");
                Part::new(3, text)
            }
            Kind::Voronoi => {
                let scale = self.slot(node, "scale").code;
                Part::new(2, format!("graph_cells({} * {scale})", code(0)))
            }
            Kind::Checkerboard => {
                let scale = self.slot(node, "scale").code;
                Part::new(1, format!("graph_checker({} * {scale})", code(0)))
            }
            Kind::SphereMask => {
                let [x, y, z, radius, hard] =
                    ["x", "y", "z", "radius", "hardness"].map(|id| self.slot(node, id).code);
                let far = format!("distance({}, vec3f({x}, {y}, {z}))", code(0));
                let text = format!("graph_ball({far}, {radius}, {hard})");
                Part::new(1, text)
            }
            Kind::Multiply => Part::new(width, format!("{} * {}", code(0), code(1))),
            Kind::Add => Part::new(width, format!("{} + {}", code(0), code(1))),
            Kind::Lerp => {
                let text = format!("mix({}, {}, {})", code(0), code(1), code(2));
                Part::new(width, text)
            }
            Kind::OneMinus => Part::new(width, format!("1.0 - {}", code(0))),
            Kind::Power => {
                // The power of something below zero is not a number.
                let zero = Part::new(1, "0.0").cast(width).code;
                Part::new(width, format!("pow(max({}, {zero}), {})", code(0), code(1)))
            }
            Kind::Clamp => {
                let text = format!("min(max({}, {}), {})", code(0), code(1), code(2));
                Part::new(width, text)
            }
            Kind::ComponentMask => {
                let ids = ["r", "g", "b", "a"];
                let on: Vec<_> = (0..4)
                    .filter(|&i| node.get(ids[i]) == Value::Flag(true))
                    .collect();
                let Some(&last) = on.last() else {
                    let text = "Component Mask has no channel ticked. Tick at least one in \
                                Details.";
                    self.error(node, text.into());
                    return None;
                };
                if last >= width as usize {
                    let text = format!(
                        "Component Mask needs channel {}, but its input has only {}.",
                        ["R", "G", "B", "A"][last],
                        WORDS[width as usize]
                    );
                    self.error(node, text);
                    return None;
                }
                if width == 1 {
                    return Some(inputs[0].clone());
                }
                let parts: String = on.iter().map(|&i| &"xyzw"[i..=i]).collect();
                Part::new(on.len() as u8, format!("{}.{parts}", code(0)))
            }
            Kind::Append => {
                let sum = width + inputs[1].width;
                if sum > 4 {
                    let text = "Append would give more than four values.";
                    self.error(node, text.into());
                    return None;
                }
                Part::new(sum, format!("vec{sum}f({}, {})", code(0), code(1)))
            }
            Kind::Noise => {
                let [scale, least, most] =
                    ["scale", "output_min", "output_max"].map(|id| self.slot(node, id).code);
                // It decides how long the loop is, so it is part of the code.
                let levels = node.get("levels").number().round().clamp(1.0, 8.0) as u32;
                let noise = match code(0) {
                    "p.position" => format!(
                        "graph_seen_noise(p.position * {scale}, {levels}u, graph_pixel_step(p) * abs({scale}))"
                    ),
                    // How fast anything else changes isn't known.
                    place => format!("graph_noise({place} * {scale}, {levels}u)"),
                };
                let noise = match node.choice("function") {
                    0 => noise,
                    kind => format!(
                        "graph_gradient_noise({} * {scale}, {levels}u, {})",
                        code(0),
                        kind == 2
                    ),
                };
                Part::new(1, format!("mix({least}, {most}, {noise})"))
            }
            Kind::Fresnel => {
                let edge = format!("1.0 - saturate(dot({}, p.view))", code(2));
                let power = format!("pow({edge}, max({}, 0.001))", code(0));
                Part::new(1, format!("mix({power}, 1.0, {})", code(1)))
            }
            Kind::Time => {
                self.changes = true;
                Part::new(1, "p.time")
            }
            Kind::Constant4Vector => {
                let (color, alpha) = (self.slot(node, "value"), self.slot(node, "alpha"));
                Part::new(4, format!("vec4f({}, {})", color.code, alpha.code))
            }
            Kind::ReflectionVector => {
                Part::new(3, format!("reflect(-p.view, normalize({}))", code(0)))
            }
            Kind::VertexTangent => Part::new(3, "graph_tangents(p)[0]"),
            Kind::TwoSidedSign => Part::new(1, "p.front"),
            Kind::CameraPosition => Part::new(3, "frame.camera_position.xyz"),
            Kind::CameraDirection => Part::new(
                3,
                "-vec3f(frame.view[0].z, frame.view[1].z, frame.view[2].z)",
            ),
            Kind::ObjectPosition => Part::new(3, "graph_middle(p)"),
            Kind::ObjectScale => Part::new(3, "graph_scale(p)"),
            Kind::ObjectOrientation => Part::new(3, "graph_up(p)"),
            Kind::PerInstanceRandom => Part::new(1, "p.random"),
            Kind::Transform | Kind::TransformPosition => {
                let (from, to) = (node.choice("from"), node.choice("to"));
                let w = match node.kind {
                    Kind::Transform => "0.0",
                    _ => "1.0",
                };
                let inner = format!("graph_to_world({}, {w}, {from}u, p)", code(0));
                Part::new(3, format!("graph_from_world({inner}, {w}, {to}u, p)"))
            }
            Kind::ScreenPosition => Part::new(2, "graph_screen(p)"),
            Kind::ViewSize => Part::new(2, "frame.size.xy"),
            Kind::PixelDepth => Part::new(1, "graph_depth(p)"),
            Kind::SceneDepth => Part::new(1, "max(p.behind, graph_depth(p))"),
            Kind::SceneColor => Part::new(3, "p.color_behind"),
            Kind::DepthFade => {
                let far = format!("(p.behind - graph_depth(p)) / max({}, 1e-4)", code(1));
                Part::new(1, format!("{} * saturate({far})", code(0)))
            }
            Kind::BumpOffset => {
                let [ratio, plane] =
                    ["height_ratio", "reference_plane"].map(|id| self.slot(node, id).code);
                let high = format!("({} - {plane}) * {ratio}", code(1));
                Part::new(2, format!("{} + graph_view_on_image(p) * {high}", code(0)))
            }
            Kind::Flipbook => {
                let [columns, rows] = ["columns", "rows"].map(|id| self.slot(node, id).code);
                let sheet = format!("vec2f({columns}, {rows})");
                Part::new(
                    2,
                    format!("graph_flipbook({}, {}, {sheet})", code(0), code(1)),
                )
            }
            Kind::TextureCrop => {
                let [left, top, right, bottom] =
                    ["left", "top", "right", "bottom"].map(|id| self.slot(node, id).code);
                let ends = format!("vec2f({left}, {top}), vec2f({right}, {bottom})");
                Part::new(2, format!("mix({ends}, fract({}))", code(0)))
            }
            Kind::Tangent => {
                let period = self.slot(node, "period").code;
                let text = format!("tan({} * (2.0 * PI / max({period}, 1e-4)))", code(0));
                Part::new(width, text)
            }
            Kind::Arcsine | Kind::Arccosine => {
                let name = match node.kind {
                    Kind::Arcsine => "asin",
                    _ => "acos",
                };
                let [low, high] = ["-1.0", "1.0"].map(|end| Part::new(1, end).cast(width).code);
                Part::new(width, format!("{name}(clamp({}, {low}, {high}))", code(0)))
            }
            Kind::Arctangent => Part::new(width, format!("atan({})", code(0))),
            Kind::Arctangent2 => Part::new(width, format!("atan2({}, {})", code(0), code(1))),
            Kind::Exponential => Part::new(width, format!("exp({})", code(0))),
            Kind::Logarithm2 | Kind::Logarithm10 => {
                let least = Part::new(1, "1e-6").cast(width).code;
                let times = match node.kind {
                    Kind::Logarithm2 => "",
                    _ => " * 0.30103",
                };
                Part::new(width, format!("log2(max({}, {least})){times}", code(0)))
            }
            Kind::Round => Part::new(width, format!("round({})", code(0))),
            Kind::Truncate => Part::new(width, format!("trunc({})", code(0))),
            Kind::Sign => Part::new(width, format!("sign({})", code(0))),
            Kind::Step => Part::new(width, format!("step({}, {})", code(0), code(1))),
            Kind::AntialiasedMask => {
                let over = format!("{} - {}", code(0), self.slot(node, "threshold").code);
                let [x, y] = ["x", "y"].map(|side| self.change(node, &inputs[0], side));
                Part::new(
                    1,
                    format!("graph_soft_step({over}, abs({}) + abs({}))", x?, y?),
                )
            }
            Kind::Ddx => Part::new(width, self.change(node, &inputs[0], "x")?),
            Kind::Ddy => Part::new(width, self.change(node, &inputs[0], "y")?),
            Kind::ConstantBiasScale => {
                let [bias, times] = ["bias", "times"].map(|id| self.slot(node, id).code);
                Part::new(width, format!("({} + {bias}) * {times}", code(0)))
            }
            Kind::Remap => {
                let [low, high, least, most] =
                    ["input_low", "input_high", "target_low", "target_high"]
                        .map(|id| self.slot(node, id));
                let size = not_zero(&Part::new(1, format!("({} - {})", high.code, low.code)));
                let mut part = format!("({} - {}) / {size}", code(0), low.code);
                if node.get("clamped") == Value::Flag(true) {
                    part = format!("saturate({part})");
                }
                let text = format!("{0} + ({1} - {0}) * ({part})", least.code, most.code);
                Part::new(width, text)
            }
            Kind::CheapContrast => {
                let more = self.slot(node, "contrast").code;
                let text = format!("saturate({} * (1.0 + 2.0 * {more}) - {more})", code(0));
                Part::new(width, text)
            }
            Kind::Blend => {
                let mode = node.choice("mode");
                let (base, over) = (code(0), code(1));
                let text = format!("graph_blend({mode}u, {base}, {over})");
                Part::new(3, format!("mix({base}, {text}, {})", code(2)))
            }
            Kind::ThreeColorBlend => {
                let (a, b, c) = (code(0), code(1), code(2));
                let first = format!("mix({a}, {b}, saturate({} * 2.0))", code(3));
                let text = format!("mix({first}, {c}, saturate({} * 2.0 - 1.0))", code(3));
                Part::new(3, text)
            }
            Kind::BlackBody => Part::new(3, format!("graph_black_body({})", code(0))),
            Kind::FuzzyShading => {
                let [dark, power, bright] = ["core_darkness", "power", "edge_brightness"]
                    .map(|id| self.slot(node, id).code);
                let inputs = format!("{}, {}, p.view", code(0), code(1));
                Part::new(
                    3,
                    format!("graph_fuzzy({inputs}, {dark}, {power}, {bright})"),
                )
            }
            Kind::SplitComponents => {
                let zeros = ", 0.0".repeat(4 - usize::from(width));
                Part::new(4, format!("vec4f({}{zeros})", code(0)))
            }
            Kind::Length => Part::new(1, format!("length({})", code(0))),
            Kind::RotateAboutAxis => {
                let inputs = [0, 1, 2, 3].map(code).join(", ");
                Part::new(3, format!("graph_turned_about({inputs})"))
            }
            Kind::BlendAngleCorrectedNormals => {
                Part::new(3, format!("graph_laid_on({}, {})", code(0), code(1)))
            }
            Kind::DeriveNormalZ => Part::new(3, format!("graph_whole_normal({})", code(0))),
            Kind::NormalFromHeight => {
                let name = self.place_function(node, &inputs[0])?;
                let depth = self.slot(node, "depth").code;
                let beside = |side| format!("{name}(graph_moved(p, {side}u), v)");
                let (right, down) = (beside(0), beside(1));
                let text = format!("graph_slope({}, {right}, {down}, {depth}, p)", code(0));
                Part::new(3, text)
            }
            Kind::VectorNoise => {
                let scale = self.slot(node, "scale").code;
                let name = match node.choice("function") {
                    0 => "graph_noises",
                    _ => "graph_randoms",
                };
                Part::new(3, format!("{name}({} * {scale})", code(0)))
            }
            Kind::Gradient => {
                let shape = node.choice("shape");
                Part::new(1, format!("graph_gradient({shape}u, {})", code(0)))
            }
            Kind::WorldAlignedBlend => {
                let [sharp, bias] = ["contrast", "bias"].map(|id| self.slot(node, id).code);
                let up = format!("normalize({}).y + {bias}", code(0));
                Part::new(1, format!("saturate(({up}) * {sharp} * 0.5 + 0.5)"))
            }
        })
    }

    /// A function that works out the first input of a node for another place.
    fn place_function(&mut self, node: &'a Node, input: &Part) -> Option<String> {
        let name = format!("graph_#_place_{}", node.id);
        // Each works out everything before it again, so the work doubles with every one in a row.
        if self.deep == MOST_DEEP {
            let text = format!(
                "{}: too many nodes in a row compare neighboring pixels, such as Normal From Height.",
                node.title()
            );
            self.error(node, text);
            return None;
        }
        let mut own = Builder {
            slots: std::mem::take(&mut self.slots),
            deep: self.deep + 1,
            ..Builder::new(self.graph)
        };
        let found = own.input(node, &node.kind.info().inputs[0]);
        // The functions that it needs are there already, because `input` needed them too.
        self.slots = own.slots;
        if found.is_none() {
            for problem in own.problems {
                if !self.problems.contains(&problem) {
                    self.problems.push(problem);
                }
            }
        }
        let lines: Vec<_> = own.lines.iter().map(Line::text).collect();
        let (width, lines) = (input.width, lines.join("\n"));
        let result = match width {
            1 => "f32".into(),
            _ => format!("vec{width}f"),
        };
        self.places.push(format!(
            "fn {name}(p: GraphPlace, v: u32) -> {result} {{\n{lines}\nreturn {};\n}}\n",
            found?.cast(width).code
        ));
        Some(name)
    }

    /// How much the first input of a node changes until the next pixel.
    fn change(&mut self, node: &'a Node, input: &Part, side: &str) -> Option<String> {
        let name = format!("graph_#_place_{}", node.id);
        if !self
            .places
            .iter()
            .any(|place| place.contains(&format!("fn {name}(")))
        {
            self.place_function(node, input)?;
        }
        Some(format!(
            "{name}(graph_beside_{side}(p), v) - {}",
            input.code
        ))
    }

    /// Counts the image of a node. Nothing if it has none, or there are too many.
    fn count_image(&mut self, node: &Node) -> Option<()> {
        let image = node.get("image").number() as u32;
        if image == 0 {
            let text = format!("{}: no image is chosen.", node.kind.info().name);
            self.error(node, text);
            return None;
        }
        if !self.images.contains(&image) {
            self.images.push(image);
        }
        if self.images.len() > MOST_IMAGES {
            let text = format!("A material can use at most {MOST_IMAGES} different images.");
            self.error(node, text);
            return None;
        }
        Some(())
    }

    fn world_image(&mut self, node: &'a Node, position: &Part) -> Option<Part> {
        self.count_image(node)?;
        let [image, size, grows_from] =
            ["image", "size", "grows_from"].map(|setting| self.slot(node, setting).code);
        let varies = node.get("vary") == Value::Flag(true);
        let text = format!(
            "graph_growing_image({}u, u32({image}), {}, {size}, {grows_from}, {varies}, p)",
            node.choice("read_as"),
            position.code
        );
        Some(Part::new(4, text))
    }

    fn image(&mut self, node: &'a Node, uv: &Part) -> Option<Part> {
        self.count_image(node)?;
        // How far the place on the image moves within a pixel decides which size is read.
        let sizes = if uv.code == "p.uv" || uv.has_image {
            "p.uv_x, p.uv_y".into()
        } else {
            let name = self.place_function(node, uv)?;
            let jumps = |id: &u32| {
                let kind = self.graph.node(*id).map(|node| node.kind);
                matches!(
                    kind,
                    Some(
                        Kind::Frac
                            | Kind::Modulo
                            | Kind::Floor
                            | Kind::Ceil
                            | Kind::Round
                            | Kind::Truncate
                            | Kind::Gradient
                            | Kind::Flipbook
                            | Kind::TextureCrop
                    )
                )
            };
            let jumps = self.used.iter().any(jumps);
            let at = |side| {
                let after = format!("{name}(graph_beside_{side}(p), v) - {}", uv.code);
                match jumps {
                    true => format!(
                        "graph_shorter({after}, {} - {name}(graph_before_{side}(p), v))",
                        uv.code
                    ),
                    false => after,
                }
            };
            format!("{}, {}", at("x"), at("y"))
        };
        let reading = node.choice("read_as");
        let number = self.slot(node, "image").code;
        Some(Part::new(
            4,
            format!(
                "graph_image({}u, u32({number}), {}, {sizes})",
                reading, uv.code
            ),
        ))
    }

    /// The number that a wire brings to an input, if no image is needed to know it.
    fn plain_number(&self, node: &Node, input: &str) -> Option<String> {
        let wire = self.graph.wire_to(node.id, input)?;
        let source = self.graph.node(wire.from)?;
        let outputs = source.kind.info().outputs;
        let index = outputs.iter().position(|output| output.id == wire.output)?;
        let part = self.known.get(&source.id)?.as_ref()?.output(source, index);
        (part.width == 1 && !part.has_image).then_some(part.code)
    }

    /// When a node uses one of its inputs, as code. Nothing if it always does, or if that is only
    /// known after reading images.
    fn uses_when(&self, node: &Node, input: &str) -> Option<String> {
        match (node.kind, input) {
            (Kind::Lerp, "a" | "b") => {
                let alpha = self.plain_number(node, "alpha").or_else(|| {
                    // It gives exactly 0 or 1 where its own alpha is that, whatever the heights are.
                    let wire = self.graph.wire_to(node.id, "alpha")?;
                    let blend = self.graph.node(wire.from)?;
                    let is_blend = blend.kind == Kind::HeightBlend;
                    is_blend
                        .then(|| self.plain_number(blend, "alpha"))
                        .flatten()
                })?;
                Some(match input {
                    "a" => format!("{alpha} < 1.0"),
                    _ => format!("{alpha} > 0.0"),
                })
            }
            (Kind::HeightBlend, "height_a" | "height_b") => {
                let alpha = self.plain_number(node, "alpha")?;
                Some(format!("{alpha} > 0.0 && {alpha} < 1.0"))
            }
            _ => None,
        }
    }

    /// The lines of a function that gives what these nodes make.
    /// Reading images takes far longer than everything else, so those that a point doesn't show are
    /// left out: rock below snow, for example.
    fn body(&self, ends: &[u32]) -> String {
        let mut out = String::new();
        for line in self.lines.iter().filter(|line| !line.has_image) {
            let _ = writeln!(out, "{}", line.text());
        }
        // For each node when others need it. `None` is always.
        let mut asked: HashMap<u32, Vec<Option<String>>> = HashMap::new();
        for node in ends {
            asked.entry(*node).or_default().push(None);
        }
        let mut sometimes = HashSet::new();
        // Backwards, so that all who ask come before the one they ask.
        for line in self.lines.iter().rev().filter(|line| line.has_image) {
            let Some(node) = self.graph.node(line.node) else {
                continue;
            };
            let reasons = asked.remove(&node.id).unwrap_or_default();
            let reasons: Option<Vec<_>> = reasons.into_iter().collect();
            let own = reasons.map(|mut reasons| {
                reasons.sort();
                reasons.dedup();
                let any = match reasons.is_empty() {
                    true => "false".into(),
                    false => format!("({})", reasons.join(") || (")),
                };
                let _ = writeln!(out, "let w{} = {any};", node.id);
                sometimes.insert(node.id);
                format!("w{}", node.id)
            });
            for input in node.kind.info().inputs {
                if let Some(wire) = self.graph.wire_to(node.id, input.id) {
                    let reasons = [own.clone(), self.uses_when(node, input.id)];
                    let reasons: Vec<_> = reasons.into_iter().flatten().collect();
                    let reason = (!reasons.is_empty()).then(|| reasons.join(" && "));
                    asked.entry(wire.from).or_default().push(reason);
                }
            }
        }
        for line in self.lines.iter().filter(|line| line.has_image) {
            let (number, code) = (line.node, &line.code);
            let node = self.graph.node(number);
            let reads = node.is_some_and(|node| node.kind.has_image());
            let _ = match reads && sometimes.contains(&number) {
                true => writeln!(
                    out,
                    "var n{number} = vec4f(0.0);\nif w{number} {{ n{number} = {code}; }}"
                ),
                false => writeln!(out, "{}", line.text()),
            };
        }
        out
    }

    fn code(
        &self,
        results: &[(&str, Part)],
        masked: bool,
        traits: bool,
        shown: Option<u32>,
    ) -> String {
        let find = |id: &str| {
            let is_used = id == "shown" || self.graph.why_idle(id).is_none();
            results.iter().find(|(known, _)| is_used && *known == id)
        };
        let mut out = self.places.concat();
        let start = |out: &mut String, name: &str, result: &str, ends: &[u32]| {
            let _ = writeln!(
                out,
                "fn graph_#{name}(p: GraphPlace, v: u32) -> {result} {{"
            );
            *out += &self.body(ends);
        };
        let main = self.graph.main().id;
        let end = |input| self.graph.wire_to(main, input).map(|wire| wire.from);
        let inputs = results
            .iter()
            .filter(|(id, _)| *id != "opacity_mask" && find(id).is_some());
        let ends = inputs.filter_map(|(id, _)| end(id)).chain(shown);
        start(&mut out, "", "GraphResult", &ends.collect::<Vec<_>>());
        out += "var out = graph_plain();\n";
        if self.graph.shading == Shading::Unlit {
            // Black, and mirrors nothing.
            out += "out.roughness = 1.0;\nout.specular = 0.0;\n";
        }
        if traits {
            out += "out.special = true;\n";
        }
        if self.graph.shading == Shading::Hair {
            out += "out.hair = true;\n";
        }
        if self.graph.two_sided {
            out += "out.two_sided = true;\n";
        }
        if self.graph.blend == Blend::Additive {
            out += "out.adds = true;\n";
        }
        for (field, id) in [
            ("color", "base_color"),
            ("metallic", "metallic"),
            ("roughness", "roughness"),
            ("glow", "emissive_color"),
            ("normal", "normal"),
            ("specular", "specular"),
            ("anisotropy", "anisotropy"),
            ("occlusion", "ambient_occlusion"),
            ("tint", "subsurface_color"),
            ("inner", "subsurface"),
            ("opacity", "opacity"),
            ("bends", "refraction"),
            ("passes", "transmittance"),
            ("coat", "clear_coat"),
            ("coat_roughness", "clear_coat_roughness"),
            ("tint", "fuzz_color"),
            ("cloth", "cloth"),
            ("scatter", "scatter"),
            ("backlit", "backlit"),
            ("color", "shown"),
        ] {
            if let Some((_, part)) = find(id) {
                let _ = writeln!(out, "out.{field} = {};", part.code);
            }
        }
        if find("shown").is_some() {
            out += "out.is_flat = true;\n";
        }
        out += "return out;\n}\n";
        if masked && let Some((_, part)) = find("opacity_mask") {
            start(
                &mut out,
                "_mask",
                "f32",
                &Vec::from_iter(end("opacity_mask")),
            );
            let _ = writeln!(out, "return {};\n}}", part.code);
        }
        out
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A graph with every kind of node, which all count.
    pub fn everything(image: u32) -> Graph {
        let mut graph = Graph {
            blend: Blend::Masked,
            ..Graph::default()
        };
        let mut add = |kind| graph.add(kind, [0.0; 2]).unwrap();
        let [
            tiling,
            panner,
            texture,
            tint,
            times,
            noise,
            amount,
            sum,
            clamp,
            power,
        ] = [
            Kind::TextureCoordinate,
            Kind::Panner,
            Kind::TextureSample,
            Kind::VectorParameter,
            Kind::Multiply,
            Kind::Noise,
            Kind::ScalarParameter,
            Kind::Add,
            Kind::Clamp,
            Kind::Power,
        ]
        .map(&mut add);
        let [
            lerp,
            gray,
            green,
            fresnel,
            time,
            flip,
            part,
            join,
            pair,
            note,
            bumps,
            world,
            place,
            steep,
            step,
            blend,
            noise_sum,
        ] = [
            Kind::Lerp,
            Kind::Constant,
            Kind::Constant3Vector,
            Kind::Fresnel,
            Kind::Time,
            Kind::OneMinus,
            Kind::ComponentMask,
            Kind::Append,
            Kind::Append,
            Kind::Comment,
            Kind::TextureSample,
            Kind::WorldAlignedTexture,
            Kind::WorldPosition,
            Kind::Slope,
            Kind::SmoothStep,
            Kind::HeightBlend,
            Kind::Add,
        ]
        .map(&mut add);
        let mut set = |node, setting: &str, value| graph.set(node, setting, value).unwrap();
        for texture in [texture, bumps, world] {
            set(texture, "image", Value::Number(image as f32));
        }
        set(bumps, "read_as", Value::Text("Normal".into()));
        set(tiling, "u_tiling", Value::Number(3.0));
        set(note, "text", Value::Text("Everything".into()));
        for (from, output, to, input) in [
            (tiling, "out", panner, "coordinate"),
            (panner, "out", texture, "uvs"),
            (texture, "rgb", times, "a"),
            (tint, "out", times, "b"),
            (place, "xyz", world, "position"),
            (steep, "out", step, "value"),
            (step, "out", blend, "alpha"),
            (world, "a", blend, "height_a"),
            (blend, "out", noise_sum, "b"),
            (noise, "out", noise_sum, "a"),
            (noise_sum, "out", sum, "a"),
            (amount, "out", sum, "b"),
            (sum, "out", clamp, "input"),
            (clamp, "out", power, "base"),
            (times, "out", lerp, "a"),
            (green, "out", lerp, "b"),
            (power, "out", lerp, "alpha"),
            (lerp, "out", 1, "base_color"),
            (gray, "out", 1, "metallic"),
            (fresnel, "out", flip, "input"),
            (flip, "out", 1, "roughness"),
            (texture, "rgb", part, "input"),
            (part, "out", join, "a"),
            (time, "out", join, "b"),
            (join, "out", 1, "emissive_color"),
            (texture, "a", 1, "opacity_mask"),
            (texture, "r", pair, "a"),
            (texture, "g", pair, "b"),
            // Images move other images.
            (pair, "out", bumps, "uvs"),
            (bumps, "rgb", 1, "normal"),
        ] {
            graph.connect(from, output, to, input).unwrap();
        }
        // The rest, one after the other: each gets what fits, and is added to the roughness.
        let sources = [(gray, "out"), (green, "out"), (tiling, "out")];
        let mut last = flip;
        for info in &KINDS {
            // What these do depends on other nodes: see material_functions.rs.
            let is_other = matches!(
                info.kind,
                Kind::MaterialFunction | Kind::FunctionOutput | Kind::NamedRerouteUsage
            );
            if is_other || graph.nodes.iter().any(|node| node.kind == info.kind) {
                continue;
            }
            let node = graph.add(info.kind, [0.0; 2]).unwrap();
            if info.kind.has_image() {
                let image = Value::Number(image as f32);
                graph.set(node, "image", image).unwrap();
            }
            for input in info.inputs {
                let fits = |&(from, output): &(u32, &str)| {
                    graph.connect(from, output, node, input.id).is_ok()
                };
                assert!(sources.iter().any(fits), "{} {}", info.name, input.id);
            }
            let long = graph.add(Kind::Distance, [0.0; 2]).unwrap();
            graph.connect(node, info.outputs[0].id, long, "a").unwrap();
            let sum = graph.add(Kind::Add, [0.0; 2]).unwrap();
            graph.connect(last, "out", sum, "a").unwrap();
            graph.connect(long, "out", sum, "b").unwrap();
            last = sum;
        }
        graph.connect(last, "out", 1, "roughness").unwrap();
        graph
    }

    #[test]
    fn images_that_a_point_does_not_show_are_not_read() {
        let mut graph = Graph::default();
        let [low, high, steep, blend] = [
            Kind::TextureSample,
            Kind::TextureSample,
            Kind::Slope,
            Kind::Lerp,
        ]
        .map(|kind| graph.add(kind, [0.0; 2]).unwrap());
        for texture in [low, high] {
            graph.set(texture, "image", Value::Number(1.0)).unwrap();
        }
        for (from, output, to, input) in [
            (low, "rgb", blend, "a"),
            (high, "rgb", blend, "b"),
            (steep, "out", blend, "alpha"),
            (blend, "out", 1, "base_color"),
        ] {
            graph.connect(from, output, to, input).unwrap();
        }
        let code = graph.compile(None).code;
        for (image, when) in [(low, "< 1.0"), (high, "> 0.0")] {
            assert!(
                code.contains(&format!("let w{image} = (n{steep} {when});")),
                "{code}"
            );
            assert!(
                code.contains(&format!("if w{image} {{ n{image} = ")),
                "{code}"
            );
        }
        // It is read everywhere once something else always needs it.
        graph.connect(low, "r", 1, "roughness").unwrap();
        let code = graph.compile(None).code;
        assert!(!code.contains(&format!("if w{low} ")), "{code}");
        assert!(code.contains(&format!("if w{high} ")), "{code}");
    }

    #[test]
    fn every_kind_of_node_becomes_valid_code() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        let graph = everything(1);
        let mut graphs = crate::materials::Graphs::default();
        let mut shown = vec![None];
        // Each node can also be looked at on its own.
        let nodes = graph.nodes.iter();
        shown.extend(
            nodes
                .filter(|n| !n.kind.info().outputs.is_empty())
                .map(|n| Some(n.id)),
        );
        for node in &shown {
            let compiled = graph.compile(*node);
            let wrong = compiled.problems.iter().filter(|p| p.is_error);
            assert_eq!(wrong.collect::<Vec<_>>(), Vec::<&Problem>::new());
            graphs.add_code(&compiled).unwrap();
        }
        let used = graph.compile(None);
        assert!(used.changes && used.glows && used.masked);
        // All but the comment, and the main node itself.
        assert_eq!(used.used.len(), graph.nodes.len() - 2);
        for shader in [
            include_str!("shaders/gbuffer.wgsl"),
            include_str!("shaders/shadow.wgsl"),
            include_str!("shaders/decal.wgsl"),
            include_str!("shaders/glass.wgsl"),
            include_str!("shaders/path_trace.wgsl"),
        ] {
            // Only path_trace.wgsl needs it, and the others don't mind.
            let extra = match shader.contains("//#use rays\n") {
                true => {
                    let method = crate::path_settings::Method::BruteForce;
                    crate::path_methods::code(method).to_owned()
                        + crate::particles::Traced::code(true)
                }
                false => String::new(),
            };
            graphs.scatters = true;
            let source = crate::gfx::full_source(&(graphs.path_code() + &extra), shader);
            let module = wgpu::naga::front::wgsl::parse_str(&source)
                .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
            let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
            if let Err(error) = validator.validate(&module) {
                panic!("{}", error.emit_to_string(&source));
            }
        }
    }

    #[test]
    fn a_shading_model_says_which_inputs_count() {
        let inputs = Kind::Material.info().inputs;
        for shading in Shading::ALL {
            let mut graph = Graph::default();
            graph.shade(shading);
            // A file keeps it, also if it needs nothing else.
            let text = serde_json::to_string(&graph).unwrap();
            let mut again: Graph = serde_json::from_str(&text).unwrap();
            again.repair().unwrap();
            assert_eq!((again.shading, again.inside()), (shading, graph.inside()));
            // The rest is as if nothing were connected.
            let given = |graph: &Graph| {
                let code = graph.compile(None).code;
                let lines = code.lines().filter(|line| line.starts_with("out."));
                // Where the values are changes with every node.
                let known = lines.map(|line| line.replace(|c: char| c.is_ascii_digit(), ""));
                known.collect::<Vec<_>>()
            };
            graph.blend = Blend::Masked;
            let plain = given(&graph);
            let noise = graph.add(Kind::Noise, [0.0; 2]).unwrap();
            for input in inputs
                .iter()
                .filter(|i| !["displacement", "opacity_mask"].contains(&i.id))
            {
                let mut graph = graph.clone();
                graph.connect(noise, "out", 1, input.id).unwrap();
                let counts = given(&graph) != plain;
                let is_idle = graph.why_idle(input.id).is_some();
                assert_eq!(counts, !is_idle, "{shading:?} {}", input.id);
            }
        }
        // One that was let go of doesn't come back with the file.
        let mut graph = Graph::default();
        graph.shade(Shading::Subsurface);
        graph.shade(Shading::DefaultLit);
        graph.repair().unwrap();
        assert_eq!(graph.shading, Shading::DefaultLit);
        graph.shade(Shading::Subsurface);
        graph.shade(Shading::Foliage);
        graph.let_in(0.6, graph.subsurface);
        assert_eq!(graph.shading, Shading::Foliage);
        // Files from before there was a choice.
        for (text, shading) in [
            (
                r#"{"nodes":[{"id":1,"kind":"Material"}],"translucent":0.4}"#,
                Shading::Foliage,
            ),
            (
                r#"{"nodes":[{"id":1,"kind":"Material"}],"subsurface":4.0}"#,
                Shading::Subsurface,
            ),
        ] {
            let mut graph: Graph = serde_json::from_str(text).unwrap();
            graph.repair().unwrap();
            assert_eq!(graph.shading, shading);
        }
    }

    #[test]
    fn wires_that_dont_fit_are_refused() {
        let mut graph = Graph::default();
        let mut add = |kind| graph.add(kind, [0.0; 2]).unwrap();
        let color = add(Kind::Constant3Vector);
        let place = add(Kind::TextureCoordinate);
        let sum = add(Kind::Add);
        let times = add(Kind::Multiply);
        let refused = |graph: &mut Graph, from, to, input| {
            let before = graph.clone();
            let why = graph.connect(from, "out", to, input).unwrap_err();
            assert!(*graph == before);
            why
        };
        assert!(refused(&mut graph, color, 1, "roughness").contains("Component Mask"));
        assert!(refused(&mut graph, place, 1, "base_color").contains("three values"));
        graph.connect(color, "out", sum, "a").unwrap();
        assert!(refused(&mut graph, place, sum, "b").contains("can't combine"));
        graph.connect(sum, "out", times, "a").unwrap();
        assert!(refused(&mut graph, times, sum, "b").contains("loop"));
        assert!(refused(&mut graph, sum, sum, "b").contains("loop"));
        assert_eq!(graph.check().width(times, "out"), 3);
        // One value fits everything.
        let gray = graph.add(Kind::Constant, [0.0; 2]).unwrap();
        graph.connect(gray, "out", 1, "base_color").unwrap();
        // An input has only one wire.
        graph.connect(color, "out", 1, "base_color").unwrap();
        assert_eq!(graph.wires.iter().filter(|w| w.to == 1).count(), 1);
        graph.remove(&[1, color]);
        assert_eq!(graph.main().id, 1);
        assert!(graph.wires.iter().all(|w| w.from != color));
    }

    #[test]
    fn parameters_have_different_names() {
        let mut graph = Graph::default();
        let a = graph.add(Kind::ScalarParameter, [0.0; 2]).unwrap();
        let b = graph.add(Kind::Constant, [0.0; 2]).unwrap();
        graph.set(b, "value", Value::Number(4.0)).unwrap();
        graph.make_parameter(b).unwrap();
        let title = |graph: &Graph, id| graph.node(id).unwrap().title();
        assert_eq!(title(&graph, a), "Value");
        assert_eq!(title(&graph, b), "Value 2");
        assert_eq!(graph.node(b).unwrap().get("most"), Value::Number(4.0));
        graph.set(a, "name", Value::Text("Value 2".into())).unwrap();
        assert_eq!(title(&graph, a), "Value 2 2");
        let copy = graph.part(&[a, b]);
        assert_eq!(graph.paste(&copy, [10.0; 2]).len(), 2);
        assert!(graph.set(a, "name", Value::Text(" ".into())).is_err());
        assert!(graph.set(a, "value", Value::Number(f32::NAN)).is_err());
        assert!(graph.set(a, "color", Value::Number(1.0)).is_err());
    }

    #[test]
    fn a_broken_file_is_repaired_or_refused() {
        let mut graph = everything(1);
        let text = serde_json::to_string(&graph).unwrap();
        let mut read: Graph = serde_json::from_str(&text).unwrap();
        assert!(read == graph);
        read.repair().unwrap();
        assert!(read == graph);
        read.nodes[1]
            .settings
            .insert("u_tiling".into(), Value::Text("a".into()));
        read.wires[0].input = "nothing".into();
        read.repair().unwrap();
        assert!(read.nodes[1].settings.is_empty() && read.wires.len() == graph.wires.len() - 1);
        graph.nodes.remove(0);
        assert!(graph.repair().is_err());
    }

    #[test]
    fn a_wire_goes_to_the_first_pin_that_fits() {
        let mut graph = Graph::default();
        let texture = graph.add(Kind::TextureSample, [0.0; 2]).unwrap();
        let times = graph.add(Kind::Multiply, [0.0; 2]).unwrap();
        let output = Pin::output(texture, "rgb");
        let input = graph.fitting(&output, times).unwrap();
        assert!(input == Pin::input(times, "a"));
        // From either end.
        graph.join(&input, &output).unwrap();
        assert!(graph.fitting(&Pin::output(times, "out"), texture) != Some(input));
        assert_eq!(graph.wires.len(), 1);
        let mut unused = graph.unused();
        unused.sort();
        assert_eq!(unused, [texture, times]);
        graph.connect(times, "out", 1, "base_color").unwrap();
        assert!(graph.unused().is_empty());
    }

    #[test]
    fn copied_nodes_keep_the_wires_between_them() {
        let graph = everything(1);
        let ids: Vec<_> = graph.nodes.iter().map(|node| node.id).collect();
        let text = graph.part(&ids).to_text();
        let part = Graph::from_text(&text).unwrap();
        let mut other = Graph::default();
        let new = other.paste(&part, [10.0, 0.0]);
        // There is only ever one Material node.
        assert_eq!(new.len(), ids.len() - 1);
        assert_eq!(
            other.wires.len(),
            graph.wires.iter().filter(|wire| wire.to != 1).count()
        );
        assert!(Graph::from_text("hello").is_none() && Graph::from_text("{}").is_none());
    }

    #[test]
    fn a_node_can_have_a_name_and_a_note() {
        let mut graph = Graph::default();
        let texture = graph.add(Kind::TextureSample, [0.0; 2]).unwrap();
        graph.set(texture, "image", Value::Number(1.0)).unwrap();
        graph.connect(texture, "rgb", 1, "base_color").unwrap();
        let before = graph.clone();
        graph.rename(texture, " Brick Color ").unwrap();
        graph.write_note(texture, "From the wall").unwrap();
        assert_eq!(graph.node(texture).unwrap().title(), "Brick Color");
        assert!(graph.differs_only_in_layout(&before));
        let text = serde_json::to_string(&graph).unwrap();
        assert_eq!(serde_json::from_str::<Graph>(&text).unwrap(), graph);
        // It keeps its name as a parameter, which instances see.
        graph.make_parameter(texture).unwrap();
        assert_eq!(graph.node(texture).unwrap().title(), "Brick Color");
        assert_eq!(graph.parameters().len(), 1);
        let other = Value::Number(7.0);
        let values = BTreeMap::from([("Brick Color", &other)]);
        assert_eq!(graph.with_values(&values).images().collect::<Vec<_>>(), [7]);
        assert!(graph.rename(1, "Main").is_err());
        let gray = graph.add(Kind::Constant, [0.0; 2]).unwrap();
        graph.rename(gray, "Shine").unwrap();
        graph.rename(gray, "").unwrap();
        assert_eq!(graph.node(gray).unwrap().title(), "Constant");
    }

    #[test]
    fn a_wire_can_go_through_a_point() {
        let mut graph = Graph::default();
        let color = graph.add(Kind::Constant3Vector, [0.0; 2]).unwrap();
        graph.connect(color, "out", 1, "base_color").unwrap();
        let point = graph.reroute(1, "base_color", [50.0, 50.0]).unwrap();
        assert_eq!(graph.wires.len(), 2);
        assert_eq!(graph.check().width(point, "out"), 3);
        assert!(graph.unused().is_empty());
        assert!(graph.reroute(1, "metallic", [0.0; 2]).is_err());
    }

    /// See apart.rs.
    #[test]
    fn what_depends_on_how_images_lie_is_not_worked_out_later() {
        let graph = |change: &dyn Fn(&mut Graph)| {
            let mut graph = Graph::default();
            let bump = graph.add(Kind::WorldAlignedTexture, [0.0; 2]).unwrap();
            graph.connect(bump, "rgb", 1, "base_color").unwrap();
            let times = graph.add(Kind::Multiply, [0.0; 2]).unwrap();
            graph.connect(bump, "rgb", times, "a").unwrap();
            graph.connect(times, "out", 1, "normal").unwrap();
            change(&mut graph);
            graph.compile(None).placed
        };
        assert!(graph(&|_| {}));
        let times = |value: [f32; 3]| {
            move |graph: &mut Graph| {
                let other = graph.add(Kind::Constant3Vector, [0.0; 2]).unwrap();
                graph.set(other, "value", Value::Color(value)).unwrap();
                graph.connect(other, "out", 3, "b").unwrap();
            }
        };
        assert!(graph(&times([2.0, 2.0, 1.0])));
        assert!(!graph(&times([2.0, 1.0, 1.0])));
        assert!(!graph(&|graph| graph.shading = Shading::Hair));
        assert!(!graph(&|graph| {
            graph.set(1, "anisotropy", Value::Number(0.8)).unwrap();
        }));
        assert!(!graph(&|graph| {
            let image = graph.add(Kind::TextureSample, [0.0; 2]).unwrap();
            graph.connect(image, "rgb", 1, "normal").unwrap();
        }));
    }

    #[test]
    fn displacement_counts_but_is_no_shader_code() {
        let mut graph = Graph::default();
        let height = graph.add(Kind::ScalarParameter, [0.0; 2]).unwrap();
        let plain = graph.compile(None).code;
        assert!(graph.displacing().is_none());
        graph.connect(height, "out", 1, "displacement").unwrap();
        assert_eq!(graph.compile(None).code, plain);
        assert_eq!(graph.parameters().len(), 1);
        assert!(graph.unused().is_empty() && graph.displacing().is_some());
        let mut other = graph.clone();
        other.set(height, "value", Value::Number(0.9)).unwrap();
        assert!(!other.looks_like(&graph));
        let time = graph.add(Kind::Time, [0.0; 2]).unwrap();
        graph.connect(time, "out", 1, "displacement").unwrap();
        let problems = graph.compile(None).problems;
        assert!(problems.len() == 1 && !problems[0].is_error);
        let sheet = graph.add(Kind::Flipbook, [0.0; 2]).unwrap();
        let long = graph.add(Kind::Length, [0.0; 2]).unwrap();
        graph.connect(sheet, "out", long, "input").unwrap();
        graph.connect(long, "out", 1, "displacement").unwrap();
        let problems = graph.compile(None).problems;
        assert!(problems.len() == 1 && problems[0].node == sheet);
        let texture = graph.add(Kind::TextureSample, [0.0; 2]).unwrap();
        graph.connect(texture, "r", 1, "displacement").unwrap();
        assert!(graph.compile(None).code.is_empty(), "it has no image");
    }

    #[test]
    fn many_slopes_in_a_row_are_refused() {
        let mut graph = Graph::default();
        let mut last = graph.add(Kind::Noise, [0.0; 2]).unwrap();
        for count in 1..=usize::from(MOST_DEEP) + 1 {
            let next = graph.add(Kind::Ddx, [0.0; 2]).unwrap();
            let works = count <= usize::from(MOST_DEEP);
            let connected = graph.connect(last, "out", next, "input");
            assert_eq!(connected.is_ok(), works, "{count}: {connected:?}");
            last = next;
        }
    }

    #[test]
    fn moved_nodes_look_the_same() {
        let graph = everything(1);
        let mut moved = graph.clone();
        moved.place(&[(1, [500.0, 7.0])]);
        assert!(moved != graph && moved.looks_like(&graph));
        let mut other = graph.clone();
        other.clip = 0.7;
        assert!(!other.looks_like(&graph));
    }
}
