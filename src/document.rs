//! A scene as it is edited and saved.

use std::{
    collections::{HashMap, HashSet},
    ops::RangeInclusive,
    path::{Path, PathBuf, absolute},
    sync::{Arc, Mutex, PoisonError},
};

use glam::{EulerRot, Mat3, Mat4, Quat, Vec3, vec3};
use serde::{Deserialize, Serialize};

use crate::{
    animation::{Animated, Clip, LONGEST, Moves, Property, Track},
    attached::Attached,
    camera::Camera,
    cameras::{self, Filmback, USUAL_LENS},
    characters::{Actor, Animator, Cast, CastKey, Characters, only_animations},
    cloth::{Kind, Loose},
    crowds,
    daylight::Daylight,
    destruction, displacement,
    environment::Environment,
    export::ExportSettings,
    faces,
    file_assets::{FileAsset, FileKind, full_path},
    fracture::{self, Breaks},
    material_graph::{Blend, Graph, Kind as NodeKind, Shading, Value},
    materials::{ImageAsset, Maker, MaterialAsset, Source},
    mesh::{self, Mesh, Vertex},
    mixer::Mixer,
    model::Image,
    particle_settings::{Kind as ParticleKind, ParticleSettings},
    particles,
    physics::Physics,
    procedural::{self, Generation},
    project_file::ENDING,
    random::Random,
    read_files::{Files, LoadedPiece, Look, ReadFiles, ReadImage, ReadModel, Stamp},
    reusable::Reusable,
    scene::{Beam, Character, Held, Light, LightKeys, Material, Motion, Scene, around_ellipse},
    screens::ScreenAsset,
    scripts::{AttachedScript, ScriptAsset},
    shared::WITH_SHARED,
    skeleton::Rig,
    sky::{self, Lighting, SkySettings, SkySource, Weather, scene_sky},
    solid::{SharedSolid, Solid},
    sounds::{AttenuationAsset, ObjectSound, SoundAsset},
    surfaces::SoundsLike,
    terrain::{SharedTerrain, Terrain},
    texture_cache::TextureCache,
    volumes::{Volume, VolumeSettings},
};

/// True if both have the same images, in whatever folders.
pub fn same_images(a: &[Arc<ImageAsset>], b: &[Arc<ImageAsset>]) -> bool {
    let same = |(a, b): (&Arc<ImageAsset>, &Arc<ImageAsset>)| {
        (a.id, &a.name, &a.file) == (b.id, &b.name, &b.file)
    };
    a.len() == b.len() && a.iter().zip(b).all(same)
}

/// Why a file from a newer version can't be opened.
pub const NEWER: &str = "it was saved by a newer version of Maximus";

/// Changes when older versions of the engine can't read the files any more. The releases say it
/// too: see .github/update_list.py.
pub const VERSION: u32 = 21;
/// The first one whose files have the sun and the sky as objects.
const WITH_SKY: u32 = 5;
/// The first one whose nodes are as large as now. Bars for red, green and blue made those of colors
/// larger, and more inputs the Material node.
const WITH_LARGE_NODES: u32 = 12;
/// The first one whose models and HDRIs all have to be in the assets.
pub const WITH_FILES: u32 = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    Plane,
    Cube,
    Sphere,
    Torus,
    Post,
    Rock,
    Tree,
    Grass,
    Lamp,
    /// Puts its material on what is inside its box, such as dirt or a sign.
    Decal,
    /// A level surface with waves, which mirrors, and shows what is below it. `sway` is how high its
    /// waves are, and `reach` how far one can see into it.
    Water,
    /// These come out of the object's box, or fill it for dust, rain and snow. `power` is how much there is of them,
    /// `reach` how far they get, and `sway` how much the wind takes them along.
    Smoke,
    Dust,
    Sparks,
    Fire,
    Rain,
    Snow,
    /// Takes pictures. It is only seen in the editor.
    Camera,
    /// The light from one direction. Its rotation says which.
    Sun,
    /// What is seen far away, which also lights the scene. See `Object::sky`.
    Sky,
    /// A box in which rules place things. See `Object::generation`.
    Generator,
    /// Hills and a valley. See `Object::terrain`.
    Terrain,
    /// A box in which the picture has another mood. See `Object::volume`.
    Volume,
    /// Only the place that a sound comes from. See `Object::sound`, which most other shapes can have too.
    Sound,
    /// From a file: see `Object::model`.
    Model,
}

/// How wide the cone of a spot lamp can be, in degrees.
pub const CONE_ANGLES: RangeInclusive<f32> = 1.0..=170.0;

/// Everything that can be added without a file, by the name shown in menus.
pub const SHAPES: [(&str, Shape); 24] = [
    ("Plane", Shape::Plane),
    ("Cube", Shape::Cube),
    ("Sphere", Shape::Sphere),
    ("Torus", Shape::Torus),
    ("Post", Shape::Post),
    ("Rock", Shape::Rock),
    ("Tree", Shape::Tree),
    ("Grass", Shape::Grass),
    ("Lamp", Shape::Lamp),
    ("Terrain", Shape::Terrain),
    ("Decal", Shape::Decal),
    ("Water", Shape::Water),
    ("Smoke", Shape::Smoke),
    ("Dust", Shape::Dust),
    ("Sparks", Shape::Sparks),
    ("Fire", Shape::Fire),
    ("Rain", Shape::Rain),
    ("Snow", Shape::Snow),
    ("Camera", Shape::Camera),
    ("Sun", Shape::Sun),
    ("Sky", Shape::Sky),
    ("Procedural Generation", Shape::Generator),
    ("Post Process Volume", Shape::Volume),
    ("Ambient Sound", Shape::Sound),
];

impl Shape {
    pub fn is_particles(self) -> bool {
        self.particles().is_some()
    }

    pub fn particles(self) -> Option<ParticleKind> {
        match self {
            Self::Smoke => Some(ParticleKind::Smoke),
            Self::Dust => Some(ParticleKind::Dust),
            Self::Sparks => Some(ParticleKind::Sparks),
            Self::Fire => Some(ParticleKind::Fire),
            Self::Rain => Some(ParticleKind::Rain),
            Self::Snow => Some(ParticleKind::Snow),
            _ => None,
        }
    }

    /// Lamps, water and particles only have a color, and cameras, generators, volumes and sounds
    /// can't be seen.
    pub fn has_material(self) -> bool {
        !matches!(
            self,
            Self::Lamp | Self::Camera | Self::Water | Self::Generator | Self::Volume | Self::Sound
        ) && !self.is_far()
            && !self.is_particles()
    }

    /// True for the sun and the sky, which are not at any place. A scene has at most one of each.
    pub fn is_far(self) -> bool {
        matches!(self, Self::Sun | Self::Sky)
    }

    /// If it can play a sound. The others are no place in the scene.
    pub fn can_sound(self) -> bool {
        !self.is_far() && !matches!(self, Self::Generator | Self::Volume)
    }

    pub fn name(self) -> &'static str {
        if self == Self::Model {
            return "Model";
        }
        let known = SHAPES.iter().find(|(_, shape)| *shape == self);
        known.map_or("", |(name, _)| name)
    }

    /// False for what is made of many loose pieces, and for lamps.
    pub fn can_be_modelled(self) -> bool {
        !matches!(
            self,
            Self::Tree
                | Self::Grass
                | Self::Lamp
                | Self::Decal
                | Self::Water
                | Self::Smoke
                | Self::Dust
                | Self::Sparks
                | Self::Fire
                | Self::Rain
                | Self::Snow
                | Self::Model
                | Self::Camera
                | Self::Sun
                | Self::Sky
                | Self::Generator
                | Self::Terrain
                | Self::Volume
                | Self::Sound
        )
    }

    /// The meshes in `Library` that it is made of.
    fn meshes(self) -> &'static [usize] {
        match self {
            // Water is drawn without its mesh, which is for picking it in the editor.
            Self::Plane | Self::Water => &[0],
            // Decals and particles are the box that they are in, for picking it in the editor.
            Self::Cube
            | Self::Decal
            | Self::Smoke
            | Self::Dust
            | Self::Sparks
            | Self::Fire
            | Self::Rain
            | Self::Snow => &[1],
            Self::Sphere | Self::Lamp => &[2],
            Self::Torus => &[3],
            Self::Post => &[4],
            Self::Rock => &[5],
            // The crown, which has the object's color, and the trunk.
            Self::Tree => &[7, 6],
            Self::Grass => &[8],
            // Only the editor shows it.
            Self::Camera => &[9, 10],
            // It has its own: see `Library::look`.
            Self::Model
            | Self::Sun
            | Self::Sky
            | Self::Generator
            | Self::Terrain
            | Self::Volume
            | Self::Sound => &[],
        }
    }
}

/// Where the light of a `Shape::Lamp` goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LightType {
    /// Everywhere.
    #[default]
    Point,
    /// In a cone, forward.
    Spot,
    /// From the front of a flat rectangle, as wide and high as the object's scale.
    Rectangle,
}

impl LightType {
    pub const ALL: [(&str, Self); 3] = [
        ("Point", Self::Point),
        ("Spot", Self::Spot),
        ("Rectangle", Self::Rectangle),
    ];

    /// What menus call a lamp like this.
    pub fn lamp_name(self) -> &'static str {
        match self {
            Self::Point => "Lamp",
            Self::Spot => "Spot Lamp",
            Self::Rectangle => "Rectangular Lamp",
        }
    }

    /// The scale that a new lamp has.
    pub fn usual_scale(self) -> Vec3 {
        match self {
            Self::Rectangle => Vec3::ONE,
            _ => Vec3::splat(0.1),
        }
    }
}

/// What an object does when others hit it, while the scene plays.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Body {
    /// Others go through it.
    None,
    /// It stays where it is, or follows its own motion or a script.
    Fixed,
    /// It falls, and others push it.
    Moving,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Object {
    pub name: String,
    pub shape: Shape,
    /// What `shape` was made into in the editor. It is drawn instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mesh: Option<SharedSolid>,
    /// The glTF or FBX file of a `Shape::Model`, and which of its pieces this is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<PathBuf>,
    #[serde(skip_serializing_if = "is_first")]
    pub piece: usize,
    pub position: Vec3,
    /// Around x, y and z, in degrees.
    pub rotation: Vec3,
    pub scale: Vec3,
    pub hidden: bool,
    /// One of `Document::materials`, instead of the color and so on that follow here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material: Option<u32>,
    pub color: [f32; 3],
    pub roughness: f32,
    pub metallic: bool,
    /// How much of the light shines through to the other side, as in a leaf. From 0 to 1.
    pub translucent: f32,
    /// How far light gets inside of it, in millimeters, as in skin or wax. Then nothing shines
    /// through. Skin has about 4. What glows has neither.
    pub subsurface: f32,
    /// How brightly it glows. This lights nothing else: that takes a lamp.
    pub glow: f32,
    /// Degrees per second around the upright axis, while the scene plays. Physics moves an object
    /// with a moving body instead, and a character what it holds, so this and the next ones don't count for it.
    pub turning: f32,
    /// Degrees per second around its own x axis, while the scene plays.
    pub tumbling: f32,
    /// How much it gives way to the wind. 1 is usual for plants. Its parts bend around `position`.
    #[serde(default = "unknown_sway")]
    pub sway: f32,
    /// How deep feet and things are pressed into it, in meters, as into snow, sand or mud. See tracks.rs.
    #[serde(skip_serializing_if = "is_zero")]
    pub soft: f32,
    /// Half the width and depth of a level ellipse that it goes around while the scene plays.
    pub circle: [f32; 2],
    /// How fast it goes around that, in degrees per second, and where on it `position` is.
    pub circling: f32,
    pub circle_start: f32,
    pub body: Body,
    /// In kilograms.
    pub mass: f32,
    /// How much of its speed is left after it hits something, from 0 to 1.
    pub bounce: f32,
    /// How it breaks into pieces, if it can. See destruction.rs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub breaks: Option<Breaks>,
    /// How far its explosion reaches when something hits it, in meters. 0 if it doesn't explode.
    #[serde(skip_serializing_if = "is_zero")]
    pub explodes: f32,
    /// How much health that takes from who is in the middle of it.
    #[serde(skip_serializing_if = "is_usual_damage")]
    pub explosion_damage: f32,
    /// For sounds that come back from it.
    #[serde(skip_serializing_if = "SoundsLike::is_automatic")]
    pub sounds_like: SoundsLike,
    /// How strong a lamp is, and how far its light reaches. Also how much smoke, fire, rain and the like
    /// there is and how high they get, and how far one can see into water.
    pub power: f32,
    pub reach: f32,
    /// The radius of what shines in a lamp, in meters. Shadows get softer with it.
    pub light_size: f32,
    pub light_type: LightType,
    /// How wide the cone of a spot lamp is, in degrees, and which part of it gets darker toward the edge.
    pub cone_angle: f32,
    pub cone_softness: f32,
    /// Whether the lamp itself is seen, and not only its light.
    pub lamp_visible: bool,
    /// Where and when the scene is, for a `Shape::Sun` that stands where the real one does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daylight: Option<Daylight>,
    /// What a `Shape::Sky` looks like.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sky: Option<SkySettings>,
    /// The rules of a `Shape::Generator`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generation: Option<Generation>,
    /// The hills of a `Shape::Terrain`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terrain: Option<SharedTerrain>,
    /// What a `Shape::Volume` changes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<VolumeSettings>,
    /// How the particles of smoke, fire, rain and the like behave.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub particles: Option<ParticleSettings>,
    /// What it plays while the scene plays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<ObjectSound>,
    /// What a camera takes its picture with.
    pub filmback: Filmback,
    /// In millimeters.
    pub focal_length: f32,
    /// How wide the lens is open: the focal length divided by this.
    pub f_stop: f32,
    /// How far away the picture is sharp, in meters. 0 is as far as what is in its middle.
    pub focus: f32,
    /// Keeps upright lines upright in the picture of a camera that looks up or down.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub straight: bool,
    /// Takes a picture of everything around the camera, twice as wide as high.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub panorama: bool,
    /// Its keys in all clips.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tracks: Vec<Track>,
    /// What it plays, if it is a model with a skeleton or moving parts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub animator: Option<Animator>,
    /// The bone of a character that it stays with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attached: Option<Attached>,
    /// The code files that say what it does while the scene plays.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<AttachedScript>,
    /// Which of `Document::object_folders` the hierarchy shows it in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// The reusable object that it follows in everything that wasn't changed for it alone. See
    /// reusable.rs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reusable: Option<u32>,
    /// Only in files: what was changed for it alone. The rest is left out there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub own: Vec<String>,
}

/// What an explosion usually takes from who is in the middle of it.
const EXPLOSION_DAMAGE: f32 = 80.0;

fn is_usual_damage(value: &f32) -> bool {
    *value == EXPLOSION_DAMAGE
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

/// For files from before there was wind. `Document::parse` puts what is usual in its place.
fn unknown_sway() -> f32 {
    f32::NAN
}

fn is_first(piece: &usize) -> bool {
    *piece == 0
}

impl Default for Object {
    fn default() -> Self {
        Self {
            name: "Object".into(),
            shape: Shape::Cube,
            mesh: None,
            model: None,
            piece: 0,
            position: Vec3::ZERO,
            rotation: Vec3::ZERO,
            scale: Vec3::ONE,
            hidden: false,
            material: None,
            color: [0.6; 3],
            roughness: 0.6,
            metallic: false,
            translucent: 0.0,
            subsurface: 0.0,
            glow: 0.0,
            turning: 0.0,
            tumbling: 0.0,
            sway: 0.0,
            soft: 0.0,
            circle: [0.0; 2],
            circling: 0.0,
            circle_start: 0.0,
            body: Body::Fixed,
            mass: 1.0,
            bounce: 0.0,
            breaks: None,
            explodes: 0.0,
            explosion_damage: EXPLOSION_DAMAGE,
            sounds_like: SoundsLike::Automatic,
            power: 8.0,
            reach: 15.0,
            light_size: 0.0,
            light_type: LightType::Point,
            cone_angle: 60.0,
            cone_softness: 0.3,
            lamp_visible: true,
            daylight: None,
            sky: None,
            generation: None,
            terrain: None,
            volume: None,
            particles: None,
            sound: None,
            filmback: Filmback::default(),
            focal_length: USUAL_LENS,
            f_stop: 2.8,
            focus: 0.0,
            straight: false,
            panorama: false,
            tracks: Vec::new(),
            animator: None,
            attached: None,
            scripts: Vec::new(),
            folder: None,
            reusable: None,
            own: Vec::new(),
        }
    }
}

impl Object {
    /// How deep others are pressed into it, in meters. Only what stands still can be soft.
    pub fn softness(&self) -> f32 {
        let is_ground = match self.shape {
            Shape::Terrain => true,
            Shape::Grass | Shape::Lamp | Shape::Water | Shape::Decal => false,
            _ => self.body == Body::Fixed,
        };
        if is_ground { self.soft } else { 0.0 }
    }

    pub fn new(shape: Shape) -> Self {
        let mut object = Self {
            name: shape.name().into(),
            shape,
            ..Self::default()
        };
        if matches!(shape, Shape::Tree | Shape::Grass) {
            (object.sway, object.translucent) = (1.0, 0.4);
        }
        match shape {
            Shape::Plane => object.scale = vec3(10.0, 1.0, 10.0),
            Shape::Cube | Shape::Torus | Shape::Sphere | Shape::Model | Shape::Camera => {}
            Shape::Post => object.scale = vec3(0.1, 3.0, 0.1),
            Shape::Rock => object.color = [0.34, 0.33, 0.31],
            Shape::Tree => object.color = [0.15, 0.26, 0.05],
            Shape::Grass => object.color = [0.16, 0.27, 0.06],
            Shape::Lamp => {
                object.color = [1.0, 0.8, 0.55];
                object.scale = Vec3::splat(0.1);
                object.light_size = 0.1;
            }
            Shape::Decal => {
                object.color = [0.09, 0.065, 0.045];
                object.roughness = 0.9;
                object.scale = vec3(1.0, 0.5, 1.0);
            }
            Shape::Smoke => {
                object.color = [0.4, 0.4, 0.4];
                object.scale = Vec3::splat(0.4);
                (object.power, object.reach, object.sway) = (1.0, 4.0, 0.3);
            }
            Shape::Dust => {
                object.color = [0.8, 0.75, 0.65];
                object.scale = Vec3::splat(4.0);
                (object.power, object.sway) = (1.0, 1.0);
            }
            Shape::Sparks => {
                object.color = [1.0, 0.35, 0.06];
                object.scale = Vec3::splat(0.1);
                (object.power, object.reach, object.sway) = (1.0, 1.0, 0.3);
            }
            Shape::Fire => {
                object.color = [1.0, 0.28, 0.04];
                object.scale = Vec3::new(0.5, 0.1, 0.5);
                (object.power, object.reach, object.sway) = (1.0, 1.2, 0.3);
            }
            Shape::Rain => {
                object.color = [0.75, 0.8, 0.85];
                object.scale = Vec3::new(30.0, 15.0, 30.0);
                (object.power, object.sway) = (1.0, 1.0);
            }
            Shape::Snow => {
                object.color = [0.9, 0.92, 0.95];
                object.scale = Vec3::new(30.0, 15.0, 30.0);
                (object.power, object.sway) = (1.0, 0.5);
            }
            Shape::Water => {
                object.color = [0.03, 0.12, 0.13];
                object.roughness = 0.05;
                object.scale = vec3(10.0, 1.0, 10.0);
                object.sway = 1.0;
                object.reach = 4.0;
            }
            Shape::Sun => {
                object.position = vec3(-3.0, 3.0, 0.0);
                object.color = [1.0; 3];
                object.power = 0.45;
                object.set_sun(45.0, 40.0);
            }
            Shape::Sky => object.sky = Some(SkySettings::default()),
            Shape::Generator => {
                object.scale = vec3(20.0, 10.0, 20.0);
                object.generation = Some(Generation::default());
            }
            Shape::Terrain => {
                object.color = [0.12, 0.14, 0.06];
                object.roughness = 0.95;
                object.terrain = Some(Terrain::default().into());
            }
            Shape::Volume => {
                object.scale = vec3(10.0, 5.0, 10.0);
                object.volume = Some(VolumeSettings::default());
            }
            Shape::Sound => {
                object.scale = Vec3::splat(0.4);
                object.sound = Some(ObjectSound::default());
            }
        }
        object.particles = shape.particles().map(ParticleSettings::new);
        object
    }

    /// What it is, for people.
    pub fn kind(&self) -> &'static str {
        match self.mesh {
            Some(_) => "Mesh",
            // Its name is too long for a column.
            None if self.shape == Shape::Generator => "Generator",
            None if self.shape == Shape::Volume => "Volume",
            None if self.shape == Shape::Sound => "Sound",
            None => self.shape.name(),
        }
    }

    /// The files of its model, or of those that it places.
    pub fn models(&self) -> Vec<&PathBuf> {
        let placed = self.generation.iter().flat_map(Generation::objects);
        let placed = placed.filter_map(|object| object.model.as_ref());
        self.model.iter().chain(placed).collect()
    }

    fn models_mut(&mut self) -> Vec<&mut PathBuf> {
        let placed = self.generation.iter_mut().flat_map(Generation::objects_mut);
        let placed = placed.filter_map(|object| object.model.as_mut());
        let animations = self.animator.iter_mut().flat_map(|own| &mut own.files);
        self.model
            .iter_mut()
            .chain(placed)
            .chain(animations)
            .collect()
    }

    /// The other files that its animations are from.
    pub fn animation_files(&self) -> &[PathBuf] {
        self.animator.as_ref().map_or(&[], |own| &own.files)
    }

    /// Whether it has a material, or places something that does.
    pub fn uses(&self, material: u32) -> bool {
        let mut placed = self.generation.iter().flat_map(Generation::objects);
        let inside = self.breaks.and_then(|breaks| breaks.inside);
        [self.material, inside].contains(&Some(material))
            || placed.any(|object| object.material == Some(material))
    }

    /// If there is something of it that a point can be on.
    pub fn has_surface(&self) -> bool {
        self.shape.has_material() && self.shape != Shape::Decal || self.shape == Shape::Water
    }

    pub fn can_be_modelled(&self) -> bool {
        self.mesh.is_some() || self.shape.can_be_modelled()
    }

    /// Says what is wrong with it, if it can't be drawn.
    pub fn check(&self) -> Result<(), String> {
        let numbers = [self.position, self.rotation, self.scale];
        if !numbers.iter().all(|vector| vector.is_finite()) {
            return Err(format!("{:?} has a number that is too large", self.name));
        }
        if self.scale.min_element() <= 0.0 {
            return Err(format!("{:?} has a scale of zero or less", self.name));
        }
        if !(0.001..=1e6).contains(&self.mass) || !(0.0..=1.0).contains(&self.bounce) {
            return Err(format!("{:?} has an impossible mass or bounce", self.name));
        }
        if let Some(breaks) = &self.breaks {
            (breaks.check()).map_err(|error| format!("{:?} {error}", self.name))?;
        }
        if !(0.0..=100_000.0).contains(&self.explosion_damage) {
            return Err(format!("{} has an impossible explosion.", self.name));
        }
        if !destruction::RADII.contains(&self.explodes) {
            return Err(format!("{:?} has an impossible explosion", self.name));
        }
        if let Some(daylight) = &self.daylight {
            (daylight.check()).map_err(|error| format!("{:?} {error}", self.name))?;
        }
        if let Some(sky) = &self.sky {
            sky.check()
                .map_err(|error| format!("{:?} {error}", self.name))?;
        }
        if let Some(generation) = &self.generation {
            generation
                .check()
                .map_err(|error| format!("{:?} {error}", self.name))?;
        }
        if let Some(terrain) = &self.terrain {
            terrain
                .check()
                .map_err(|error| format!("{:?} {error}", self.name))?;
        }
        if let Some(animator) = &self.animator {
            (animator.check()).map_err(|error| format!("{:?} {error}", self.name))?;
        }
        if let Some(attached) = &self.attached {
            (attached.check()).map_err(|error| format!("{:?} {error}", self.name))?;
        }
        if let Some(volume) = &self.volume {
            volume
                .check()
                .map_err(|error| format!("{:?} {error}", self.name))?;
        }
        if let Some(particles) = &self.particles {
            (particles.check()).map_err(|error| format!("{:?} {error}", self.name))?;
        }
        if let Some(sound) = &self.sound {
            (sound.check()).map_err(|error| format!("{:?} {error}", self.name))?;
        }
        if !CONE_ANGLES.contains(&self.cone_angle) || !(0.0..=1.0).contains(&self.cone_softness) {
            return Err(format!("{:?} has an impossible cone", self.name));
        }
        if !cameras::LENSES.contains(&self.focal_length) {
            return Err(format!("{:?} has a wrong focal length", self.name));
        }
        if !cameras::F_STOPS.contains(&self.f_stop) || !cameras::FOCUS.contains(&self.focus) {
            return Err(format!("{:?} has a wrong aperture or focus", self.name));
        }
        Ok(())
    }

    /// How its particles behave. Those from before there were settings have none.
    pub fn particle_settings(&self) -> Option<ParticleSettings> {
        let plain = ParticleSettings::plain(self.shape.particles()?);
        Some(self.particles.unwrap_or(plain))
    }

    /// The hills that it is drawn as.
    pub fn ground(&self) -> Option<&SharedTerrain> {
        self.terrain
            .as_ref()
            .filter(|_| self.shape == Shape::Terrain)
    }

    /// How high a sun is above the horizon, and where around it, in degrees.
    pub fn sun(&self) -> (f32, f32) {
        let toward = self.toward_sun();
        let around = toward.x.atan2(toward.z).to_degrees().rem_euclid(360.0);
        (toward.y.clamp(-1.0, 1.0).asin().to_degrees(), around)
    }

    pub fn set_sun(&mut self, height: f32, around: f32) {
        self.rotation = vec3(-height, around, 0.0);
    }

    /// Turns a sun to where the real one is, if it has a place and a time.
    pub fn follow_daylight(&mut self) {
        if let Some(daylight) = &self.daylight {
            let (height, around) = daylight.sun();
            self.set_sun(height, around);
        }
    }

    pub fn toward_sun(&self) -> Vec3 {
        self.turn() * Vec3::Z
    }

    /// Changes the same things that are different between two versions of another object, except
    /// the name.
    pub fn take_changes(&mut self, before: &Self, after: &Self) {
        for axis in 0..3 {
            let vectors = [
                (&mut self.position, before.position, after.position),
                (&mut self.rotation, before.rotation, after.rotation),
                (&mut self.scale, before.scale, after.scale),
            ];
            for (index, (own, before, after)) in vectors.into_iter().enumerate() {
                // The size of a camera doesn't change.
                let fixed = index == 2 && self.shape == Shape::Camera;
                if before[axis] != after[axis] && !fixed {
                    own[axis] = after[axis];
                }
            }
        }
        macro_rules! take {
            ($($field:ident),*) => {$(
                if before.$field != after.$field {
                    self.$field = after.$field;
                }
            )*};
        }
        take!(
            filmback,
            focal_length,
            f_stop,
            focus,
            straight,
            panorama,
            hidden
        );
        if self.shape == Shape::Sun && before.daylight != after.daylight {
            self.daylight.clone_from(&after.daylight);
        }
        self.take_script_changes(&before.scripts, &after.scripts);
        if before.sky != after.sky {
            self.sky.clone_from(&after.sky);
        }
        if self.shape == Shape::Generator && before.generation != after.generation {
            self.generation.clone_from(&after.generation);
        }
        if self.shape == Shape::Terrain && before.terrain != after.terrain {
            self.terrain.clone_from(&after.terrain);
        }
        if self.shape == Shape::Volume && before.volume != after.volume {
            self.volume = after.volume;
        }
        match (&mut self.sound, &before.sound, &after.sound) {
            (Some(own), Some(before), Some(after)) => own.take_changes(before, after),
            // It is nothing but its sound.
            (_, Some(_), None) if self.shape == Shape::Sound => {}
            // Changing the sound of one doesn't give it to those without one.
            (own, None, Some(_)) if self.shape.can_sound() => own.clone_from(&after.sound),
            (own, Some(_), None) => *own = None,
            _ => {}
        }
        if matches!(
            self.shape,
            Shape::Camera | Shape::Generator | Shape::Volume | Shape::Sound
        ) {
            // It stays what it is, and has no material or motion.
            return;
        }
        take!(
            material,
            color,
            roughness,
            metallic,
            glow,
            power,
            reach,
            light_size,
            light_type,
            cone_angle,
            cone_softness,
            lamp_visible
        );
        take!(translucent, subsurface, soft);
        if self.shape == Shape::Terrain {
            // It has no motion of its own and never falls.
            return;
        }
        take!(
            turning,
            tumbling,
            sway,
            circling,
            circle_start,
            body,
            mass,
            bounce,
            explodes,
            explosion_damage,
            sounds_like
        );
        match (&mut self.breaks, &before.breaks, &after.breaks) {
            (Some(own), Some(before), Some(after)) => own.take_changes(before, after),
            (own, None, Some(_)) => *own = after.breaks,
            (own, Some(_), None) => *own = None,
            _ => {}
        }
        if before.shape != after.shape || before.mesh != after.mesh {
            // Otherwise it would keep its mesh, or an imported model its file.
            self.shape = after.shape;
            self.mesh.clone_from(&after.mesh);
            self.model.clone_from(&after.model);
            self.piece = after.piece;
            self.animator.clone_from(&after.animator);
        } else if let (Some(own), Some(before), Some(after)) =
            (&mut self.animator, &before.animator, &after.animator)
        {
            own.take_changes(before, after);
        }
        for axis in 0..2 {
            if before.circle[axis] != after.circle[axis] {
                self.circle[axis] = after.circle[axis];
            }
        }
    }

    /// If it is a lamp that shines from a flat rectangle.
    pub fn is_rectangular_lamp(&self) -> bool {
        self.shape == Shape::Lamp && self.light_type == LightType::Rectangle
    }

    /// Also gives it the size that is usual for that, and lets it shine down if it isn't turned yet.
    pub fn set_light_type(&mut self, kind: LightType) {
        if self.light_type != kind {
            if self.light_type.usual_scale() != kind.usual_scale() {
                self.scale = kind.usual_scale();
            }
            if kind != LightType::Point && self.rotation == Vec3::ZERO {
                self.rotation.x = -90.0;
            }
            self.light_type = kind;
        }
    }

    pub fn turn(&self) -> Quat {
        turn_of(self.rotation)
    }

    pub fn set_turn(&mut self, turn: Quat) {
        self.rotation = angles_of(turn);
    }

    /// Turns a decal so that it lies on a surface, and is upright on a wall.
    pub fn lie_on(&mut self, normal: Vec3) {
        let up = Vec3::Y - normal * normal.y;
        self.set_turn(match up.length() {
            // About a sixth of a right angle from level.
            ..0.26 => {
                Quat::from_rotation_arc(Vec3::Y * normal.y.signum(), normal)
                    * Quat::from_rotation_x(if normal.y < 0.0 {
                        std::f32::consts::PI
                    } else {
                        0.0
                    })
            }
            length => {
                let down = -up / length;
                Quat::from_mat3(&Mat3::from_cols(normal.cross(down), normal, down))
            }
        });
    }

    pub fn transform(&self) -> Mat4 {
        self.transform_at(0.0)
    }

    /// Where it is while the scene plays. Must match `Motion::Edited`.
    pub fn transform_at(&self, time: f32) -> Mat4 {
        let turn = Quat::from_rotation_y(self.turning.to_radians() * time)
            * self.turn()
            * Quat::from_rotation_x(self.tumbling.to_radians() * time);
        let (speed, phase) = (self.circling.to_radians(), self.circle_start.to_radians());
        let place = self.position + around_ellipse(self.circle, speed, phase, time);
        Mat4::from_scale_rotation_translation(self.scale, turn, place)
    }

    pub fn motion(&self) -> Option<Motion> {
        let circles = self.circling != 0.0 && self.circle != [0.0; 2];
        (self.turning != 0.0 || self.tumbling != 0.0 || circles).then(|| Motion::Edited {
            turning: self.turning.to_radians(),
            tumbling: self.tumbling.to_radians(),
            scale: self.scale,
            radii: self.circle,
            speed: self.circling.to_radians(),
            phase: self.circle_start.to_radians(),
        })
    }

    /// Takes over how an object of an example moves.
    fn set_motion(&mut self, motion: &Motion) {
        match *motion {
            Motion::Spin {
                vertical,
                horizontal,
            } => {
                self.turning = vertical.to_degrees();
                self.tumbling = horizontal.to_degrees();
            }
            Motion::Circle {
                radii,
                speed,
                phase,
            } => {
                self.circle = radii;
                self.circling = speed.to_degrees();
                self.circle_start = phase.to_degrees();
                self.position += vec3(phase.cos() * radii[0], 0.0, phase.sin() * radii[1]);
            }
            // Only made from a document.
            Motion::Edited { .. } | Motion::Keys(_) | Motion::Placed(_) | Motion::Held(_) => {}
        }
    }
}

/// How something is turned by these angles around x, y and z, in degrees.
pub fn turn_of(rotation: Vec3) -> Quat {
    let [x, y, z] = rotation.to_array().map(f32::to_radians);
    Quat::from_euler(EulerRot::YXZ, y, x, z)
}

pub fn angles_of(turn: Quat) -> Vec3 {
    let (y, x, z) = turn.to_euler(EulerRot::YXZ);
    vec3(x, y, z).map(f32::to_degrees)
}

/// What the whole scene has, besides its objects. The sun and the sky are objects.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct World {
    pub fog: f32,
    pub exposure: f32,
    #[serde(flatten)]
    pub weather: Weather,
    #[serde(flatten)]
    pub look: sky::Look,
    #[serde(flatten)]
    pub rubble: Rubble,
}

/// What happens to what broke off. A part of `World`.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Rubble {
    /// How long it lies around, in seconds. 0 if it stays. What is as large as a room always does.
    #[serde(rename = "rubble_stays")]
    pub stays: f32,
    /// How many pieces of it there are at most, before the oldest go.
    #[serde(rename = "rubble_most")]
    pub most: f32,
    /// Breaking and explosions are heard without giving any object a sound.
    #[serde(rename = "rubble_sounds")]
    pub sounds: bool,
}

impl Default for Rubble {
    fn default() -> Self {
        Self {
            stays: 0.0,
            most: 4000.0,
            sounds: true,
        }
    }
}

impl Default for World {
    fn default() -> Self {
        Self {
            fog: 0.005,
            exposure: 1.0,
            weather: Weather::default(),
            look: sky::Look::default(),
            rubble: Rubble::default(),
        }
    }
}

/// Where a scene was looked at from, and what was in the middle.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct View {
    pub from: Vec3,
    pub to: Vec3,
}

impl View {
    pub fn camera(&self) -> Camera {
        Camera::new(self.from, self.to)
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Document {
    version: u32,
    /// Only in files: the oldest version of Maximus that is known to open it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    engine: Option<String>,
    /// What its tab says. Files from before there were several scenes have none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// What saved games know the scene by, also when it has another name. Without one it comes from the
    /// name, which only changes together with this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u64>,
    /// Only in files: the other scenes of the project, and where this one is among them. While
    /// editing, they are in `SceneTabs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<Document>,
    #[serde(default, skip_serializing_if = "is_first")]
    pub place: usize,
    /// Only in files. While editing, looking around is not a change to the scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<View>,
    #[serde(default)]
    pub world: World,
    #[serde(default)]
    pub objects: Vec<Object>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<Clip>,
    /// Shared by all objects. In an `Arc`, because every step that can be undone has them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<Arc<MaterialAsset>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Arc<ImageAsset>>,
    /// The 3D models and HDRIs. Objects can only use those that are here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<Arc<FileAsset>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sounds: Vec<Arc<SoundAsset>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attenuations: Vec<Arc<AttenuationAsset>>,
    /// The groups of sounds, for all scenes of the project.
    #[serde(default, skip_serializing_if = "Mixer::is_plain")]
    pub mixer: Arc<Mixer>,
    /// How the project is given to players.
    #[serde(default, skip_serializing_if = "ExportSettings::is_plain")]
    pub export: Arc<ExportSettings>,
    /// What players see over the game, for all scenes of the project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screens: Vec<Arc<ScreenAsset>>,
    /// The code files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<Arc<ScriptAsset>>,
    /// The rules of the game that don't run in this scene.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules_off: Vec<u32>,
    /// Objects that every scene of the project can have, as often as needed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reusables: Vec<Arc<Reusable>>,
    /// The folders that sort the hierarchy, and those of the assets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub object_folders: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asset_folders: Vec<String>,
}

impl Default for Document {
    /// What a new scene starts with.
    fn default() -> Self {
        let mut ground = Object::new(Shape::Plane);
        ground.name = "Ground".into();
        ground.scale = vec3(40.0, 1.0, 40.0);
        ground.color = [0.24; 3];
        ground.roughness = 0.9;
        let mut cube = Object::new(Shape::Cube);
        cube.position.y = 0.5;
        let mut lamp = Object::new(Shape::Lamp);
        lamp.position = vec3(-1.6, 1.6, 1.0);
        lamp.power = 2.0;
        Self {
            number: None,
            version: VERSION,
            engine: None,
            name: "Scene".into(),
            others: Vec::new(),
            place: 0,
            view: None,
            world: World::default(),
            // Last, so that the others keep their places.
            objects: vec![
                ground,
                cube,
                lamp,
                Object::new(Shape::Sun),
                Object::new(Shape::Sky),
            ],
            clips: Vec::new(),
            materials: Vec::new(),
            images: Vec::new(),
            files: Vec::new(),
            sounds: Vec::new(),
            attenuations: Vec::new(),
            screens: Vec::new(),
            mixer: Arc::new(Mixer::starter()),
            export: Arc::default(),
            scripts: Vec::new(),
            rules_off: Vec::new(),
            reusables: Vec::new(),
            object_folders: Vec::new(),
            asset_folders: Vec::new(),
        }
    }
}

/// What a file says about the versions that can open it.
#[derive(Deserialize)]
struct Written {
    version: u32,
    #[serde(default)]
    engine: Option<String>,
}

impl Written {
    fn read(path: &Path) -> Option<Self> {
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    }

    /// Copies the file next to itself, such as to `Clearing (0.1.0).maximus`.
    fn keep(self, path: &Path) -> std::io::Result<PathBuf> {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let engine = self.engine.as_deref().unwrap_or("old");
        let ending = path.extension().unwrap_or(ENDING.as_ref());
        let ending = ending.to_string_lossy();
        let mut names = std::iter::once(format!("{name} ({engine}).{ending}"))
            .chain((2..).map(|number| format!("{name} ({engine}) {number}.{ending}")))
            .map(|name| path.with_file_name(name));
        let copy = names
            .find(|copy| !copy.exists())
            .expect("there are more numbers than files");
        std::fs::copy(path, &copy)?;
        Ok(copy)
    }
}

impl Document {
    /// An example as a scene that can be edited. `shapes` says what each of its meshes is, or
    /// nothing for a mesh that comes with another one. The sky is the one at the start.
    pub fn from_example(scene: &Scene, shapes: &[Option<Shape>]) -> Self {
        let mut numbers: HashMap<&str, u32> = HashMap::new();
        let mut objects = Vec::new();
        for original in &scene.objects {
            let Some(shape) = shapes[original.mesh] else {
                continue;
            };
            let material = &scene.materials[original.material];
            let (scale, turn, position) = original.transform.to_scale_rotation_translation();
            let light = (scene.lights.iter())
                .find(|light| material.emission > 0.0 && light.position == position);
            let shape = light.map_or(shape, |_| Shape::Lamp);
            let mut object = Object {
                position,
                scale,
                color: material.color.to_array(),
                roughness: material.roughness,
                metallic: material.metallic > 0.5,
                translucent: material.translucent,
                ..Object::new(shape)
            };
            object.set_turn(turn);
            match light {
                Some(light) => {
                    object.power = light.color.max_element() / material.color.max_element();
                    object.reach = light.range;
                    object.light_size = light.size;
                    match light.beam {
                        Beam::AllAround => {}
                        Beam::Cone { angle, softness } => {
                            object.light_type = LightType::Spot;
                            (object.cone_angle, object.cone_softness) =
                                (angle.to_degrees(), softness);
                        }
                        Beam::Rectangle { .. } => object.light_type = LightType::Rectangle,
                    }
                }
                None => object.glow = material.emission,
            }
            if let Some(motion) = &original.motion {
                object.set_motion(motion);
            }
            // Numbered like `free_name` does, which would be slow for this many.
            let number = numbers.entry(shape.name()).or_default();
            if *number > 0 {
                object.name = format!("{}.{number:03}", shape.name());
            }
            *number += 1;
            objects.push(object);
        }
        let lighting = Lighting::from_sky(&(scene.sky)(0.0));
        objects.extend(lighting.objects());
        Self {
            name: String::new(),
            world: lighting.world(),
            objects,
            ..Self::default()
        }
    }

    /// How large the edited meshes and the shaped ground are that another version of the scene doesn't share.
    pub fn points_changed_in(&self, other: &Self) -> usize {
        let mut others = other.objects.iter();
        let own = self.objects.iter().map(|object| {
            let other = others.next();
            let ground = object.terrain.as_ref().map_or(0, |ground| {
                let other = other.and_then(|other| other.terrain.as_ref());
                ground.points_changed_in(other)
            });
            let other = other.and_then(|other| other.mesh.as_ref());
            let mesh = object.mesh.as_ref();
            let mesh = mesh.filter(|mesh| !other.is_some_and(|other| other.is(mesh)));
            ground + mesh.map_or(0, |mesh| mesh.points.len())
        });
        own.sum()
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        let name = path.display();
        let text = crate::packed::read_to_string(path)
            .map_err(|error| format!("Could not open {name}: {error}"))?;
        let mut document =
            Self::parse(&text).map_err(|error| format!("Could not read {name}: {error}"))?;
        let folder = folder_of(path);
        document.change_files(&mut |file| *file = folder.join(&file));
        Ok(document)
    }

    /// Goes through every file that the scene and the others with it name.
    pub fn change_files(&mut self, change: &mut impl FnMut(&mut PathBuf)) {
        let reusables = self.reusables.iter_mut();
        let reusables = reusables.map(|known| &mut Arc::make_mut(known).object);
        for object in self.objects.iter_mut().chain(reusables) {
            object.models_mut().into_iter().for_each(&mut *change);
            if let Some(file) = object.sky.as_mut().and_then(|sky| sky.file.as_mut()) {
                change(file);
            }
        }
        for image in &mut self.images {
            change(&mut Arc::make_mut(image).file);
        }
        for asset in &mut self.files {
            change(&mut Arc::make_mut(asset).file);
        }
        for sound in (self.sounds.iter_mut()).filter(|sound| sound.has_file()) {
            change(&mut Arc::make_mut(sound).file);
        }
        if let Some(icon) = &self.export.icon {
            let mut icon = icon.clone();
            change(&mut icon);
            Arc::make_mut(&mut self.export).icon = Some(icon);
        }
        for other in &mut self.others {
            other.change_files(change);
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut document: Self = serde_json::from_str(text).map_err(|error| error.to_string())?;
        if document.version > VERSION {
            return Err(NEWER.into());
        }
        // Older files have the sun and the sky in the world.
        if document.version < WITH_SKY {
            #[derive(Deserialize)]
            struct Old {
                #[serde(default)]
                world: Lighting,
            }
            let old: Old = serde_json::from_str(text).map_err(|error| error.to_string())?;
            document.add(old.world.objects().into());
        }
        if document.version < WITH_SHARED {
            document.join_code();
        }
        for known in &mut document.reusables {
            if known.object.sway.is_nan() {
                let known = Arc::make_mut(known);
                known.object.sway = Object::new(known.object.shape).sway;
            }
        }
        document.spread_shared();
        document.lengthen();
        document.check()?;
        for other in &mut document.others {
            other.others.clear();
            other.lengthen();
            let checked = other.check();
            checked.map_err(|error| format!("the scene {:?}: {error}", other.name))?;
        }
        Ok(document)
    }

    /// Fills in what the file left out, and looks for what is wrong.
    fn check(&mut self) -> Result<(), String> {
        let sways = |object: &mut Object| {
            if object.sway.is_nan() {
                object.sway = Object::new(object.shape).sway;
            }
        };
        for object in &mut self.objects {
            let things = object.generation.iter_mut();
            things.flat_map(Generation::objects_mut).for_each(sways);
            sways(object);
            if object.shape == Shape::Terrain {
                object
                    .terrain
                    .get_or_insert_with(|| Terrain::default().into());
            }
            if object.shape == Shape::Volume {
                object.volume.get_or_insert_default();
            }
            if object.shape == Shape::Sound {
                object.sound.get_or_insert_default();
            }
        }
        self.objects.iter().try_for_each(Object::check)?;
        // A script that makes a scene can leave out how the sun stands. One that was turned by hand stays so.
        let suns = self.objects.iter_mut();
        suns.filter(|sun| sun.rotation == Vec3::ZERO)
            .for_each(Object::follow_daylight);
        let had_small_nodes = self.version < WITH_LARGE_NODES;
        if self.version < WITH_FILES {
            self.register_files();
        }
        self.check_files()?;
        self.version = VERSION;
        self.engine = None;
        if let Some(View { from, to }) = self.view
            && !(from.is_finite() && to.is_finite() && from.distance(to) > 0.01)
        {
            self.view = None;
        }
        self.check_clips()?;
        self.check_scripts()?;
        self.check_sounds()?;
        self.check_screens()?;
        self.check_mixer()?;
        self.check_reusables()?;
        self.check_materials()?;
        if had_small_nodes {
            for material in &mut self.materials {
                if let Source::Nodes { graph, draft } = &mut Arc::make_mut(material).source {
                    let graphs = std::iter::once(graph).chain(draft);
                    graphs.for_each(crate::graph_ui::uncover);
                }
            }
        }
        Ok(())
    }

    fn check_clips(&mut self) -> Result<(), String> {
        for (index, clip) in self.clips.iter().enumerate() {
            if !(clip.length > 0.0 && clip.length <= LONGEST) {
                return Err(format!("the clip {:?} has a wrong length", clip.name));
            }
            if self.clips[..index].iter().any(|other| other.id == clip.id) {
                return Err(format!("the clip {:?} has the id of another", clip.name));
            }
        }
        for object in &mut self.objects {
            // Everything else relies on keys being in order, with nothing left over.
            object.tracks.retain(|track| {
                !track.keys.is_empty() && self.clips.iter().any(|clip| clip.id == track.clip)
            });
            for track in &mut object.tracks {
                let is_right = track.keys.iter().all(|key| {
                    (0.0..=LONGEST).contains(&key.time)
                        && key.value.is_finite()
                        && (track.property != Property::Scale || key.value.min_element() > 0.0)
                });
                if !is_right {
                    let name = track.property.name();
                    return Err(format!("{:?} has a wrong key for {name}", object.name));
                }
                track.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
                track.keys.dedup_by(|a, b| a.time == b.time);
            }
        }
        Ok(())
    }

    /// Lets instances keep their values when parameters of the material get other names. `renamed`
    /// has the old and the new names, and whether something else still has the old one.
    pub fn rename_values(&mut self, material: u32, renamed: &[(String, String, bool)]) {
        let mut parents = vec![material];
        while let Some(known) = parents.pop() {
            for asset in &mut self.materials {
                let is_instance =
                    matches!(asset.source, Source::Instance { parent, .. } if parent == known);
                if !is_instance {
                    continue;
                }
                parents.push(asset.id);
                let Source::Instance { values, .. } = &mut Arc::make_mut(asset).source else {
                    continue;
                };
                let old = values.clone();
                for (name, _, _) in renamed.iter().filter(|(.., is_left)| !is_left) {
                    values.remove(name);
                }
                for (name, new, _) in renamed {
                    if let Some(value) = old.get(name) {
                        values.insert(new.clone(), value.clone());
                    }
                }
            }
        }
    }

    fn check_materials(&mut self) -> Result<(), String> {
        let mut ids = HashSet::from([0]);
        for material in &mut self.materials {
            let material = Arc::make_mut(material);
            let name = &material.name;
            if !ids.insert(material.id) {
                return Err(format!("the material {name:?} has the id of another"));
            }
            if let Source::Nodes { graph, draft } = &mut material.source {
                for graph in std::iter::once(graph).chain(draft) {
                    let fixed = graph.repair();
                    fixed.map_err(|error| format!("the material {name:?} is wrong: {error}"))?;
                }
            }
        }
        for material in &self.materials {
            if material.resolve(&self.materials).is_none() {
                let name = &material.name;
                return Err(format!("the material instance {name:?} has no parent"));
            }
        }
        let mut ids = HashSet::from([0]);
        if let Some(image) = self.images.iter().find(|image| !ids.insert(image.id)) {
            return Err(format!("the image {:?} has the id of another", image.name));
        }
        self.link_functions();
        Ok(())
    }

    pub fn clip(&self, id: u32) -> Option<&Clip> {
        self.clips.iter().find(|clip| clip.id == id)
    }

    /// Adds an empty clip and returns its id.
    pub fn add_clip(&mut self) -> u32 {
        let id = (1..)
            .find(|id| self.clip(*id).is_none())
            .expect("there are more numbers than clips");
        let mut number = self.clips.len() + 1;
        let name = loop {
            let name = format!("Clip {number}");
            if self.clips.iter().all(|clip| clip.name != name) {
                break name;
            }
            number += 1;
        };
        self.clips.push(Clip {
            id,
            name,
            ..Clip::default()
        });
        id
    }

    /// Removes a clip with all its keys.
    pub fn remove_clip(&mut self, id: u32) {
        self.clips.retain(|clip| clip.id != id);
        for object in &mut self.objects {
            object.tracks.retain(|track| track.clip != id);
        }
    }

    /// The object as it is at a time: with its name and keys, but its values from the keys.
    pub fn posed(&self, object: &Object, moves: Moves, time: f32) -> Object {
        let mut posed = object.clone();
        if let Some(animated) = Animated::new(self, object, moves) {
            let now = animated.at(time);
            for property in Property::ALL {
                property.set(&mut posed, property.of(&now));
            }
        }
        posed
    }

    /// If an older Maximus wrote the file and could not read the new one, a copy of it is kept.
    /// Returns where.
    pub fn save(&self, path: &Path) -> Result<Option<PathBuf>, String> {
        let failed = |error: String| format!("Could not save {}: {error}", path.display());
        let mut document = self.for_file(path);
        let old = Written::read(path);
        let is_new = old
            .as_ref()
            .is_none_or(|old| old.version < document.version);
        if let Some(old) = &old
            && !is_new
        {
            document.engine = old.engine.clone();
        }
        let text =
            serde_json::to_string_pretty(&document).map_err(|error| failed(error.to_string()))?;
        let kept = old
            .filter(|old| is_new && old.engine != document.engine)
            .map(|old| old.keep(path))
            .transpose()
            .map_err(|error| {
                failed(format!("the file from before could not be copied: {error}"))
            })?;
        // Never leaves half a file behind.
        let part = path.with_extension("json.part");
        std::fs::write(&part, text + "\n")
            .and_then(|()| std::fs::rename(&part, path))
            .map_err(|error| failed(error.to_string()))?;
        Ok(kept)
    }

    /// How it is written to a file. Models, images and sounds near the file are named relative to it, so that a
    /// folder with all of them can be moved.
    pub fn for_file(&self, path: &Path) -> Self {
        let folder = folder_of(path);
        let mut document = self.clone();
        document.engine = Some(env!("CARGO_PKG_VERSION").into());
        document.gather_shared();
        document.change_files(&mut |file| {
            if let Ok(near) = file.strip_prefix(&folder) {
                *file = near.to_string_lossy().replace('\\', "/").into();
            }
        });
        document
    }

    /// The post process volumes that count, in order of their priority.
    pub fn volumes(&self) -> Vec<Volume> {
        let objects = self.objects.iter().filter(|object| !object.hidden);
        let volumes = objects.filter_map(|object| {
            let settings = object.volume.filter(|_| object.shape == Shape::Volume)?;
            Some(Volume {
                transform: object.transform(),
                settings,
            })
        });
        let mut volumes: Vec<_> = volumes.collect();
        volumes.sort_by(|a, b| a.settings.priority.total_cmp(&b.settings.priority));
        volumes
    }

    /// The files of its HDRIs.
    fn skies(&self) -> impl Iterator<Item = &PathBuf> {
        let objects = self.objects.iter();
        objects.filter_map(|object| object.sky.as_ref()?.file.as_ref())
    }

    /// True if the scene looks the same. Changes to materials only count once they are applied.
    pub fn looks_like(&self, other: &Self) -> bool {
        let same = |(a, b): (&Arc<MaterialAsset>, &Arc<MaterialAsset>)| {
            Arc::ptr_eq(a, b) || a.looks_like(b)
        };
        // A generator finds the surface that it places things on by its name.
        let has_generator = self
            .objects
            .iter()
            .any(|object| object.generation.is_some());
        // Folders only sort, and scripts and sounds wait for the game, so none draws anything else.
        // Nor does a name, and with it each letter that is typed would make the whole scene again.
        let object = |(a, b): (&Object, &Object)| {
            a == b || {
                let mut a = a.clone();
                if !has_generator {
                    a.name.clone_from(&b.name);
                }
                a.folder.clone_from(&b.folder);
                a.scripts.clone_from(&b.scripts);
                a.sound.clone_from(&b.sound);
                a.reusable = b.reusable;
                a == *b
            }
        };
        self.world == other.world
            && self.objects.len() == other.objects.len()
            && self.objects.iter().zip(&other.objects).all(object)
            && self.clips == other.clips
            && same_images(&self.images, &other.images)
            && self.materials.len() == other.materials.len()
            && self.materials.iter().zip(&other.materials).all(same)
    }

    /// A name that no object has yet, such as `Cube.001`.
    #[cfg(test)]
    fn free_name(&self, name: &str) -> String {
        let names = self.objects.iter().map(|object| object.name.clone());
        free_name(name, &names.collect(), &mut HashMap::new())
    }

    /// Adds objects, each with a name that no other has.
    pub fn add(&mut self, objects: Vec<Object>) {
        let names = self.objects.iter().map(|object| object.name.clone());
        let mut names: HashSet<String> = names.collect();
        let mut next = HashMap::new();
        let first = self.objects.len();
        let mut renamed = HashMap::new();
        for mut object in objects {
            let name = free_name(&object.name, &names, &mut next);
            names.insert(name.clone());
            let before = std::mem::replace(&mut object.name, name.clone());
            renamed.entry(before).or_insert(name);
            self.objects.push(object);
        }
        // A copy of a sword stays with the copy of the one who holds it.
        for attached in (self.objects[first..].iter_mut()).filter_map(|new| new.attached.as_mut()) {
            if let Some(name) = renamed.get(&attached.to) {
                attached.to.clone_from(name);
            }
        }
    }
}

/// `next` remembers which number to try first after each name, because many objects can be added
/// at once.
fn free_name(name: &str, taken: &HashSet<String>, next: &mut HashMap<String, u32>) -> String {
    if !taken.contains(name) {
        return name.into();
    }
    let base = match name.rsplit_once('.') {
        Some((base, end)) if end.len() >= 3 && end.parse::<u32>().is_ok() => base,
        _ => name,
    };
    let number = next.entry(base.into()).or_insert(1);
    loop {
        let name = format!("{base}.{number:03}");
        *number += 1;
        if !taken.contains(&name) {
            return name;
        }
    }
}

/// The most images that every graphics card can choose from.
const MOST_IMAGES: usize = 256;

/// Where each image of a model is in the list, and those that have to be added at its end. Models that use
/// the same image share it, also if each has its own copy of the file.
fn shared_images(known: &[Arc<Image>], images: &[Arc<Image>]) -> (Vec<usize>, Vec<Arc<Image>>) {
    let mut new: Vec<Arc<Image>> = Vec::new();
    let places = images.iter().map(|image| {
        let mut all = known.iter().chain(&new);
        let same = all.position(|other| Arc::ptr_eq(other, image) || other.levels == image.levels);
        same.unwrap_or_else(|| {
            new.push(image.clone());
            known.len() + new.len() - 1
        })
    });
    (places.collect(), new)
}

/// The folder that a file is in.
pub fn folder_of(path: &Path) -> PathBuf {
    let path = absolute(path).unwrap_or_else(|_| path.into());
    path.parent().map_or_else(PathBuf::new, PathBuf::from)
}

/// An image of `Document::images` that was read, or could not be.
struct Picture {
    path: PathBuf,
    changed: Stamp,
    read: Option<ReadImage>,
}

/// A character as it is seen at a moment.
pub struct Bent<'a> {
    meshes: Vec<&'a Mesh>,
    joints: Vec<Mat4>,
    reach: (Vec3, f32),
    rig: Arc<Rig>,
    /// How strong the shapes of its face are.
    strengths: Vec<f32>,
}

impl Bent<'_> {
    /// Some of its points, enough to draw a line around it.
    pub fn points(&self) -> impl Iterator<Item = Vec3> {
        const MOST: usize = 4000;
        let count: usize = self.meshes.iter().map(|mesh| mesh.skin.len()).sum();
        let vertices = self.meshes.iter().flat_map(|mesh| &mesh.skin);
        let some = vertices.step_by(count.div_ceil(MOST).max(1));
        some.map(|vertex| vertex.moved(&self.joints).0)
    }

    /// Like `Library::hit`.
    pub fn hit(&self, from: Vec3, along: Vec3) -> Option<f32> {
        let (center, radius) = self.reach;
        let near = along.dot(center - from) / along.length_squared();
        if (from + along * near).distance(center) > radius {
            return None;
        }
        let meshes = self.meshes.iter();
        let hits = meshes.filter_map(|mesh| {
            let skin = faces::shaped(mesh, &self.rig.face, &self.strengths);
            mesh.bent(&skin, &self.joints).hit(from, along)
        });
        hits.min_by(f32::total_cmp)
    }
}

/// A file with animations for the models of other files.
struct LoadedAnimations {
    path: PathBuf,
    read: Arc<ReadModel>,
}

/// A model of the open scene.
struct Loaded {
    path: PathBuf,
    read: Arc<ReadModel>,
    pieces: Vec<LoadedPiece>,
}

/// The meshes of every shape, and the models of the open scene. Making or reading them takes a
/// moment, so it is done once.
pub struct Library {
    meshes: Vec<Arc<Mesh>>,
    /// How many of them belong to shapes. The rest are from models.
    own_meshes: usize,
    /// A rectangular lamp.
    panel: Look,
    /// In the order of `SHAPES`.
    shapes: Vec<Look>,
    models: Vec<Loaded>,
    /// The models in the assets, whether the scene uses them or not. Only those that it does are
    /// among the meshes and images here, which the graphics card gets.
    assets: HashMap<PathBuf, Arc<ReadModel>>,
    /// Those that the scene can't use, such as with too much detail. That was said once.
    refused: HashSet<PathBuf>,
    animations: Vec<LoadedAnimations>,
    /// The characters that were asked for. Finding out how far one reaches takes a moment.
    casts: Mutex<HashMap<CastKey, Option<Arc<Cast>>>>,
    images: Vec<Arc<Image>>,
    pictures: Vec<Picture>,
    /// The HDRIs of skies.
    environments: Vec<(PathBuf, Arc<Environment>)>,
    /// What all of these are from, and what other scenes need.
    files: ReadFiles,
    /// The most bytes that all vertices, or all indices, can take.
    pub largest_buffer: u64,
    /// Where compressed textures are kept from one start to the next, if anywhere.
    pub cache: Option<TextureCache>,
    /// Stands for a model whose file can't be read: an empty box.
    missing: Look,
    /// What generators placed.
    pub made: procedural::Cache,
    /// What materials moved.
    pub displaced: displacement::Cache,
    /// The pieces of what can break.
    pub cuts: fracture::Cuts,
}

/// The mesh of what shines in a rectangular lamp, in `Library`. Its back comes next.
const PANEL: usize = 11;

impl Library {
    pub fn new() -> Self {
        let random = &mut Random::new(7);
        let (wood, crown) = mesh::tree(random, 2200);
        let rock = mesh::bumpy_sphere(24, |d| {
            1.0 + 0.18 * (d.x * 4.0 + 1.0).sin() * (d.z * 3.0).cos() + 0.07 * (d.y * 9.0).sin()
        });
        let [body, dark_parts] = mesh::camera();
        let [panel, panel_back] = mesh::panel();
        let meshes: Vec<_> = [
            mesh::plane(),
            mesh::cube(),
            mesh::sphere(32),
            mesh::torus(64, 0.25),
            mesh::post(24),
            rock,
            wood,
            crown,
            mesh::grass(random, 60),
            body,
            dark_parts,
            panel,
            panel_back,
        ]
        .into_iter()
        .map(|mesh| Arc::new(mesh.with_lods()))
        .collect();
        Self {
            shapes: SHAPES
                .iter()
                .map(|(_, shape)| {
                    let parts = shape.meshes().iter().map(|&mesh| (mesh, None));
                    let mut look = Look::new(parts.collect(), &meshes);
                    if shape.is_far() {
                        look.corners = [Vec3::splat(-0.3), Vec3::splat(0.3)];
                    }
                    if matches!(shape, Shape::Generator | Shape::Volume | Shape::Sound) {
                        look.corners = procedural::HALF_BOX;
                        look.outer_points = outer_points(mesh::cube().vertices.iter());
                    }
                    look
                })
                .collect(),
            panel: Look::new(
                vec![
                    (PANEL, None),
                    (PANEL + 1, Some(Material::plain([0.02; 3], 0.6))),
                ],
                &meshes,
            ),
            models: Vec::new(),
            assets: HashMap::new(),
            refused: HashSet::new(),
            animations: Vec::new(),
            casts: Mutex::default(),
            own_meshes: meshes.len(),
            images: Vec::new(),
            pictures: Vec::new(),
            environments: Vec::new(),
            files: ReadFiles::new(),
            // What every graphics card has.
            largest_buffer: 128 << 20,
            cache: None,
            missing: Look {
                meshes: Vec::new(),
                corners: [Vec3::splat(-0.5), Vec3::splat(0.5)],
                outer_points: outer_points(mesh::cube().vertices.iter()),
            },
            meshes,
            made: procedural::Cache::default(),
            displaced: displacement::Cache::default(),
            cuts: fracture::Cuts::default(),
        }
    }

    /// A shape as a mesh that can be modelled.
    pub fn solid(&self, shape: Shape) -> Option<Solid> {
        let mesh = shape.can_be_modelled().then(|| shape.meshes()[0])?;
        let solid = Solid::from_mesh(&self.meshes[mesh]);
        // A post has no ends, which are only missed once it is taken apart.
        match shape {
            Shape::Post => {
                let all = (0..solid.points.len() as u32).collect();
                Some(solid.fill(&all).map_or(solid, |(closed, _)| closed))
            }
            _ => Some(solid),
        }
    }

    /// Reads a model, unless it is known and still the same. Returns what the file has that is not shown.
    fn load(&mut self, path: &Path) -> Result<Vec<&'static str>, String> {
        let known = self.models.iter().position(|model| model.path == path);
        if let Some(known) = known.map(|known| &self.models[known])
            && known.read.is_current()
        {
            return Ok(known.read.notes.clone());
        }
        let model = self.files.model(path, self.cache.as_ref())?;
        let first_mesh = self.meshes.len();
        let (places, new_images) = shared_images(&self.images, &model.images);
        if self.images.len() + self.pictures.len() + new_images.len() > MOST_IMAGES {
            return Err(format!(
                "{} has too many images: a scene can have {MOST_IMAGES} different ones",
                path.display()
            ));
        }
        // To put back what the others have, if this one is refused.
        let before = self.meshes.clone();
        self.meshes.extend(model.meshes.iter().cloned());
        let too_large = |meshes: &[Arc<Mesh>]| {
            let bytes = meshes.iter().map(|mesh| mesh.bytes());
            let bytes = bytes.fold([0; 2], |sum, new| [sum[0] + new[0], sum[1] + new[1]]);
            bytes.iter().any(|&bytes| bytes > self.largest_buffer)
        };
        if too_large(&self.meshes) {
            // Better slow to draw than not at all. Counts for every model, because they share the room.
            for mesh in &mut self.meshes[self.own_meshes..] {
                *mesh = Arc::new(Mesh::clone(mesh).without_lods());
            }
        }
        if too_large(&self.meshes) {
            self.meshes = before;
            return Err(format!(
                "{} has too much detail for this graphics card",
                path.display()
            ));
        }
        self.images.extend(new_images);
        self.made.clear();
        self.forget_casts();
        if let Some(known) = known {
            self.models.remove(known);
        }
        let notes = model.notes.clone();
        self.models.push(Loaded {
            path: path.into(),
            pieces: model.pieces_at(first_mesh, &places),
            read: model,
        });
        Ok(notes)
    }

    /// Reads the animations of a file, unless they are known and still the same. Its meshes aren't used.
    pub fn load_animations(&mut self, path: &Path) -> Result<Vec<String>, String> {
        let known = self.animations.iter().position(|known| known.path == path);
        let is_current = |known: &usize| self.animations[*known].read.is_current();
        let known = match known.filter(is_current) {
            Some(known) => known,
            None => {
                let read = self.files.model(path, self.cache.as_ref())?;
                self.forget_casts();
                self.animations.retain(|known| known.path != path);
                let path = path.into();
                self.animations.push(LoadedAnimations { path, read });
                self.animations.len() - 1
            }
        };
        let animations = self.animations[known].read.animations.iter();
        let names: Vec<_> = animations.map(|animation| animation.name.clone()).collect();
        if names.is_empty() {
            return Err(format!("{} has no animations", path.display()));
        }
        Ok(names)
    }

    /// Reads a model for the assets, unless it is known and still the same.
    pub fn read_asset(&mut self, path: &Path) -> Result<Arc<ReadModel>, String> {
        let read = self.files.model(path, self.cache.as_ref())?;
        self.assets.insert(path.into(), read.clone());
        self.refused.remove(path);
        Ok(read)
    }

    /// A model of the assets, if it could be read.
    pub fn asset(&self, path: &Path) -> Option<&Arc<ReadModel>> {
        self.assets.get(path)
    }

    /// Whether the scene can use a model at once.
    pub fn has_model(&self, path: &Path) -> bool {
        self.models.iter().any(|model| model.path == path)
    }

    pub fn has_animations(&self, path: &Path) -> bool {
        self.animations.iter().any(|known| known.path == path)
    }

    /// Whether a model of the assets could be read, and was not refused since.
    pub fn can_load(&self, path: &Path) -> bool {
        self.assets.contains_key(path) && !self.refused.contains(path)
    }

    /// Lets the scene use a model of the assets, or only its animations.
    pub fn load_used(&mut self, path: &Path, only_animations: bool) -> Result<(), String> {
        let loaded = match only_animations {
            true => self.load_animations(path).map(|_| ()),
            false => self.load(path).map(|_| ()),
        };
        if loaded.is_err() {
            self.refused.insert(path.into());
        }
        loaded
    }

    /// Reads a model again where the scene uses it, if its file was changed. Returns true if it was.
    pub fn reload(&mut self, path: &Path) -> Result<bool, String> {
        let mut known = self.models.iter().filter(|model| model.path == path);
        let is_old = known.any(|model| !model.read.is_current());
        if is_old {
            self.load(path)?;
        }
        let mut known = self.animations.iter().filter(|known| known.path == path);
        let has_old = known.any(|known| !known.read.is_current());
        if has_old {
            self.load_animations(path)?;
        }
        Ok(is_old || has_old)
    }

    fn forget_casts(&mut self) {
        self.casts = Mutex::default();
    }

    /// The skeleton and the animations of an object, if it has some.
    pub fn cast(&self, object: &Object) -> Option<Arc<Cast>> {
        if object.shape != Shape::Model || object.mesh.is_some() {
            return None;
        }
        let path = object.model.as_ref()?;
        let (in_place, files) = match &object.animator {
            Some(animator) => (animator.leaves_out_way(), animator.files.clone()),
            None => (true, Vec::new()),
        };
        let key = (path.clone(), object.piece, in_place, files);
        let mut casts = self.casts.lock().unwrap_or_else(PoisonError::into_inner);
        let cast = casts
            .entry(key)
            .or_insert_with_key(|(_, _, in_place, files)| {
                let model = self.models.iter().find(|model| model.path == *path)?;
                let piece = model.pieces.get(object.piece)?;
                let rig = piece.rig.as_ref()?;
                let more = files.iter().filter_map(|file| {
                    let known = self.animations.iter().find(|known| known.path == *file)?;
                    Some(&known.read)
                });
                let files = std::iter::once(&model.read).chain(more);
                let animations: Vec<_> = files.flat_map(|file| &file.animations).cloned().collect();
                let meshes = piece.look.meshes.iter();
                let meshes: Vec<_> = meshes.map(|(mesh, _)| &self.meshes[*mesh]).collect();
                // Without a part that moves by itself, the way that it goes is what is meant.
                let in_place = *in_place && rig.bends;
                Some(Arc::new(Cast::new(rig, &animations, &meshes, in_place)))
            });
        cast.clone()
    }

    /// Reads an image for materials, unless it is known and still the same.
    pub fn load_image(&mut self, path: &Path) -> Result<Arc<Image>, String> {
        let known = self.pictures.iter().position(|known| known.path == path);
        if let Some(known) = known.map(|known| &self.pictures[known])
            && known.changed.is_current()
            && let Some(read) = &known.read
        {
            return Ok(read.image.clone());
        }
        if known.is_none() && self.images.len() + self.pictures.len() >= MOST_IMAGES {
            return Err(format!(
                "{} is one image too many: a scene can have {MOST_IMAGES}",
                path.display()
            ));
        }
        let changed = Stamp::of(path);
        let read = self.files.image(path, self.cache.as_ref());
        let picture = Picture {
            path: path.into(),
            changed,
            read: read.as_ref().ok().cloned(),
        };
        match known {
            Some(known) => self.pictures[known] = picture,
            None => self.pictures.push(picture),
        }
        read.map(|read| read.image)
    }

    fn picture(&self, path: &Path) -> Option<&ReadImage> {
        let mut pictures = self.pictures.iter();
        pictures.find(|known| known.path == path)?.read.as_ref()
    }

    /// A small version of the image in a file, if it was read.
    pub fn small_image(&self, path: &Path) -> Option<&Arc<Image>> {
        self.picture(path).map(|read| &read.small)
    }

    /// Reads an HDRI, unless it is known and still the same.
    pub fn load_environment(&mut self, path: &Path) -> Result<Arc<Environment>, String> {
        let environment = self.files.sky(path)?;
        self.environments.retain(|known| known.0 != path);
        self.environments.push((path.into(), environment.clone()));
        Ok(environment)
    }

    /// The HDRI in a file, if it was read.
    pub fn environment(&self, path: &Path) -> Option<&Arc<Environment>> {
        let mut known = self.environments.iter();
        known.find(|known| known.0 == path).map(|known| &known.1)
    }

    /// The image in a file, if it was read.
    pub fn image(&self, path: &Path) -> Option<&Arc<Image>> {
        self.picture(path).map(|read| &read.image)
    }

    fn image_and_file(&self, document: &Document, id: u32) -> Option<(Arc<Image>, PathBuf)> {
        let file = &document.image(id)?.file;
        Some((self.image(file)?.clone(), file.clone()))
    }

    /// Reads the models and images of a scene, and leaves out all others. Returns what went wrong.
    pub fn load_all(&mut self, document: &Document) -> Vec<String> {
        self.load_with_steps(document, &[])
    }

    /// The same, and also what steps to undo or redo have on top of that. What is missing of those was
    /// said before.
    pub fn load_with_steps(&mut self, document: &Document, steps: &[&Document]) -> Vec<String> {
        self.models.clear();
        self.assets.clear();
        self.refused.clear();
        self.animations.clear();
        self.forget_casts();
        self.images.clear();
        self.meshes.truncate(self.own_meshes);
        self.pictures.clear();
        self.environments.clear();
        self.made.clear();
        let own = files_of(&[document]);
        let more = files_of(steps);
        let documents = std::iter::once(&document).chain(steps);
        let assets = documents.flat_map(|document| document.files_of_kind(FileKind::Model));
        let mut seen = HashSet::new();
        let assets = assets.map(|asset| asset.file.as_path());
        let assets: Vec<_> = assets.filter(|path| seen.insert(*path)).collect();
        let all = Files {
            models: [&own.models[..], &more.models, &assets].concat(),
            animations: [&own.animations[..], &more.animations].concat(),
            images: [&own.images[..], &more.images].concat(),
            skies: [&own.skies[..], &more.skies].concat(),
        };
        self.files.open_scene(all, self.cache.as_ref());
        let mut errors = self.load_files(&own);
        self.load_files(&more);
        for asset in document.files_of_kind(FileKind::Model) {
            // What the scene uses was said to be missing already.
            if let Err(error) = self.read_asset(&asset.file)
                && !errors.contains(&error)
            {
                errors.push(error);
            }
        }
        for path in assets {
            let _ = self.read_asset(path);
        }
        // What went wrong with these is among the errors, or was said before.
        let used = own.models.iter().chain(&more.models);
        let refused = used.filter(|path| !self.has_model(path));
        self.refused = refused.map(|path| path.to_path_buf()).collect();
        let used = own.animations.iter().chain(&more.animations);
        let refused = used.filter(|path| !self.has_animations(path));
        let refused: Vec<_> = refused.map(|path| path.to_path_buf()).collect();
        self.refused.extend(refused);
        errors
    }

    fn load_files(&mut self, files: &Files) -> Vec<String> {
        let mut errors = Vec::new();
        for path in &files.models {
            errors.extend(self.load(path).err());
        }
        for path in &files.animations {
            errors.extend(self.load_animations(path).err());
        }
        for path in &files.images {
            errors.extend(self.load_image(path).err());
        }
        for path in &files.skies {
            errors.extend(self.load_environment(path).err());
        }
        errors
    }

    /// Whether a file that was imported has animations, but nothing to see.
    pub fn is_only_animations(&self, path: &Path) -> bool {
        let Ok(path) = full_path(path) else {
            return false;
        };
        let known = self.asset(&path);
        known.is_some_and(|read| read.shown().next().is_none() && !read.animations.is_empty())
    }

    /// Lets go of what was kept for scenes that aren't open.
    pub fn forget_others(&mut self) {
        self.displaced.clear();
        self.cuts.clear();
        self.files.forget_others();
    }

    /// Reads a model. Returns an object for each of its pieces, placed as in the file, and what
    /// the file has that is not shown.
    pub fn import(&mut self, path: &Path) -> Result<(Vec<Object>, Vec<&'static str>), String> {
        let path = full_path(path)?;
        let notes = self.load(&path)?;
        let known = self.models.iter().find(|model| model.path == path);
        let mut objects = known.map_or_else(Vec::new, |known| known.read.objects(&path));
        if objects.is_empty() {
            return Err(only_animations(&path));
        }
        for object in &mut objects {
            object.animator = self.usual_animator(object);
        }
        Ok((objects, notes))
    }

    /// What the meshes of a character take, also where its vertices were in the frame before.
    fn bytes_of_pose(&self, parts: &[(usize, Option<Material>)]) -> u64 {
        2 * bytes_of(parts.iter().map(|(mesh, _)| &self.meshes[*mesh]))
    }

    /// What moves the objects that play animations, by their places among all objects, and which copy of
    /// its meshes each shares with others, if any. Those that there is no room for are missing. Also what
    /// all copies take of the room.
    fn actors(
        &self,
        document: &Document,
        objects: &[(usize, (usize, &Object))],
        characters: Option<&Characters>,
        room: u64,
    ) -> (HashMap<usize, (Actor, Option<Shared>)>, u64) {
        let mut found = Vec::new();
        let mut wishes = Vec::new();
        // Who something hangs on.
        let holders: HashSet<usize> = document
            .objects
            .iter()
            .enumerate()
            .filter_map(|(place, object)| match characters {
                Some(characters) => characters.hold(place),
                None => object
                    .attached
                    .as_ref()
                    .and(self.hold(document, object))
                    .map(|(hold, _)| hold),
            })
            .map(|hold| hold.owner)
            .collect();
        for &(place, (number, object)) in objects {
            if object.mesh.is_some() {
                continue;
            }
            let is_made = place >= document.objects.len();
            let actor = match characters.filter(|_| !is_made) {
                Some(characters) => characters.moved(place).cloned(),
                None => object.animator.as_ref().and_then(|animator| {
                    let cast = self.cast(object)?;
                    Some(Actor::new(cast, animator, 0.0).live(animator, place))
                }),
            };
            let Some(actor) = actor else { continue };
            let parts = &self.look(object).meshes;
            let animator = object.animator.as_ref();
            let played = animator.and_then(|animator| {
                let clip = actor.cast.find(&animator.clip)?;
                let clips = &actor.cast.clips;
                let at = clips.iter().position(|known| Arc::ptr_eq(known, clip))?;
                Some((animator, at, clip.length().max(1e-3)))
            });
            // It looks the same as if it stood still, except for what its face does, which copies without
            // an animation don't show.
            if is_made && played.is_none() {
                continue;
            }
            let kind = played.map(|(animator, clip, _)| crowds::Kind {
                meshes: parts.iter().map(|(mesh, _)| *mesh).collect(),
                cast: Arc::as_ptr(&actor.cast) as usize,
                clip,
                speed: animator.speed.to_bits(),
                repeats: animator.repeats,
                face: (animator.face.iter())
                    .map(|(name, strength)| (name.clone(), strength.to_bits()))
                    .collect(),
                blinks: animator.blinks,
            });
            let phase = played.map_or(0.0, |(animator, _, length)| {
                let start = animator.start / length;
                match (animator.repeats, is_made) {
                    // Copies all start alike, and would march in step.
                    (true, true) => (start + crate::scene::random_of(number)).fract(),
                    (true, false) => start.fract(),
                    (false, _) => start.min(1.0),
                }
            });
            let swings = animator.is_some_and(|animator| !animator.loose.is_empty());
            let ends = animator.is_some_and(|animator| !animator.repeats);
            let is_alone = swings || ends || !object.scripts.is_empty() || holders.contains(&place);
            wishes.push(crowds::Wish {
                kind,
                phase,
                bytes: self.bytes_of_pose(parts),
                needs: match is_alone {
                    _ if is_made => crowds::Needs::Shared,
                    true => crowds::Needs::Own,
                    false => crowds::Needs::Any,
                },
            });
            found.push((place, object, actor));
        }
        let mut copies = crowds::share(&wishes, room);
        // Surfaces that a material moves need room too, and come later.
        let displaces = || {
            document
                .objects
                .iter()
                .filter_map(|object| object.material)
                .any(|id| {
                    let found = document
                        .material(id)
                        .and_then(|one| one.resolve(&document.materials));
                    found.is_some_and(|(_, graph, values)| {
                        graph.with_values(&values).displacing().is_some()
                    })
                })
        };
        if room - crowds::taken(&wishes, &copies) < room / 4 && displaces() {
            copies = crowds::share(&wishes, room / 4 * 3);
        }
        let taken = crowds::taken(&wishes, &copies);
        let still = copies
            .iter()
            .filter(|copy| **copy == crowds::Copy::None)
            .count();
        if still > 0 {
            log::warn!("there is no room for the animations of {still} characters");
        }
        let moved = found.into_iter().zip(copies);
        let moved = moved.filter_map(|((place, object, actor), copy)| match copy {
            crowds::Copy::Own => Some((place, (actor, None))),
            crowds::Copy::Shared(kind, nearest, phase) => {
                let length = actor.cast.clips[kind.clip].length();
                let animator = Animator {
                    start: phase * length,
                    ..object.animator.clone()?
                };
                // All that share it blink at once.
                let shared = Actor::new(actor.cast, &animator, 0.0).live(&animator, place);
                Some((place, (shared, Some((kind, nearest)))))
            }
            crowds::Copy::None => None,
        });
        (moved.collect(), taken)
    }

    fn look(&self, object: &Object) -> &Look {
        if object.is_rectangular_lamp() {
            return &self.panel;
        }
        if let Some(index) = SHAPES.iter().position(|(_, shape)| *shape == object.shape) {
            return &self.shapes[index];
        }
        let mut models = self.models.iter();
        models
            .find(|model| Some(&model.path) == object.model.as_ref())
            .and_then(|model| model.pieces.get(object.piece))
            .map_or(&self.missing, |piece| &piece.look)
    }

    /// Before the object's own transform.
    pub fn outer_points<'a>(&'a self, object: &'a Object) -> &'a [Vec3] {
        if let Some(mesh) = &object.mesh {
            return &mesh.drawn().outer_points;
        }
        if let Some(terrain) = object.ground() {
            return &terrain.drawn().outer_points;
        }
        &self.look(object).outer_points
    }

    /// Points and triangles, before its own transform. As simple as they can be without moving
    /// the surface further than `error`.
    pub fn surface(&self, object: &Object, error: f32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let (mut points, mut triangles) = (Vec::new(), Vec::new());
        let meshes = match &object.mesh {
            Some(edited) => vec![&edited.drawn().mesh],
            None if object.ground().is_some() => {
                let ground = object.ground().into_iter();
                ground.flat_map(|ground| &ground.drawn().meshes).collect()
            }
            None => {
                let meshes = self.look(object).meshes.iter();
                meshes.map(|(mesh, _)| &self.meshes[*mesh]).collect()
            }
        };
        for mesh in meshes {
            let simple = mesh.lods.iter().rev().find(|lod| lod.error <= error);
            let indices = simple.map_or(&mesh.indices, |lod| &lod.indices);
            // Only the points that are left.
            let mut places = vec![None; mesh.vertices.len()];
            for triangle in indices.as_chunks::<3>().0 {
                triangles.push(triangle.map(|index| {
                    let index = index as usize;
                    *places[index].get_or_insert_with(|| {
                        points.push(Vec3::from(mesh.vertices[index].position));
                        points.len() as u32 - 1
                    })
                }));
            }
        }
        (points, triangles)
    }

    /// The box around an object, before its own transform.
    pub fn corners(&self, object: &Object) -> [Vec3; 2] {
        if let Some(mesh) = &object.mesh {
            return mesh.drawn().corners;
        }
        if let Some(terrain) = object.ground() {
            return terrain.drawn().corners;
        }
        self.look(object).corners
    }

    /// What the editor shows for a camera: the light parts, and the dark ones.
    pub fn camera_body(&self) -> [&Mesh; 2] {
        [9, 10].map(|mesh| &*self.meshes[mesh])
    }

    /// How far a ray goes until it hits an object, in lengths of `along`. Before the object's own
    /// transform.
    pub fn hit(&self, object: &Object, from: Vec3, along: Vec3) -> Option<f32> {
        if let Some(mesh) = &object.mesh {
            return mesh.drawn().mesh.hit(from, along);
        }
        if let Some(terrain) = object.ground() {
            return terrain.hit(from, along);
        }
        let meshes = self.look(object).meshes.iter();
        let hits = meshes.filter_map(|(mesh, _)| self.meshes[*mesh].hit(from, along));
        hits.min_by(f32::total_cmp)
    }

    /// The corner of its meshes that is closest to a place, if one is within `reach` and there are not
    /// more than `most`.
    pub fn corner_near(
        &self,
        object: &Object,
        transform: &Mat4,
        place: Vec3,
        reach: f32,
        most: usize,
    ) -> Option<Vec3> {
        let meshes: Vec<&Mesh> = match (&object.mesh, object.ground()) {
            (Some(mesh), _) => vec![&mesh.drawn().mesh],
            (None, Some(_)) => return None,
            // Its corners are elsewhere while it moves.
            _ if object.animator.is_some() => return None,
            _ => {
                let meshes = self.look(object).meshes.iter();
                meshes.map(|(mesh, _)| &*self.meshes[*mesh]).collect()
            }
        };
        if meshes.iter().map(|mesh| mesh.vertices.len()).sum::<usize>() > most {
            return None;
        }
        let corners = meshes.iter().flat_map(|mesh| &mesh.vertices);
        let corners = corners.map(|vertex| transform.transform_point3(vertex.position.into()));
        let near = corners.map(|corner| (corner, corner.distance_squared(place)));
        let near = near.filter(|(_, far)| *far < reach * reach);
        near.min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(corner, _)| corner)
    }

    /// What a new character plays. A building with a door that turns stays as it is until somebody chooses
    /// an animation, because what moves takes longer to draw.
    pub fn usual_animator(&self, object: &Object) -> Option<Animator> {
        let cast = self.cast(object).filter(|cast| cast.rig.bends)?;
        Some(Animator {
            clip: cast.usual(),
            loose: cast.usual_loose(),
            ..Animator::default()
        })
    }

    /// The meshes of a character as its animation bends them, before its own transform. Nothing for
    /// objects that don't bend.
    pub fn bent(&self, object: &Object, time: f32) -> Option<Bent<'_>> {
        let animator = object.animator.as_ref()?;
        let cast = self.cast(object)?;
        let playing = cast.playing(animator, 0.0);
        let joints = cast.rig.joints(&playing.pose(time, &cast.rig));
        let strengths = playing.face(time, &cast.rig);
        let meshes = self.look(object).meshes.iter();
        let meshes = meshes.map(|(mesh, _)| &*self.meshes[*mesh]).collect();
        let reach = cast.reach;
        Some(Bent {
            meshes,
            joints,
            reach,
            rig: cast.rig.clone(),
            strengths,
        })
    }

    /// Shapes with materials, only to look at those, in even light. `images` are the ids of those
    /// that the materials need. With a shape goes what moves its surface, if anything does, and the
    /// id of that material.
    pub fn stage(
        &self,
        document: &Document,
        images: impl Iterator<Item = u32>,
        make: impl FnOnce(&mut Maker) -> Vec<(Shape, Material, Mat4, Option<(u32, Graph)>)>,
    ) -> Scene {
        let lighting = Lighting {
            sun_height: 42.0,
            sun_direction: -38.0,
            fog: 0.0,
            ..Lighting::default()
        };
        let [sun, sky] = lighting.objects();
        let world = lighting.world();
        let path = |_| Camera::new(Vec3::Z, Vec3::ZERO);
        let even = move |_| scene_sky(&world, Some(&sun), sky.sky.as_ref(), false);
        let mut scene = Scene::new("stage", even, path);
        scene.meshes = self.meshes[..3].to_vec();
        let mut places = HashMap::new();
        for id in images {
            let file = document.image(id).map(|image| &image.file);
            if let Some(small) = file.and_then(|file| self.small_image(file))
                && !places.contains_key(&id)
            {
                places.insert(id, scene.images.len());
                scene.images.push(small.clone());
            }
        }
        let place = |id| places.get(&id).copied();
        let mut maker = Maker::new(&document.materials, &place);
        self.displaced.start(true);
        for (shape, material, transform, moved) in make(&mut maker) {
            let material = scene.material(material);
            let mesh = shape.meshes()[0];
            let moved = moved.and_then(|(id, graph)| {
                let made = self.displaced.displace(
                    &displacement::Order {
                        meshes: vec![self.meshes[mesh].clone()],
                        material: id,
                        graph: &graph,
                        // As if it were in the middle of the scene, and not turned.
                        transform: Mat4::from_scale(transform.to_scale_rotation_translation().0),
                        is_preview: true,
                    },
                    &|id| self.image_and_file(document, id),
                )?;
                scene_mesh(&mut scene, &made[0])
            });
            // The same in every picture of a material, whatever else is in the scene.
            scene.add(moved.unwrap_or(mesh), material, transform).random = 0.5;
        }
        scene.graphs = maker.graphs;
        scene.finish()
    }

    /// The pieces that an object breaks into.
    pub fn cut(&self, object: &Object, breaks: &Breaks) -> Option<Arc<fracture::Cut>> {
        let own = own_meshes(object);
        let parts: Vec<_> = match object.mesh.is_some() {
            true => own.iter().cloned().enumerate().collect(),
            false => {
                let meshes = self.look(object).meshes.iter();
                let meshes = meshes.map(|(mesh, _)| self.meshes[*mesh].clone());
                meshes.enumerate().collect()
            }
        };
        self.cuts.get(&parts, object.scale, breaks)
    }

    /// Before anything moves. `moves` says what does when time passes.
    pub fn scene(&self, document: &Document, moves: Moves) -> Scene {
        self.scene_in_play(document, moves, None, None)
    }

    /// The scene while it plays, with what falls in it, and with the characters that scripts let play
    /// something. Without those, each plays what was chosen for it.
    pub fn scene_in_play(
        &self,
        document: &Document,
        moves: Moves,
        physics: Option<&Physics>,
        characters: Option<&Characters>,
    ) -> Scene {
        let world = document.world.clone();
        let path = |_| Camera::new(vec3(3.3, 2.4, 4.4), vec3(0.0, 0.5, 0.0));
        let shown = |shape| {
            let mut objects = document.objects.iter();
            objects.find(|object| object.shape == shape && !object.hidden)
        };
        let sun = shown(Shape::Sun).cloned();
        let animated = (sun.as_ref()).and_then(|sun| Animated::new(document, sun, moves));
        let sky = shown(Shape::Sky).and_then(|object| object.sky.clone());
        let environment = (sky.as_ref())
            .filter(|sky| sky.source == SkySource::Hdri)
            .and_then(|sky| self.environment(sky.file.as_ref()?).cloned());
        let has_map = environment.is_some();
        let lighting = move |time: f32| {
            let posed = animated.as_ref().map(|animated| animated.at(time));
            let sun = posed.as_ref().or(sun.as_ref());
            scene_sky(&world, sun, sky.as_ref(), has_map)
        };
        let mut scene = Scene::new("scene", lighting, path);
        scene.environment = environment;
        scene.meshes = self.meshes.clone();
        scene.images = self.images.clone();
        let mut places = HashMap::new();
        for image in &document.images {
            if let Some(found) = self.image(&image.file) {
                places.insert(image.id, scene.images.len());
                scene.images.push(found.clone());
            }
        }
        let place = |id| match id {
            FILE_IMAGES.. => Some((id - FILE_IMAGES) as usize),
            _ => places.get(&id).copied(),
        };
        let mut maker = Maker::new(&document.materials, &place);
        // What the hair of models looks like, by what the file says.
        let mut hairs: Vec<(Material, Material)> = Vec::new();
        let bark = scene.material(Material::plain([0.16, 0.10, 0.065], 0.9));
        // After the others, so that those keep their places.
        let made = self.all_made(document);
        self.displaced.start(false);
        let find = |id| self.image_and_file(document, id);
        // The graphs that move something, with the values of instances in them.
        let mut displacing: HashMap<u32, Option<Graph>> = HashMap::new();
        let mut room = self.largest_buffer.saturating_sub(bytes_of(&scene.meshes));
        // Meshes that were modelled and terrains need room too, also those that come later.
        let mut counted = HashSet::new();
        let own = document.objects.iter().flat_map(own_meshes);
        let own = own.filter(|mesh| counted.insert(Arc::as_ptr(mesh)));
        room = room.saturating_sub(bytes_of(own));
        // Numbers of their own, so that they look the same when something is added to the scene.
        let made = made.iter().enumerate().flat_map(|(maker, made)| {
            let first = (maker + 1) * 1_000_003;
            let numbered = made.objects.iter().enumerate();
            numbered.map(move |(index, object)| (first + index, object))
        });
        let motion_of = |place: usize, object: &Object| {
            // Physics decides where something is that falls, whatever its keys say.
            if let Some(placed) = physics.and_then(|physics| physics.placed(place)) {
                return Some(Motion::Placed(placed));
            }
            let is_game = moves == Moves::Game;
            let animated = Animated::new(document, object, moves);
            let places = [Property::Location, Property::Rotation, Property::Scale];
            match animated.filter(|known| known.changes(&places)) {
                Some(animated) => Some(Motion::Keys(Arc::new(move |time| {
                    let playing = if is_game { time } else { 0.0 };
                    animated.at(time).transform_at(playing)
                }))),
                None => object.motion().filter(|_| is_game),
            }
        };
        // How something moves that a character holds.
        let held = |place: usize, object: &Object| {
            let (hold, actor) = match characters {
                Some(characters) => {
                    let hold = characters.hold(place)?;
                    (hold, characters.get(hold.owner)?.clone())
                }
                None => {
                    let (hold, cast) = self.hold(document, object)?;
                    let usual = Animator::default();
                    let animator = document.objects[hold.owner].animator.as_ref();
                    (hold, Actor::new(cast, animator.unwrap_or(&usual), 0.0))
                }
            };
            let owner = &document.objects[hold.owner];
            let (position, turn) = hold.place;
            let scale = physics.map_or(object.scale, |physics| physics.scale(place));
            Some(Motion::Held(Box::new(Held {
                owner: crate::scene::Object {
                    mesh: 0,
                    material: 0,
                    transform: owner.transform(),
                    motion: motion_of(hold.owner, owner),
                    sway: 0.0,
                    clear: 0.0,
                    random: 0.0,
                },
                rig: actor.cast.rig.clone(),
                playing: actor.playing,
                bone: hold.bone,
                place: (position, turn),
                scale,
                start: object.position,
            })))
        };
        // Nobody sees what is in a hand that isn't seen.
        let is_hidden_with = |place: usize, object: &Object| {
            let owner = match characters {
                Some(characters) => characters.hold(place).map(|hold| hold.owner),
                None if object.attached.is_none() => None,
                None => self.hold(document, object).map(|(hold, _)| hold.owner),
            };
            owner.is_some_and(|owner| document.objects[owner].hidden)
        };
        let objects = document.objects.iter().enumerate().chain(made).enumerate();
        let objects = objects.filter(|(_, (_, object))| {
            !object.hidden
                && !matches!(
                    object.shape,
                    Shape::Camera | Shape::Generator | Shape::Volume | Shape::Sound
                )
                && !object.shape.is_far()
        });
        let objects = objects
            .filter(|(place, (_, object))| {
                *place >= document.objects.len() || !is_hidden_with(*place, object)
            })
            .collect::<Vec<_>>();
        let (mut actors, taken) = self.actors(document, &objects, characters, room);
        room = room.saturating_sub(taken);
        // The meshes of each copy that many characters share, once it is there.
        let mut crowd: HashMap<Shared, Vec<usize>> = HashMap::new();
        // The meshes of pieces are many, and copies of an object share them.
        let mut pieces: HashMap<*const Mesh, usize> = HashMap::new();
        for (place, (number, object)) in objects {
            let is_own = place < document.objects.len();
            let falls = physics.and_then(|physics| physics.placed(place));
            let animated = Animated::new(document, object, moves).map(Arc::new);
            let changes = |properties: &[Property]| {
                animated.clone().filter(|known| known.changes(properties))
            };
            let shared = object.material.filter(|_| object.shape.has_material());
            let shared = shared.and_then(|id| maker.material(id));
            let material = scene.material(shared.unwrap_or_else(|| material(object)));
            if shared.is_none()
                && let Some(animated) = changes(match object.is_rectangular_lamp() {
                    true => &[Property::Color, Property::Power, Property::Scale],
                    false => &[Property::Color, Property::Rough, Property::Glow],
                })
            {
                let change = move |time| self::material(&animated.at(time));
                scene.changing_materials.push((material, Arc::new(change)));
            }
            let held = if is_own { held(place, object) } else { None };
            let motion = held.clone().or_else(|| motion_of(place, object));
            if object.shape == Shape::Decal && object.mesh.is_none() {
                scene.decals.push(crate::scene::Object {
                    mesh: 0,
                    material,
                    transform: object.transform(),
                    motion,
                    sway: 0.0,
                    clear: 0.0,
                    random: 0.5,
                });
                continue;
            }
            if object.shape == Shape::Water && object.mesh.is_none() {
                scene.waters.push(crate::scene::Object {
                    mesh: 0,
                    material,
                    transform: object.transform(),
                    motion,
                    sway: object.sway,
                    clear: object.reach,
                    random: 0.5,
                });
                continue;
            }
            if let Some(kind) = object.shape.particles().filter(|_| object.mesh.is_none()) {
                let settings = object.particle_settings().unwrap_or_default();
                let emitter = particles::Emitter {
                    kind,
                    source: crate::scene::Object {
                        mesh: 0,
                        material,
                        transform: object.transform(),
                        motion,
                        sway: object.sway,
                        clear: 0.0,
                        random: 0.5,
                    },
                    amount: object.power,
                    reach: object.reach,
                    settings,
                    seed: seed_of(&object.name, place),
                    said: characters
                        .and_then(|characters| characters.said(place))
                        .unwrap_or_default(),
                };
                if settings.light > 0.0 && !kind.fills() {
                    scene.lights.push(glow_of(&emitter, object));
                }
                scene.emitters.push(emitter);
                continue;
            }
            let own: Vec<_> = (own_meshes(object).iter())
                .filter_map(|mesh| Some((scene_mesh(&mut scene, mesh)?, None)))
                .collect();
            let is_own = object.mesh.is_some() || object.ground().is_some();
            let parts = match is_own {
                true => own.as_slice(),
                false => &self.look(object).meshes,
            };
            // With a skeleton, every object has meshes for itself, because each is in another pose, or
            // shares them with those in the same one.
            let mut posed = Vec::new();
            let mut hair = Vec::new();
            if let Some((Actor { cast, playing }, shared)) = actors.remove(&place) {
                let known = shared.as_ref().and_then(|shared| crowd.get(shared));
                if let Some(known) = known {
                    let own = parts.iter().map(|(_, own)| *own);
                    posed.extend(known.iter().copied().zip(own));
                } else {
                    posed.extend(parts.iter().map(|&(mesh, own)| {
                        scene.meshes.push(self.meshes[mesh].clone());
                        (scene.meshes.len() - 1, own)
                    }));
                    // What swings depends on where it is, so a shared one only follows the bones.
                    let animator = object.animator.iter().filter(|_| shared.is_none());
                    let chosen = animator.flat_map(|animator| &animator.loose);
                    let chosen: Vec<_> = chosen.collect();
                    let meshes = posed.iter().map(|(mesh, _)| *mesh);
                    let loose: Vec<_> = meshes
                        .filter_map(|mesh| {
                            let name = &scene.meshes[mesh].name;
                            let found = chosen.iter().find(|loose| loose.part == *name)?;
                            Some((mesh, Loose::clone(found)))
                        })
                        .collect();
                    let is_hair = |(_, loose): &&(usize, Loose)| loose.kind == Kind::Hair;
                    hair.extend(loose.iter().filter(is_hair).map(|(mesh, _)| *mesh));
                    // It can swing out as far as it is long.
                    let longest = loose.iter().map(|(mesh, _)| {
                        let [low, high] = scene.meshes[*mesh].corners();
                        low.distance(high)
                    });
                    let (middle, radius) = cast.reach;
                    scene.characters.push(Character {
                        rig: cast.rig.clone(),
                        playing,
                        meshes: posed.iter().map(|(mesh, _)| *mesh).collect(),
                        reach: (middle, radius + longest.fold(0.0, f32::max)),
                        loose,
                    });
                    if let Some(shared) = shared {
                        crowd.insert(shared, posed.iter().map(|(mesh, _)| *mesh).collect());
                    }
                }
            }
            let parts = if posed.is_empty() { parts } else { &posed };
            // What moves the surface of a mesh doesn't know about bones.
            let graph = object
                .material
                .filter(|_| shared.is_some() && posed.is_empty());
            let graph = graph.and_then(|id| {
                let graph = displacing.entry(id).or_insert_with(|| {
                    let (_, graph, values) = document.material(id)?.resolve(&document.materials)?;
                    graph.with_values(&values).displacing()
                });
                Some((id, graph.as_ref()?))
            });
            // The trunk of a tree has another material.
            let is_bark = |index: usize, own: &Option<_>| own.is_none() && index > 0 && !is_own;
            let displaced = graph.and_then(|(id, graph)| {
                let made = self.displaced.displace(
                    &displacement::Order {
                        meshes: (parts.iter().enumerate())
                            .filter(|(index, (_, own))| !is_bark(*index, own))
                            .map(|(_, (mesh, _))| scene.meshes[*mesh].clone())
                            .collect(),
                        material: id,
                        graph,
                        transform: match place < document.objects.len() {
                            true => object.transform(),
                            false => displacement::shared_scale(object.transform()),
                        },
                        is_preview: false,
                    },
                    &find,
                )?;
                let is_new =
                    |mesh: &&Arc<Mesh>| !scene.meshes.iter().any(|known| Arc::ptr_eq(known, mesh));
                let bytes = bytes_of(made.iter().filter(is_new));
                if bytes > room {
                    log::warn!("{} has no room for its displacement", object.name);
                    return None;
                }
                room -= bytes;
                let mut made = made.iter();
                let mut moved = Vec::new();
                for (index, (mesh, own)) in parts.iter().enumerate() {
                    let mesh = match is_bark(index, own) {
                        true => *mesh,
                        false => scene_mesh(&mut scene, made.next()?)?,
                    };
                    moved.push((mesh, *own));
                }
                Some(moved)
            });
            let parts = displaced.as_deref().unwrap_or(parts);
            let is_seen = object.shape != Shape::Lamp || object.lamp_visible;
            for (index, (mesh, own)) in parts.iter().enumerate().filter(|_| is_seen) {
                let material = match own {
                    Some(_) if shared.is_some() => material,
                    Some(own) if hair.contains(mesh) => {
                        let known = hairs.iter().find(|(known, _)| known == own);
                        let made = known.map(|(_, made)| *made).or_else(|| {
                            let made = maker.graph(&hair_graph(own), None)?;
                            hairs.push((*own, made));
                            Some(made)
                        });
                        scene.material(made.unwrap_or(*own))
                    }
                    Some(own) => scene.material(*own),
                    None if is_bark(index, own) => bark,
                    None => material,
                };
                let part = scene.add(*mesh, material, object.transform());
                // The same for all parts of an object.
                part.random = crate::scene::random_of(number);
                part.motion = motion.clone();
                part.sway = object.sway;
                part.clear = object.softness();
            }
            // What it breaks into. Too small to be seen until then, but there from the start, because the
            // graphics card takes a while for everything that comes later.
            let breaking = physics.and_then(|physics| Some((physics, physics.breaking()?)));
            if let Some((physics, look)) =
                breaking.and_then(|(physics, breaking)| Some((physics, breaking.look(place)?)))
            {
                let inside = look.breaks.inside.and_then(|id| maker.material(id));
                let inside = inside.unwrap_or_else(|| {
                    Material::plain(look.breaks.substance.traits().inside, 0.95)
                });
                let inside = scene.material(inside);
                let materials = parts.iter().enumerate().map(|(index, (_, own))| match own {
                    Some(_) if shared.is_some() => material,
                    Some(own) => scene.material(*own),
                    None if is_bark(index, own) => bark,
                    None => material,
                });
                let materials: Vec<_> = materials.collect();
                for (piece, fragment) in (look.first..).zip(&look.cut.fragments) {
                    let outside = fragment.outside.iter();
                    let outside =
                        outside.filter_map(|(part, mesh)| Some((materials.get(*part)?, mesh)));
                    let all = outside.chain(fragment.inside.iter().map(|mesh| (&inside, mesh)));
                    let all: Vec<_> = all
                        .map(|(material, mesh)| (*material, mesh.clone()))
                        .collect();
                    for (material, mesh) in all {
                        if mesh.indices.is_empty() {
                            continue;
                        }
                        let Some(placed) = physics.placed_piece(piece) else {
                            continue;
                        };
                        let mesh = pieces.entry(Arc::as_ptr(&mesh)).or_insert_with(|| {
                            scene.meshes.push(mesh.clone());
                            scene.meshes.len() - 1
                        });
                        let part = scene.add(*mesh, material, object.transform());
                        part.random = crate::scene::random_of(number);
                        part.motion = Some(Motion::Placed(placed));
                    }
                }
            }
            if object.shape == Shape::Lamp {
                let mut lamp = light(object);
                let start = (held.is_some()).then_some(object.position);
                let start = start.or(falls.as_ref().map(|placed| placed.start));
                let own_motion = object.motion().filter(|_| moves == Moves::Game);
                lamp.motion = held.or(falls.map(Motion::Placed)).or(own_motion);
                lamp.keys = animated.map(|animated| {
                    Arc::new(move |time| {
                        let light = light(&animated.at(time));
                        let position = start.unwrap_or(light.position);
                        Light { position, ..light }
                    }) as LightKeys
                });
                scene.lights.push(lamp);
            }
        }
        if let Some(breaking) = physics.and_then(Physics::breaking) {
            for (object, said) in breaking.clouds() {
                let kind = object.shape.particles().expect("made of particles");
                let material = scene.material(self::material(&object));
                let emitter = particles::Emitter {
                    kind,
                    source: crate::scene::Object {
                        mesh: 0,
                        material,
                        transform: object.transform(),
                        motion: None,
                        sway: 0.5,
                        clear: 0.0,
                        random: 0.5,
                    },
                    amount: object.power,
                    reach: object.reach,
                    settings: object.particle_settings().unwrap_or_default(),
                    seed: seed_of(&object.name, 0),
                    said,
                };
                if emitter.settings.light > 0.0 {
                    scene.lights.push(glow_of(&emitter, &object));
                }
                scene.emitters.push(emitter);
            }
        }
        scene.volumes = document.volumes();
        scene.graphs = maker.graphs;
        scene.finish()
    }
}

/// Always the same number for the same object, and another for its copies.
fn seed_of(name: &str, place: usize) -> u32 {
    // FNV-1a
    (place as u32).wrapping_mul(0x9e37_79b1)
        ^ (name.bytes()).fold(0x811c_9dc5, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        })
}

/// The light that fire and sparks throw on what is around them, as one lamp that flickers.
fn glow_of(emitter: &particles::Emitter, object: &Object) -> Light {
    let mut emitter = emitter.clone();
    // Only the scene itself knows where physics and scripts put things.
    let (motion, start) = match &emitter.source.motion {
        Some(Motion::Placed(placed)) => (emitter.source.motion.clone(), Some(placed.start)),
        Some(Motion::Held(held)) => (emitter.source.motion.clone(), Some(held.start)),
        _ => (None, None),
    };
    if motion.is_some() {
        emitter.source.motion = None;
    }
    let color = Vec3::from(object.color);
    let power = emitter.settings.light;
    let radius = (object.scale.x.min(object.scale.z) * 0.5).clamp(0.02, 2.0);
    let at = move |time: f32| {
        let place = emitter.source.transform_at(time).w_axis.truncate();
        let place = start.unwrap_or(place);
        Light {
            position: place + Vec3::Y * emitter.glow_height(),
            color: color * power * emitter.glow_at(time),
            range: (power.sqrt() * 4.0).clamp(1.0, 100.0),
            size: radius,
            beam: Beam::AllAround,
            turn: Quat::IDENTITY,
            motion: None,
            keys: None,
        }
    };
    Light {
        motion,
        keys: Some(Arc::new(at.clone())),
        ..at(0.0)
    }
}

/// From this number on, the image of a material is one of the scene's own, such as those of models. Image
/// numbers are kept as `f32`, which is exact up to twice as much.
const FILE_IMAGES: u32 = 1 << 23;

/// Light acts on it as on hair. The rest is as the file of the model says, but for bumps, because light only
/// depends on where strands go.
fn hair_graph(material: &Material) -> Graph {
    fill_hair(material).expect("every node has what is set and connected here")
}

fn fill_hair(material: &Material) -> Result<Graph, String> {
    let mut graph = Graph::default();
    graph.shade(Shading::Hair);
    graph.two_sided = true;
    let images = material.images;
    let main = graph.main().id;
    let read = |graph: &mut Graph, image: usize, reading: &str| {
        let node = graph.add(NodeKind::TextureSample, [0.0; 2])?;
        let number = (FILE_IMAGES + image as u32) as f32;
        graph.set(node, "image", Value::Number(number))?;
        graph.set(node, "read_as", Value::Text(reading.into()))?;
        Ok::<_, String>(node)
    };
    graph.set(main, "base_color", Value::Color(material.color.to_array()))?;
    if let Some(image) = images.color {
        let node = read(&mut graph, image, "Color")?;
        let tint = graph.add(NodeKind::Constant3Vector, [0.0; 2])?;
        graph.set(tint, "value", Value::Color(material.color.to_array()))?;
        let both = graph.add(NodeKind::Multiply, [0.0; 2])?;
        graph.connect(node, "rgb", both, "a")?;
        graph.connect(tint, "out", both, "b")?;
        graph.connect(both, "out", main, "base_color")?;
        if material.is_cut_out() {
            graph.blend = Blend::Masked;
            graph.clip = images.cutoff;
            graph.connect(node, "a", main, "opacity_mask")?;
        }
    }
    graph.set(main, "roughness", Value::Number(material.roughness))?;
    if let Some(image) = images.surface {
        let node = read(&mut graph, image, "Linear")?;
        let both = graph.add(NodeKind::Multiply, [0.0; 2])?;
        graph.set(both, "b", Value::Number(material.roughness))?;
        graph.connect(node, "g", both, "a")?;
        graph.connect(both, "out", main, "roughness")?;
    }
    Ok(graph)
}

/// The meshes that only this object and its copies have.
fn own_meshes(object: &Object) -> &[Arc<Mesh>] {
    match (&object.mesh, object.ground()) {
        (Some(solid), _) => std::slice::from_ref(&solid.drawn().mesh),
        (None, Some(terrain)) => &terrain.drawn().meshes,
        (None, None) => &[],
    }
}

/// How much room meshes take on the graphics card, going by what takes more: points or triangles.
fn bytes_of<'a>(meshes: impl IntoIterator<Item = &'a Arc<Mesh>>) -> u64 {
    let bytes = meshes.into_iter().map(|mesh| mesh.bytes());
    let [points, triangles] = bytes.fold([0; 2], |a, b| [a[0] + b[0], a[1] + b[1]]);
    points.max(triangles)
}

/// A copy that many characters use: what they have in common, and its number.
type Shared = (crowds::Kind, usize);

/// The place of an object's own mesh in the scene. Copies of an object share theirs, so they are
/// drawn together. Nothing for a mesh that lost all its faces.
fn scene_mesh(scene: &mut Scene, mesh: &Arc<Mesh>) -> Option<usize> {
    if mesh.indices.is_empty() {
        return None;
    }
    let mut meshes = scene.meshes.iter();
    let known = meshes.position(|known| Arc::ptr_eq(known, mesh));
    Some(known.unwrap_or_else(|| {
        scene.meshes.push(mesh.clone());
        scene.meshes.len() - 1
    }))
}

fn material(object: &Object) -> Material {
    Material {
        color: object.color.into(),
        roughness: object.roughness,
        metallic: if object.metallic { 1.0 } else { 0.0 },
        emission: match object.shape {
            // As bright as what it shines with, up to what is white in any picture.
            Shape::Lamp if object.is_rectangular_lamp() => {
                let size = object.scale.max(SMALLEST_LAMP);
                (object.power / (size.x * size.y)).clamp(0.01, 100.0)
            }
            Shape::Lamp => 9.0,
            _ => object.glow,
        },
        translucent: object.translucent,
        scatter: object.subsurface / 1000.0,
        ..Material::plain([0.0; 3], 0.0)
    }
}

/// A script can give a lamp any scale.
const SMALLEST_LAMP: Vec3 = Vec3::splat(1e-3);

/// The light of a lamp.
fn light(object: &Object) -> Light {
    Light {
        position: object.position,
        color: Vec3::from_array(object.color) * object.power,
        range: object.reach,
        size: object.light_size,
        beam: match object.light_type {
            LightType::Point => Beam::AllAround,
            LightType::Spot => Beam::Cone {
                angle: object.cone_angle.to_radians(),
                softness: object.cone_softness,
            },
            LightType::Rectangle => Beam::Rectangle {
                width: object.scale.x.max(SMALLEST_LAMP.x),
                height: object.scale.y.max(SMALLEST_LAMP.y),
            },
        },
        turn: object.turn(),
        motion: None,
        keys: None,
    }
}

/// What scenes need, each file once.
fn files_of<'a>(documents: &[&'a Document]) -> Files<'a> {
    let documents = || documents.iter().copied();
    let once = |paths: Vec<&'a PathBuf>| {
        let mut seen = HashSet::new();
        let paths = paths.into_iter().map(PathBuf::as_path);
        paths.filter(|path| seen.insert(*path)).collect()
    };
    // Scripts can bring every reusable object into the scene.
    let objects = documents().flat_map(Document::all_objects);
    let mut models: Vec<_> = objects.flat_map(Object::models).collect();
    models.sort();
    let images = documents().flat_map(|document| &document.images);
    let objects = documents().flat_map(Document::all_objects);
    let animations = objects.flat_map(Object::animation_files);
    Files {
        animations: once(animations.collect()),
        models: once(models),
        images: once(images.map(|image| &image.file).collect()),
        skies: once(documents().flat_map(Document::skies).collect()),
    }
}

/// The vertices that are furthest away in many directions. Enough to draw a line around them all.
pub fn outer_points<'a>(vertices: impl Iterator<Item = &'a Vertex>) -> Vec<Vec3> {
    const DIRECTIONS: usize = 400;
    /// How many vertices are left out together. Those that follow each other are mostly close.
    const GROUP: usize = 64;
    let vertices: Vec<_> = vertices.map(|vertex| Vec3::from(vertex.position)).collect();
    // Each with the middle and half of the size of the box around it.
    let groups: Vec<_> = (vertices.chunks(GROUP))
        .map(|group| {
            let low = group.iter().copied().fold(Vec3::INFINITY, Vec3::min);
            let high = group.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max);
            (group, (low + high) * 0.5, (high - low) * 0.5)
        })
        .collect();
    let mut points: Vec<Vec3> = Vec::new();
    for index in 0..DIRECTIONS {
        // Spread evenly over a ball.
        let y = 1.0 - 2.0 * (index as f32 + 0.5) / DIRECTIONS as f32;
        let (sin, cos) = (index as f32 * 2.399_963).sin_cos();
        let side = (1.0 - y * y).sqrt();
        let direction = vec3(side * cos, y, side * sin);
        // What was found for other directions is a good start: most groups can't reach further.
        let known = points.iter().map(|point| point.dot(direction));
        let mut reached = known.fold(f32::NEG_INFINITY, f32::max);
        let mut furthest: Option<(f32, Vec3)> = None;
        for (group, middle, half) in &groups {
            let (along, size) = (middle.dot(direction), half.dot(direction.abs()));
            // A little more, because the sums are rounded.
            let slack = (middle.abs().dot(direction.abs()) + size) * 1e-5;
            if along + size + slack < reached {
                continue;
            }
            for &point in *group {
                let far = point.dot(direction);
                // Of those that are equally far, the last one.
                if furthest.is_none_or(|(most, _)| far.total_cmp(&most).is_ge()) {
                    furthest = Some((far, point));
                }
            }
            reached = furthest.map_or(reached, |(most, _)| most.max(reached));
        }
        if let Some((_, point)) = furthest
            && !points.contains(&point)
        {
            points.push(point);
        }
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::{Easing, Key};
    use crate::{scene, scenes};
    use std::time::SystemTime;

    #[test]
    fn models_share_the_same_images() {
        let image = |value| {
            let levels = vec![vec![value; 4]];
            Arc::new(Image { levels })
        };
        let known = [image(1), image(2)];
        // The first was read from another file, and the last two are the same one.
        let (places, new) = shared_images(&known, &[image(2), image(3), image(1), image(3)]);
        assert_eq!(places, [1, 2, 0, 2]);
        assert_eq!(new.len(), 1);
        assert_eq!(new[0].levels, image(3).levels);
        let (places, new) = shared_images(&[], &[image(5), image(6)]);
        assert_eq!((places, new.len()), (vec![0, 1], 2));
    }

    #[test]
    fn a_sun_with_a_place_is_where_it_belongs_unless_it_was_turned() {
        let text = r#"{"version": 10, "objects": [{"name": "Sun", "shape": "sun", "daylight":
            {"city": "Singapore", "latitude": 1.35, "longitude": 103.82, "utc_offset": 8.0,
             "year": 2027, "month": 3, "day": 21, "hour": 17.2}}]}"#;
        let sun = &Document::parse(text).unwrap().objects[0];
        let (height, _) = sun.daylight.as_ref().unwrap().sun();
        assert!((20.0..40.0).contains(&height), "{height}");
        assert!((sun.sun().0 - height).abs() < 0.01);
        let turned = text.replace(r#""daylight""#, r#""rotation": [-70, 10, 0], "daylight""#);
        let sun = &Document::parse(&turned).unwrap().objects[0];
        assert_eq!(sun.rotation, Vec3::new(-70.0, 10.0, 0.0));
    }

    #[test]
    fn a_file_from_an_older_version_is_kept_when_its_format_changes() {
        let folder = std::env::temp_dir().join(format!("maximus-kept-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("Clearing.json");
        let old = r#"{"version": 1, "engine": "0.0.9", "objects": []}"#;
        std::fs::write(&path, old).unwrap();
        // It could not read a scene with a sun and a sky, so a copy of its file is kept.
        let mut document = Document::default();
        let kept = document.save(&path).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), old);
        // Once is enough.
        document.objects[1].mesh =
            Some(SharedSolid::new(Library::new().solid(Shape::Cube).unwrap()));
        assert_eq!(document.save(&path), Ok(None));
        std::fs::remove_file(kept).unwrap();
        // This version wrote it a moment ago.
        assert_eq!(document.save(&path), Ok(None));
        for name in ["Clearing (0.0.9).json", "Clearing (0.0.9) 2.json"] {
            std::fs::write(&path, old).unwrap();
            let kept = folder.join(name);
            assert_eq!(document.save(&path), Ok(Some(kept.clone())));
            assert_eq!(std::fs::read_to_string(kept).unwrap(), old);
        }
        std::fs::write(&path, r#"{"version": 1}"#).unwrap();
        let kept = document.save(&path).unwrap().unwrap();
        assert!(kept.ends_with("Clearing (old).json"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn plants_from_before_there_was_wind_sway_too() {
        let text = r#"{"version": 5, "objects": [{"shape": "tree"}, {"shape": "cube"},
            {"shape": "grass", "sway": 0.0}]}"#;
        let document = Document::parse(text).unwrap();
        let sway: Vec<_> = document.objects.iter().map(|object| object.sway).collect();
        assert_eq!(sway, [1.0, 0.0, 0.0]);

        // What a generator places is saved in the same way.
        let mut document = Document::default();
        document.objects.push(Object::new(Shape::Generator));
        let mut json = serde_json::to_value(&document).unwrap();
        let generator = json["objects"].as_array_mut().unwrap().last_mut();
        let layers = generator.unwrap()["generation"]["layers"].as_array_mut();
        let mut forgotten = 0;
        for layer in layers.unwrap() {
            for thing in layer["things"].as_array_mut().unwrap() {
                let object = thing["object"].as_object_mut().unwrap();
                forgotten += usize::from(object.remove("sway").is_some());
            }
        }
        assert!(forgotten > 1);
        assert!(Document::parse(&json.to_string()).unwrap().objects == document.objects);
    }

    #[test]
    fn a_decal_lies_on_any_surface() {
        let slope = vec3(0.3, 0.9, -0.2).normalize();
        for normal in [Vec3::Y, -Vec3::Y, Vec3::X, -Vec3::Z, slope] {
            let mut decal = Object::new(Shape::Decal);
            decal.lie_on(normal);
            let turn = decal.turn();
            assert!((turn * Vec3::Y).distance(normal) < 1e-4, "{normal}");
            // The upper edge of its image is up.
            assert!(normal.y.abs() > 0.5 || (turn * -Vec3::Z).y > 0.9);
        }
    }

    #[test]
    fn a_saved_scene_opens_the_same() {
        let mut document = Document::default();
        document
            .objects
            .extend(SHAPES.map(|(_, shape)| Object::new(shape)));
        let clip = document.add_clip();
        document.objects[1].tracks.push(Track {
            clip,
            property: Property::Rough,
            keys: vec![Key {
                time: 0.5,
                value: Vec3::splat(0.2),
                easing: Easing::Hold,
            }],
        });
        let text = serde_json::to_string(&document).unwrap();
        assert_eq!(Document::parse(&text).unwrap(), document);
        // Whatever a file leaves out has its usual value.
        let short = Document::parse(r#"{"version": 1, "objects": [{"shape": "tree"}]}"#).unwrap();
        assert_eq!(short.objects[0].scale, Vec3::ONE);
    }

    #[test]
    fn what_breaks_is_saved_and_impossible_numbers_are_refused() {
        let mut document = Document::default();
        document.objects[1].explodes = 4.0;
        document.objects[1].breaks = Some(Breaks {
            strength: 2.0,
            size: 0.7,
            ..Breaks::default()
        });
        let text = serde_json::to_string(&document).unwrap();
        assert_eq!(Document::parse(&text).unwrap(), document);
        assert!(
            !serde_json::to_string(&Document::default())
                .unwrap()
                .contains("explodes")
        );
        for (key, wrong) in [
            ("\"strength\":2.0", "\"strength\":-1.0"),
            ("\"explodes\":4.0", "\"explodes\":900.0"),
        ] {
            assert!(text.contains(key));
            assert!(Document::parse(&text.replace(key, wrong)).is_err());
        }
    }

    #[test]
    fn a_modelled_object_is_saved_and_drawn() {
        let library = Library::new();
        let mut document = Document::default();
        let solid = library.solid(Shape::Cube).unwrap();
        let taller = solid.extrude(&[0].into()).unwrap().at(1.0);
        document.objects[1].mesh = Some(SharedSolid::new(taller));
        document.objects.push(document.objects[1].clone());
        let text = serde_json::to_string(&document).unwrap();
        assert_eq!(Document::parse(&text).unwrap(), document);
        let shapes = Library::new()
            .scene(&Document::default(), Moves::Game)
            .meshes
            .len();
        let scene = library.scene(&document, Moves::Game);
        assert_eq!(scene.meshes.len(), shapes + 1);
        let drawn = scene.objects.iter().filter(|object| object.mesh == shapes);
        assert_eq!(drawn.count(), 2);
        // Versions that don't know edited meshes don't open it.
        assert_eq!(document.for_file(Path::new("scene.json")).version, VERSION);
        // Those that weren't modelled don't mention it.
        assert_eq!(text.matches("\"mesh\"").count(), 2);
        assert!(library.solid(Shape::Tree).is_none());
        assert!(library.solid(Shape::Camera).is_none());
    }

    #[test]
    fn a_model_comes_back_with_its_scene() {
        let model = crate::model::tests::write_square("scene", [0, 1, 2, 0, 2, 3]);
        let folder = model.parent().unwrap();
        let mut library = Library::new();
        let (objects, notes) = library.import(&model).unwrap();
        assert!(notes.is_empty());
        assert_eq!(objects.len(), 1);
        assert_eq!(objects[0].position, Vec3::Y * 3.0);
        let mut document = Document::default();
        document.objects.extend(objects);
        document.register_files();
        let path = folder.join("scene.json");
        document.save(&path).unwrap();
        // Named relative to the scene, and only read by versions that know models.
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains(r#""model": "square.gltf""#)
                && text.contains(&format!(r#""version": {VERSION}"#))
        );
        assert_eq!(Document::open(&path).unwrap(), document);

        let mut library = Library::new();
        assert!(library.load_all(&document).is_empty());
        let scene = library.scene(&document, Moves::Game);
        assert_eq!((scene.images.len(), scene.objects.len()), (1, 4));
        let above = vec3(0.0, 0.0, 5.0);
        let object = &document.objects[5];
        assert_eq!(library.hit(object, above, Vec3::NEG_Z), Some(5.0));

        // It can be animated, and keeps its own material.
        let mut animated = document.clone();
        let clip = animated.add_clip();
        let key = |time, value| Key {
            time,
            value,
            easing: Easing::Linear,
        };
        animated.objects[5].tracks.push(Track {
            clip,
            property: Property::Location,
            keys: vec![key(0.0, Vec3::ZERO), key(1.0, Vec3::X)],
        });
        let moved = library.scene(&animated, Moves::Game);
        let is_model =
            |object: &&scene::Object| moved.materials[object.material].images.color.is_some();
        let piece = moved.objects.iter().find(is_model).unwrap();
        assert_eq!(piece.transform_at(0.5).w_axis.x, 0.5);
        assert!(moved.changing_materials.is_empty());

        // Exported again, it is read again. A scene without it leaves it out.
        let text = std::fs::read_to_string(&model).unwrap();
        std::fs::write(&model, text.replace("[0, 3, 0]", "[0, 7, 0]")).unwrap();
        let later = SystemTime::now() + std::time::Duration::from_secs(9);
        let file = std::fs::File::options().write(true).open(&model).unwrap();
        file.set_modified(later).unwrap();
        let (objects, _) = library.import(&model).unwrap();
        assert_eq!(objects[0].position.y, 7.0);
        assert_eq!(
            library.scene(&document, Moves::Game).meshes.len(),
            scene.meshes.len() + 1
        );
        library.load_all(&Document::default());
        let scene = library.scene(&Document::default(), Moves::Game);
        assert_eq!(
            (scene.images.len(), scene.meshes.len()),
            (0, library.own_meshes)
        );

        let mut library = Library::new();
        library.largest_buffer = 100;
        assert!(library.load_all(&document)[0].contains("too much detail"));
        assert_eq!(library.scene(&document, Moves::Game).objects.len(), 3);

        std::fs::remove_dir_all(folder).unwrap();
        let mut library = Library::new();
        assert_eq!(library.load_all(&document).len(), 1);
        assert_eq!(library.scene(&document, Moves::Game).objects.len(), 3);
        assert_eq!(library.corners(object)[1], Vec3::splat(0.5));
    }

    #[test]
    fn a_crowd_without_room_shares_copies_that_move() {
        let file = crate::model::tests::write_pillar("crowd");
        let mut library = Library::new();
        let pillar = library.import(&file).unwrap().0.remove(0);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        let cast = library.cast(&pillar).unwrap();
        let length = cast.clips[0].length();
        let mut document = Document::default();
        document.objects.clear();
        for index in 0..200 {
            let mut one = pillar.clone();
            one.animator = Some(Animator {
                clip: cast.clips[0].name.clone(),
                start: length * index as f32 / 200.0,
                ..Animator::default()
            });
            one.position.x = index as f32 * 3.0;
            document.objects.push(one);
        }
        // With room, each has its own.
        let scene = library.scene(&document, Moves::Game);
        assert_eq!((scene.characters.len(), scene.objects.len()), (200, 200));

        let one = library.bytes_of_pose(&library.look(&pillar).meshes);
        library.largest_buffer = bytes_of(&library.meshes) + 40 * one;
        let scene = library.scene(&document, Moves::Game);
        assert_eq!(scene.objects.len(), 200);
        assert!(scene.characters.len() <= 40);
        assert!(bytes_of(&scene.meshes) <= library.largest_buffer);
        let moving: Vec<_> = (scene.characters.iter())
            .flat_map(|one| one.meshes.iter().copied())
            .collect();
        assert!(scene.objects.iter().all(|one| moving.contains(&one.mesh)));
        // Those that share a copy are not all in the same pose.
        let sharing = |mesh: usize| scene.objects.iter().filter(|one| one.mesh == mesh).count();
        let shared = moving.iter().filter(|mesh| sharing(**mesh) > 1).count();
        assert!(shared > 8, "{shared}");
        let pose = |index: usize| scene.characters[index].joints_at(0.1);
        let last = scene.characters.len() - 1;
        assert_ne!(pose(last), pose(last - 1));

        // The same animation of the same model is another one when it isn't In Place.
        for object in document.objects.iter_mut().step_by(2) {
            object.animator.as_mut().unwrap().in_place = false;
        }
        let scene = library.scene(&document, Moves::Game);
        for (mesh, _) in &library.look(&pillar).meshes {
            assert!(scene.objects.iter().all(|one| one.mesh != *mesh));
        }
        for one in &scene.characters {
            let users = (scene.objects.iter()).filter(|object| one.meshes.contains(&object.mesh));
            let places: HashSet<bool> = users
                .map(|object| {
                    let same = |known: &&Object| known.transform() == object.transform;
                    let known = document.objects.iter().find(same).unwrap();
                    known.animator.as_ref().unwrap().in_place
                })
                .collect();
            assert_eq!(places.len(), 1);
        }
    }

    #[test]
    fn a_model_that_is_refused_leaves_the_others_as_they_are() {
        let [first, second] = ["first-model", "refused-model"]
            .map(|name| crate::model::tests::write_square(name, [0, 1, 2, 0, 2, 3]));
        let mut library = Library::new();
        library.import(&first).unwrap();
        // As if the first one had simpler versions to draw far away.
        let detailed = Arc::new(mesh::sphere(24).with_lods());
        assert!(!detailed.lods.is_empty());
        library.meshes.push(detailed);
        let before = library.meshes.clone();
        library.largest_buffer = 100;
        assert!(library.import(&second).is_err());
        assert_eq!(library.meshes.len(), before.len());
        let mut all = library.meshes.iter().zip(&before);
        assert!(all.all(|(now, before)| Arc::ptr_eq(now, before)));
    }

    #[test]
    fn another_name_does_not_make_the_scene_again() {
        let before = Document::default();
        let mut document = before.clone();
        document.objects[0].name = "Floor".into();
        assert!(document != before && document.looks_like(&before));
        document.objects[0].glow = 1.0;
        assert!(!document.looks_like(&before));
        // A generator could place its things on another object now.
        let mut before = before;
        before.objects.push(Object::new(Shape::Generator));
        before.objects.last_mut().unwrap().generation = Some(Default::default());
        let mut document = before.clone();
        document.objects[0].name = "Floor".into();
        assert!(!document.looks_like(&before));
    }

    #[test]
    fn the_points_furthest_out_are_the_same_as_without_groups() {
        let plain = |vertices: &[Vertex]| {
            let mut points: Vec<Vec3> = Vec::new();
            for index in 0..400 {
                let y = 1.0 - 2.0 * (index as f32 + 0.5) / 400.0;
                let (sin, cos) = (index as f32 * 2.399_963).sin_cos();
                let side = (1.0 - y * y).sqrt();
                let direction = vec3(side * cos, y, side * sin);
                let all = vertices.iter().map(|vertex| Vec3::from(vertex.position));
                let far = all.max_by(|a, b| a.dot(direction).total_cmp(&b.dot(direction)));
                points.extend(far.filter(|point| !points.contains(point)));
            }
            points
        };
        assert!(outer_points([].iter()).is_empty());
        for mesh in [mesh::cube(), mesh::sphere(24), mesh::torus(12, 0.3)] {
            for (size, aside) in [(1.0, 0.0), (0.01, 900.0)] {
                let mut vertices = mesh.vertices.clone();
                for vertex in &mut vertices {
                    vertex.position = (Vec3::from(vertex.position) * size + aside).into();
                }
                assert_eq!(outer_points(vertices.iter()), plain(&vertices));
            }
        }
    }

    #[test]
    fn broken_files_are_refused() {
        assert!(Document::parse("{").is_err());
        assert!(Document::parse(r#"{"version": 99}"#).is_err());
        assert!(Document::parse(r#"{"version": 1, "objects": [{"scale": [1, 0, 1]}]}"#).is_err());
        assert!(Document::parse(r#"{"version": 1, "objects": [{"mass": 0}]}"#).is_err());
        let with = |length: &str, keys: &str| {
            Document::parse(&format!(
                r#"{{"version": 1, "clips": [{{"id": 1, "length": {length}}}], "objects": [
                    {{"tracks": [{{"clip": 1, "property": "scale", "keys": [{keys}]}},
                                 {{"clip": 7, "property": "scale", "keys": []}}]}}]}}"#
            ))
        };
        let (late, early) = (
            r#"{"time": 1, "value": [1, 1, 1]}"#,
            r#"{"time": 0, "value": [2, 2, 2]}"#,
        );
        assert!(with("0", late).is_err());
        assert!(with("1", r#"{"time": -1, "value": [1, 1, 1]}"#).is_err());
        assert!(with("1", r#"{"time": 1, "value": [1, 0, 1]}"#).is_err());
        // Out of order, and with a track of a clip that doesn't exist.
        let sorted = with("1", &format!("{late}, {early}")).unwrap();
        let [track] = &sorted.objects[0].tracks[..] else {
            panic!("{:?}", sorted.objects[0].tracks);
        };
        assert_eq!(track.keys[0].time, 0.0);
    }

    #[test]
    fn a_view_of_nothing_is_left_out() {
        let view = |to: &str| {
            let text = format!(r#"{{"version": 1, "view": {{"from": [1, 2, 3], "to": {to}}}}}"#);
            Document::parse(&text).unwrap().view
        };
        assert!(view("[1, 2, 0]").is_some());
        assert!(view("[1, 2, 3]").is_none());
    }

    #[test]
    fn names_are_numbered() {
        let mut document = Document::default();
        assert_eq!(document.free_name("Tree"), "Tree");
        assert_eq!(document.free_name("Cube"), "Cube.001");
        document.objects[1].name = "Cube.001".into();
        assert_eq!(document.free_name("Cube.001"), "Cube.002");
        document.add(vec![Object::new(Shape::Cube); 1200]);
        let last = &document.objects.last().unwrap().name;
        assert_eq!(document.free_name(last), "Cube.1201");
    }

    #[test]
    fn the_editor_and_the_renderer_turn_alike() {
        let mut document = Document::default();
        let object = &mut document.objects[1];
        (object.turning, object.scale) = (70.0, vec3(3.0, 0.5, 1.0));
        (object.tumbling, object.circle) = (-50.0, [2.0, 0.7]);
        (object.circling, object.circle_start) = (40.0, 25.0);
        object.rotation = vec3(20.0, 30.0, 40.0);
        let expected = object.transform_at(1.7);
        let scene = Library::new().scene(&document, Moves::Game);
        let moving = scene.objects.iter().find(|object| object.motion.is_some());
        assert!(
            moving
                .unwrap()
                .transform_at(1.7)
                .abs_diff_eq(expected, 1e-4)
        );
    }

    #[test]
    fn a_copy_of_an_example_is_like_the_original() {
        let library = Library::new();
        for (name, ..) in scenes::SCENES {
            let original = scenes::by_name(name).unwrap();
            let shapes = scenes::shapes(name);
            assert_eq!(shapes.len(), original.meshes.len(), "{name}");
            let document = Document::from_example(&original, shapes);
            let names: HashSet<_> = document.objects.iter().map(|object| &object.name).collect();
            assert_eq!(names.len(), document.objects.len());
            let copy = library.scene(&document, Moves::Game);
            assert_eq!(copy.objects.len(), original.objects.len());
            // At the start and later, every object and lamp is where it is in the example.
            for time in [0.0, 1.7] {
                let kept = original.objects.iter().filter(|o| shapes[o.mesh].is_some());
                for (object, expected) in document.objects.iter().zip(kept) {
                    let (is, should) = (object.transform_at(time), expected.transform_at(time));
                    // The largest scale is 400, which leaves fewer digits.
                    assert!(is.abs_diff_eq(should, 2e-3), "{name} {}", object.name);
                }
                let mut lamps: Vec<_> = original.lights.iter().collect();
                for light in &copy.lights {
                    let place = light.at(time).position;
                    let same = |other: &&Light| other.at(time).position.distance(place) < 1e-3;
                    let index = lamps.iter().position(same).expect(name);
                    let known = lamps.swap_remove(index);
                    assert!(
                        known.color.abs_diff_eq(light.color, 1e-3) && known.range == light.range
                    );
                }
                assert!(lamps.is_empty());
            }
            let (sky, known) = ((copy.sky)(0.0), (original.sky)(0.0));
            assert!(sky.sun_direction.abs_diff_eq(known.sun_direction, 1e-3));
            assert!(sky.sun_color.abs_diff_eq(known.sun_color, 1e-3));
        }
    }

    #[test]
    fn only_what_changed_is_taken_over() {
        let before = Object::new(Shape::Cube);
        let after = Object {
            name: "Other".into(),
            position: vec3(0.0, 2.0, 0.0),
            glow: 3.0,
            subsurface: 4.0,
            translucent: 0.2,
            circle: [4.0, 0.0],
            ..before.clone()
        };
        let mut other = Object::new(Shape::Rock);
        other.position = vec3(5.0, 6.0, 7.0);
        other.circle = [1.0, 2.0];
        let expected = Object {
            position: vec3(5.0, 2.0, 7.0),
            glow: 3.0,
            subsurface: 4.0,
            translucent: 0.2,
            circle: [4.0, 2.0],
            ..other.clone()
        };
        other.take_changes(&before, &after);
        assert_eq!(other, expected);
        let mut camera = Object::new(Shape::Camera);
        let mut sphere = Object::new(Shape::Sphere);
        sphere.position = after.position;
        sphere.scale *= 2.0;
        camera.take_changes(&before, &sphere);
        assert_eq!((camera.shape, camera.scale), (Shape::Camera, Vec3::ONE));
        assert_eq!(camera.position.y, 2.0);
        let mut model = Object {
            model: Some("tower.glb".into()),
            piece: 2,
            ..Object::new(Shape::Model)
        };
        model.take_changes(&before, &Object::new(Shape::Rock));
        assert_eq!(
            (model.shape, model.model, model.piece),
            (Shape::Rock, None, 0)
        );
    }

    #[test]
    fn a_turn_survives_the_way_through_degrees() {
        let mut object = Object::new(Shape::Cube);
        let turn = Quat::from_rotation_x(0.4) * Quat::from_rotation_z(-1.1);
        object.set_turn(turn);
        assert!(object.turn().angle_between(turn) < 1e-3);
    }

    #[test]
    fn materials_and_images_are_saved_with_the_scene() {
        use crate::{
            material_graph::tests::everything,
            materials::{ImageAsset, MaterialAsset, Source},
        };
        let folder = std::env::temp_dir().join("scenes");
        let mut document = Document::default();
        document.images.push(Arc::new(ImageAsset {
            id: 7,
            folder: None,
            name: "Bricks".into(),
            file: folder.join("textures").join("bricks.png"),
        }));
        let mut changed = everything(7);
        changed.blend = crate::material_graph::Blend::Opaque;
        for (id, source) in [
            (
                3,
                Source::Nodes {
                    graph: everything(7),
                    draft: Some(changed),
                },
            ),
            (
                4,
                Source::Instance {
                    parent: 3,
                    values: Default::default(),
                },
            ),
        ] {
            let name = format!("Material {id}");
            (document.materials).push(Arc::new(MaterialAsset {
                id,
                name,
                source,
                folder: None,
                shared: false,
            }));
        }
        document.objects[1].material = Some(4);
        let written = document.for_file(&folder.join("scene.json"));
        assert_eq!(written.version, VERSION);
        assert_eq!(written.images[0].file, Path::new("textures/bricks.png"));
        let text = serde_json::to_string(&written).unwrap();
        let read = Document::parse(&text).unwrap();
        document.link_functions();
        assert!(read.materials == document.materials);
        assert_eq!(read.objects[1].material, Some(4));
        // Scenes without any don't mention them.
        let simple = Document::default().for_file(&folder.join("scene.json"));
        let text = serde_json::to_string(&simple).unwrap();
        assert!(!text.contains("material"));
    }

    /// Only so that this stops working when a scene gets a new part. AI tools have to be able to
    /// change that too: add tools for it in tools.rs, and show it in get_scene.
    #[test]
    fn ai_tools_know_every_part_of_a_scene() {
        let Document {
            version: _,
            engine: _,
            // Renaming a scene writes it down.
            number: _,
            // For change_scenes.
            name: _,
            others: _,
            place: _,
            // The place of the editor's camera, for move_camera.
            view: _,
            world: _,
            objects: _,
            clips: _,
            materials: _,
            images: _,
            // For import_model and place_model.
            files: _,
            // For change_sounds.
            sounds: _,
            attenuations: _,
            mixer: _,
            // For export_game.
            export: _,
            // For change_screens.
            screens: _,
            // For change_folders.
            object_folders: _,
            asset_folders: _,
            scripts: _,
            // For change_code.
            rules_off: _,
            // For change_reusables.
            reusables: _,
        } = Document::default();
    }
}
