//! What a scene is made of. The same time always gives the same scene.

use std::{collections::HashMap, ops::Deref, sync::Arc};

use glam::{Mat4, Quat, Vec3};

use crate::{
    attached,
    camera::Camera,
    cloth::Loose,
    environment::Environment,
    materials::Graphs,
    mesh::Mesh,
    model::Image,
    skeleton::{Playing, Pose, Rig, SharedPlaying},
    sky::{Look, Weather},
    volumes::{Mood, Volume},
};

/// The places of a material's images in `Scene::images`. Each is multiplied with the plain value.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Images {
    pub color: Option<usize>,
    /// Small bumps, as the direction the surface faces.
    pub normal: Option<usize>,
    /// Green is how rough it is, and blue how metallic.
    pub surface: Option<usize>,
    /// Where the color has less alpha than this, there is nothing. 0 if it is solid.
    pub cutoff: f32,
}

impl Images {
    pub const NONE: Self = Self {
        color: None,
        normal: None,
        surface: None,
        cutoff: 0.0,
    };

    pub fn any(&self) -> bool {
        self.color.is_some() || self.normal.is_some() || self.surface.is_some()
    }

    /// The same images in a list where they are at these places.
    pub fn moved(self, places: &[usize]) -> Self {
        let place = |image: Option<usize>| image.map(|image| places[image]);
        Self {
            color: place(self.color),
            normal: place(self.normal),
            surface: place(self.surface),
            cutoff: self.cutoff,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Material {
    pub color: Vec3,
    pub roughness: f32,
    pub metallic: f32,
    /// How brightly it glows. A glowing surface is only seen: it lights nothing, so put a
    /// light inside it.
    pub emission: f32,
    /// How much of the light that isn't mirrored shines through to the other side, as in a leaf.
    /// From 0 to 1.
    pub translucent: f32,
    /// How much weaker it mirrors than most things, if it isn't metal. From 0 to 1.
    pub dull: f32,
    /// How far light gets inside of it, in meters, as in skin. Then nothing shines through.
    pub scatter: f32,
    /// What is behind it can be seen. Then it is drawn last, and light that bounces goes through it.
    pub see_through: bool,
    /// The back of it is seen too, whatever its mesh says.
    pub two_sided: bool,
    pub images: Images,
    /// Which of `Scene::graphs` it has, counted from 1, and where its settings start. 0 is none.
    /// With one, only `Images::cutoff` counts, which is 1 if the graph cuts parts out.
    pub graph: u32,
    pub parameters: u32,
}

impl Material {
    /// Neither metal nor glowing.
    pub const fn plain(color: [f32; 3], roughness: f32) -> Self {
        Self {
            color: Vec3::from_array(color),
            roughness,
            metallic: 0.0,
            emission: 0.0,
            translucent: 0.0,
            dull: 0.0,
            scatter: 0.0,
            see_through: false,
            two_sided: false,
            images: Images::NONE,
            graph: 0,
            parameters: 0,
        }
    }

    /// The same for two that are equal.
    fn key(&self) -> [u32; 17] {
        let image = |image: Option<usize>| image.map_or(u32::MAX, |image| image as u32);
        let Images {
            color,
            normal,
            surface,
            cutoff,
        } = self.images;
        [
            self.color.x.to_bits(),
            self.color.y.to_bits(),
            self.color.z.to_bits(),
            self.roughness.to_bits(),
            self.metallic.to_bits(),
            self.emission.to_bits(),
            self.translucent.to_bits(),
            self.dull.to_bits(),
            self.scatter.to_bits(),
            u32::from(self.see_through),
            u32::from(self.two_sided),
            image(color),
            image(normal),
            image(surface),
            cutoff.to_bits(),
            self.graph,
            self.parameters,
        ]
    }

    /// Parts of it are not there.
    pub fn is_cut_out(&self) -> bool {
        self.images.cutoff > 0.0
    }

    pub const fn metal(color: [f32; 3], roughness: f32) -> Self {
        Self {
            metallic: 1.0,
            ..Self::plain(color, roughness)
        }
    }

    pub fn glowing(color: Vec3, emission: f32) -> Self {
        Self {
            emission,
            ..Self::plain(color.to_array(), 1.0)
        }
    }
}

/// What a material is like at a time.
pub type MaterialKeys = Arc<dyn Fn(f32) -> Material + Send + Sync>;

/// How something moves around the place it was put.
#[derive(Clone)]
pub enum Motion {
    /// Turns around the vertical axis and a horizontal one, in radians per second.
    Spin {
        vertical: f32,
        horizontal: f32,
    },
    /// Everything an object in the editor can do at once. Angles are in radians, speeds per second.
    /// It turns around an upright line, tumbles around its own x axis, and goes around a level
    /// ellipse that starts where it was put. Unlike `Spin`, this keeps the shape of an object that
    /// is longer in one direction.
    Edited {
        turning: f32,
        tumbling: f32,
        /// The size of the object, which tumbling must not bend.
        scale: Vec3,
        radii: [f32; 2],
        speed: f32,
        phase: f32,
    },
    /// Goes around a level ellipse.
    Circle {
        radii: [f32; 2],
        speed: f32,
        phase: f32,
    },
    /// Is where the function says at each time, wherever it was put.
    Keys(Arc<dyn Fn(f32) -> Mat4 + Send + Sync>),
    /// Is where physics last put it.
    Placed(Box<Placed>),
    Held(Box<Held>),
}

/// Something that stays with a bone of a character, at every moment exactly.
#[derive(Clone)]
pub struct Held {
    /// Where the character is. It has no mesh here.
    pub owner: Object,
    pub rig: Arc<Rig>,
    pub playing: SharedPlaying,
    /// Its place among the bones.
    pub bone: usize,
    /// Where it is as seen from the bone.
    pub place: attached::Place,
    pub scale: Vec3,
    /// Where it was put, for lamps.
    pub start: Vec3,
}

impl Held {
    fn at(&self, time: f32) -> Mat4 {
        let pose = pose_of(&self.playing, &self.rig, time);
        let bone = self.rig.places(&pose)[self.bone];
        let from = attached::bone_in_scene(self.owner.transform_at(time), bone);
        let (position, turn) = attached::outward(from, self.place);
        Mat4::from_scale_rotation_translation(self.scale, turn, position)
    }
}

/// Also after a thread panicked while it changed this: a wrong pose is better than no picture.
fn read(playing: &SharedPlaying) -> impl Deref<Target = Playing> {
    playing.read().unwrap_or_else(|broken| broken.into_inner())
}

fn pose_of(playing: &SharedPlaying, rig: &Rig, time: f32) -> Pose {
    read(playing).pose(time, rig)
}

/// Where something was in the last frames, which physics decides.
#[derive(Clone, Copy)]
pub struct Placed {
    /// Its place in the document.
    pub object: usize,
    /// Where it is before physics moves it. A light keeps this place, and only adds the way from it.
    pub start: Vec3,
    /// Times and places, the newest last. Path tracing can skip some frames, and then compares with
    /// one from before them.
    frames: [(f32, Mat4); 8],
    /// Since when it is where it is now.
    since: f32,
}

impl Placed {
    pub fn new(object: usize, start: Vec3, place: Mat4) -> Self {
        Self {
            object,
            start,
            frames: [(0.0, place); 8],
            since: 0.0,
        }
    }

    /// Where it is from now on. Times have to come in order.
    pub fn add(&mut self, time: f32, place: Mat4) {
        let last = self.frames[7];
        if last == (time, place) {
            return;
        }
        if last.1 != place {
            self.since = time;
        }
        self.frames.rotate_left(1);
        self.frames[7] = (time, place);
    }

    fn at(&self, time: f32) -> Mat4 {
        let mut newest = self.frames.iter().rev();
        newest
            .find(|frame| frame.0 <= time)
            .unwrap_or(&self.frames[0])
            .1
    }

    /// False if it was somewhere at that time, but nobody remembers where.
    fn knows(&self, time: f32) -> bool {
        time >= self.since || self.frames.iter().any(|frame| frame.0 == time)
    }
}

impl Motion {
    /// What physics decides about it.
    pub fn placed_mut(&mut self) -> Option<&mut Placed> {
        match self {
            Self::Placed(placed) => Some(placed),
            Self::Held(held) => held.owner.motion.as_mut()?.placed_mut(),
            _ => None,
        }
    }

    /// Physics only knows the last frames, so before them, only what rests is known.
    fn knows(&self, time: f32) -> bool {
        match self {
            Self::Placed(placed) => placed.knows(time),
            Self::Held(held) => (held.owner.motion.as_ref()).is_none_or(|own| own.knows(time)),
            _ => true,
        }
    }

    /// What it does to a thing at a time. `Object::transform_at` tells how that goes together with
    /// the thing's own place.
    fn at(&self, time: f32) -> Mat4 {
        match *self {
            Self::Spin {
                vertical,
                horizontal,
            } => Mat4::from_rotation_y(time * vertical) * Mat4::from_rotation_x(time * horizontal),
            // Only the way it goes: turning needs the object's own place.
            Self::Edited {
                radii,
                speed,
                phase,
                ..
            } => Mat4::from_translation(around_ellipse(radii, speed, phase, time)),
            Self::Placed(ref placed) => {
                Mat4::from_translation(placed.at(time).w_axis.truncate() - placed.start)
            }
            Self::Circle {
                radii: [x, z],
                speed,
                phase,
            } => {
                let (sin, cos) = (time * speed + phase).sin_cos();
                Mat4::from_translation(Vec3::new(cos * x, 0.0, sin * z))
            }
            Self::Keys(ref place) => place(time),
            Self::Held(ref held) => {
                Mat4::from_translation(held.at(time).w_axis.truncate() - held.start)
            }
        }
    }

    /// How a thing is turned at a time that is turned like `own` without this.
    fn turn_at(&self, time: f32, own: Quat) -> Quat {
        let turn_of = |place: Mat4| place.to_scale_rotation_translation().1;
        match *self {
            Self::Spin { .. } => own * turn_of(self.at(time)),
            Self::Edited {
                turning, tumbling, ..
            } => {
                Quat::from_rotation_y(time * turning) * own * Quat::from_rotation_x(time * tumbling)
            }
            Self::Circle { .. } => own,
            Self::Keys(ref place) => turn_of(place(time)),
            Self::Placed(ref placed) => turn_of(placed.at(time)),
            Self::Held(ref held) => turn_of(held.at(time)),
        }
    }
}

/// How far something that goes around an ellipse is from where it started.
pub fn around_ellipse([x, z]: [f32; 2], speed: f32, phase: f32, time: f32) -> Vec3 {
    let at = |angle: f32| Vec3::new(angle.cos() * x, 0.0, angle.sin() * z);
    at(time * speed + phase) - at(phase)
}

#[derive(Clone)]
pub struct Object {
    pub mesh: usize,
    pub material: usize,
    pub transform: Mat4,
    pub motion: Option<Motion>,
    /// How much it gives way to the wind. 1 is usual for plants.
    pub sway: f32,
    /// How many meters one can see into it, if it is water. Otherwise how soft the ground is, in meters.
    pub clear: f32,
    /// From 0 to 1, to make copies look different.
    pub random: f32,
}

impl Object {
    /// From its own space to the world.
    pub fn transform_at(&self, time: f32) -> Mat4 {
        match &self.motion {
            None => self.transform,
            Some(Motion::Placed(placed)) => placed.at(time),
            Some(Motion::Held(held)) => held.at(time),
            // A spin turns the object where it stands. A circle moves it through the world.
            Some(motion @ Motion::Spin { .. }) => self.transform * motion.at(time),
            Some(
                motion @ Motion::Edited {
                    turning,
                    tumbling,
                    scale,
                    ..
                },
            ) => {
                let (turning, tumbling, scale) = (*turning, *tumbling, *scale);
                let place = Mat4::from_translation(self.transform.w_axis.truncate());
                let turn = place * Mat4::from_rotation_y(time * turning) * place.inverse();
                let tumble = Mat4::from_scale(scale.recip())
                    * Mat4::from_rotation_x(time * tumbling)
                    * Mat4::from_scale(scale);
                motion.at(time) * turn * self.transform * tumble
            }
            Some(motion @ Motion::Circle { .. }) => motion.at(time) * self.transform,
            Some(motion @ Motion::Keys(_)) => motion.at(time),
        }
    }
}

/// Always the same number from 0 to 1 for the same index.
pub fn random_of(index: usize) -> f32 {
    // The steps of the golden ratio, so that neighbors differ a lot.
    ((index as u32).wrapping_mul(2_654_435_769) >> 8) as f32 / 16_777_216.0
}

/// What a light is like at a time.
pub type LightKeys = Arc<dyn Fn(f32) -> Light + Send + Sync>;

/// Where a lamp sends its light.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Beam {
    AllAround,
    /// In a cone. `angle` is from one side to the other, in radians, and `softness` the part of it that
    /// gets darker toward the edge.
    Cone {
        angle: f32,
        softness: f32,
    },
    /// From the front of a rectangle, whose width goes along x and its height along y.
    Rectangle {
        width: f32,
        height: f32,
    },
}

/// A lamp.
#[derive(Clone)]
pub struct Light {
    pub position: Vec3,
    /// Radiant intensity, so the light at distance d is `color / d²`. Straight ahead, if it only shines
    /// one way.
    pub color: Vec3,
    /// Beyond this distance it lights nothing.
    pub range: f32,
    /// The radius of what shines, in meters. A large one gives soft shadows, 0 sharp ones.
    pub size: f32,
    pub beam: Beam,
    /// How it is turned. Without that, it shines along -z, which is forward.
    pub turn: Quat,
    pub motion: Option<Motion>,
    /// Also its color and range can change. Then nothing else of it counts.
    pub keys: Option<LightKeys>,
}

impl Light {
    pub fn at(&self, time: f32) -> Self {
        let mut light = match &self.keys {
            Some(keys) => keys(time),
            None => self.clone(),
        };
        if let Some(motion) = &self.motion {
            light.position += motion.at(time).transform_point3(Vec3::ZERO);
            if light.beam != Beam::AllAround {
                light.turn = motion.turn_at(time, light.turn);
            }
        }
        light
    }

    /// Whether it is different at some other time.
    pub fn changes(&self) -> bool {
        self.motion.is_some() || self.keys.is_some()
    }
}

/// The light from far away.
#[derive(Clone, Copy, PartialEq)]
pub struct Sky {
    /// Towards the sun, normalized.
    pub sun_direction: Vec3,
    /// The light on a surface that faces the sun.
    pub sun_color: Vec3,
    pub zenith: Vec3,
    pub horizon: Vec3,
    /// How much of the sun's light the air spreads around it, which also brightens the fog there.
    pub haze: f32,
    /// How quickly distant things fade into the sky. 0 is never.
    pub fog: f32,
    /// Everything is multiplied by this before it is shown.
    pub exposure: f32,
    /// Shows `Scene::environment` instead of `zenith` and `horizon`.
    pub map: Option<SkyMap>,
    pub weather: Weather,
    pub look: Look,
}

/// How an HDRI is shown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SkyMap {
    /// Around the upright axis, in radians.
    pub turn: f32,
    pub strength: f32,
    /// Whether it is seen behind the scene. Without that, `zenith` and `horizon` are.
    pub background: bool,
}

impl Sky {
    /// The sky's brightness in a direction. Must match `sky` in common.wgsl, which
    /// also adds the haze around the sun.
    fn color(&self, up: f32) -> Vec3 {
        self.horizon.lerp(self.zenith, up.max(0.0).sqrt())
    }

    /// The light from the whole sky, without the haze, on surfaces facing down, sideways and up.
    ///
    /// The sky only changes with height, so a curve through these three gives the rest.
    pub fn irradiance(&self) -> [Vec3; 3] {
        const STEPS: u32 = 32;
        [-1.0, 0.0, 1.0].map(|normal_y: f32| {
            let normal_x = (1.0 - normal_y * normal_y).sqrt();
            let mut sum = Vec3::ZERO;
            for i in 0..STEPS {
                let up = (i as f32 + 0.5) / STEPS as f32 * 2.0 - 1.0;
                let side = (1.0 - up * up).sqrt();
                for j in 0..STEPS {
                    let angle = (j as f32 + 0.5) / STEPS as f32 * std::f32::consts::TAU;
                    let cosine = normal_y * up + normal_x * side * angle.cos();
                    sum += self.color(up) * cosine.max(0.0);
                }
            }
            sum * (4.0 * std::f32::consts::PI / (STEPS * STEPS) as f32)
        })
    }
}

/// Something with bones, such as a person, that plays animations.
#[derive(Clone)]
pub struct Character {
    pub rig: Arc<Rig>,
    /// What it plays. Scripts change this while the scene is shown.
    pub playing: SharedPlaying,
    /// The places of its meshes in `Scene::meshes`. They bend with it, so only those of a
    /// crowd that move the same way have the same ones.
    pub meshes: Vec<usize>,
    /// A ball around it, wherever its animations move it, in the space of the object.
    pub reach: (Vec3, f32),
    /// Those of its meshes that swing, by their places in `Scene::meshes`.
    pub loose: Vec<(usize, Loose)>,
}

impl Character {
    fn pose_at(&self, time: f32) -> Pose {
        pose_of(&self.playing, &self.rig, time)
    }

    /// How strong each shape of its face is.
    pub fn face_at(&self, time: f32) -> Vec<f32> {
        read(&self.playing).face(time, &self.rig)
    }

    /// What moves the vertices that follow each of its joints.
    pub fn joints_at(&self, time: f32) -> Vec<Mat4> {
        self.rig.joints(&self.pose_at(time))
    }

    fn is_same_at(&self, a: f32, b: f32) -> bool {
        let playing = read(&self.playing);
        let is_still = !playing.moves() && !playing.changed_after(a.min(b));
        // Something else can have started since, in the same pose at both times.
        a == b
            // The wind never rests.
            || self.loose.is_empty() && (is_still
            || !playing.changed_after(a.min(b))
                && playing.pose(a, &self.rig) == playing.pose(b, &self.rig)
                && playing.face(a, &self.rig) == playing.face(b, &self.rig))
    }
}

/// The materials that many objects share, and their places in `Scene::materials`.
#[derive(Default)]
pub struct SharedMaterials(HashMap<[u32; 17], usize>);

impl SharedMaterials {
    /// Only for what never changes its material.
    pub fn place(&mut self, scene: &mut Scene, material: Material) -> usize {
        let place = self.0.entry(material.key());
        *place.or_insert_with(|| scene.material(material))
    }
}

#[derive(Clone)]
pub struct Scene {
    pub name: &'static str,
    /// Edited versions of a scene share those that didn't change, which is how to tell that they
    /// are the same.
    pub meshes: Vec<Arc<Mesh>>,
    pub materials: Vec<Material>,
    /// These are shared too.
    pub images: Vec<Arc<Image>>,
    pub graphs: Graphs,
    /// The materials that are different at other times, each only once.
    pub changing_materials: Vec<(usize, MaterialKeys)>,
    /// In order of mesh, so that all objects with one mesh are drawn together. Those with parts
    /// cut out come last. After all of them come those that are see-through, in any order.
    pub objects: Vec<Object>,
    pub characters: Vec<Character>,
    /// Boxes that put their material on what is inside. They have no meaningful mesh.
    pub decals: Vec<Object>,
    /// Level surfaces of water. `sway` is how high its waves are. They have no mesh either.
    pub waters: Vec<Object>,
    pub emitters: Vec<crate::particles::Emitter>,
    pub lights: Vec<Light>,
    /// In order of their priority.
    pub volumes: Vec<Volume>,
    /// The sky at each time.
    pub sky: Arc<dyn Fn(f32) -> Sky + Send + Sync>,
    /// The HDRI of `Sky::map`.
    pub environment: Option<Arc<Environment>>,
    /// Where the camera is at each moment when measuring.
    pub path: fn(f32) -> Camera,
}

impl Scene {
    /// Everything that physics places, in the same order as `place_like`.
    fn placed(&mut self) -> impl Iterator<Item = &mut Motion> {
        let objects = self.objects.iter_mut().map(|object| &mut object.motion);
        let lights = self.lights.iter_mut().map(|light| &mut light.motion);
        let emitters = (self.emitters.iter_mut()).map(|emitter| &mut emitter.source.motion);
        (objects.chain(lights).chain(emitters))
            .filter_map(Option::as_mut)
            .filter(|motion| matches!(motion, Motion::Placed(_) | Motion::Held(_)))
    }

    /// Where physics put everything, for a copy of this scene.
    pub fn places(&mut self) -> Vec<Motion> {
        self.placed().map(|motion| motion.clone()).collect()
    }

    /// Puts everything where `places` of a copy says.
    pub fn place_like(&mut self, places: Vec<Motion>) {
        for (motion, place) in self.placed().zip(places) {
            *motion = place;
        }
    }

    /// True if nothing in the scene, or its sky, is different at the two times.
    #[cfg(test)]
    pub fn is_same_at(&self, a: f32, b: f32) -> bool {
        self.is_same_with(&self.moving(), a, b)
    }

    /// The places of the objects that move. Going through all objects takes milliseconds in a large
    /// scene, so `SceneData` remembers them.
    pub fn moving(&self) -> Vec<usize> {
        let moves = |index: &usize| self.objects[*index].motion.is_some();
        (0..self.objects.len()).filter(moves).collect()
    }

    /// `is_same_at`, for those who know what `moving` returned.
    pub fn is_same_with(&self, moving: &[usize], a: f32, b: f32) -> bool {
        let known = |motion: &Option<Motion>| {
            (motion.as_ref()).is_none_or(|motion| motion.knows(a) && motion.knows(b))
        };
        let same_object = |object: &Object| {
            object.motion.is_none()
                || known(&object.motion) && object.transform_at(a) == object.transform_at(b)
        };
        let same_light = |light: &Light| {
            let [a, b] = [a, b].map(|time| light.at(time));
            known(&light.motion)
                && (a.position, a.color, a.range, a.size) == (b.position, b.color, b.range, b.size)
                && (a.beam, a.turn) == (b.beam, b.turn)
        };
        a == b
            || (moving.iter()).all(|index| same_object(&self.objects[*index]))
                && self.decals.iter().all(same_object)
                && self.waters.iter().all(same_object)
                && self.lights.iter().all(same_light)
                && self.characters.iter().all(|one| one.is_same_at(a, b))
                && !self.graphs.change
                && (self.changing_materials.iter()).all(|(_, keys)| keys(a) == keys(b))
                && (self.sky)(a) == (self.sky)(b)
                && crate::weather::cover(self, a) == crate::weather::cover(self, b)
    }

    /// The sky at a time, with the fog and the look that a camera has where it is, and how much
    /// `Look::film_tone` counts.
    pub fn sky_around(&self, time: f32, camera: Vec3) -> (Sky, f32) {
        let mut sky = (self.sky)(time);
        let mood = Mood {
            fog: sky.fog,
            exposure: sky.exposure,
            look: sky.look,
            film_tone: f32::from(sky.look.film_tone),
        };
        let mood = mood.within(&self.volumes, camera);
        (sky.fog, sky.exposure, sky.look) = (mood.fog, mood.exposure, mood.look);
        (sky, mood.film_tone)
    }

    /// The materials as they are at a time.
    pub fn materials_at(&self, time: f32) -> Vec<Material> {
        let mut materials = self.materials.clone();
        for (index, keys) in &self.changing_materials {
            materials[*index] = keys(time);
        }
        materials
    }

    pub fn new(
        name: &'static str,
        sky: impl Fn(f32) -> Sky + Send + Sync + 'static,
        path: fn(f32) -> Camera,
    ) -> Self {
        Self {
            name,
            meshes: Vec::new(),
            materials: Vec::new(),
            images: Vec::new(),
            graphs: Graphs::default(),
            changing_materials: Vec::new(),
            objects: Vec::new(),
            characters: Vec::new(),
            decals: Vec::new(),
            waters: Vec::new(),
            emitters: Vec::new(),
            lights: Vec::new(),
            volumes: Vec::new(),
            sky: Arc::new(sky),
            environment: None,
            path,
        }
    }

    pub fn mesh(&mut self, mesh: Mesh) -> usize {
        self.meshes.push(Arc::new(mesh.with_lods()));
        self.meshes.len() - 1
    }

    pub fn material(&mut self, material: Material) -> usize {
        self.materials.push(material);
        self.materials.len() - 1
    }

    pub fn add(&mut self, mesh: usize, material: usize, transform: Mat4) -> &mut Object {
        self.objects.push(Object {
            mesh,
            material,
            transform,
            motion: None,
            sway: 0.0,
            clear: 0.0,
            random: random_of(self.objects.len()),
        });
        self.objects.last_mut().expect("just added")
    }

    /// Call once everything has been added.
    pub fn finish(mut self) -> Self {
        let materials = &self.materials;
        self.objects.sort_by_key(|object| {
            let material = &materials[object.material];
            (
                material.see_through,
                object.mesh,
                material.is_cut_out(),
                material.two_sided,
            )
        });
        self.graphs.soft = self.objects.iter().any(|object| object.clear > 0.0);
        self.graphs.weather = crate::weather::is_there(&self);
        self.graphs.scatters = materials.iter().any(|material| material.scatter > 0.0);
        self
    }

    /// If there are particles that something can be in the way of.
    pub fn particles_hit(&self) -> bool {
        (self.emitters.iter()).any(|emitter| emitter.hits() || emitter.is_volume())
    }

    /// How many objects are not see-through. They come first.
    pub fn solid_count(&self) -> usize {
        self.objects
            .partition_point(|object| !self.materials[object.material].see_through)
    }

    pub fn triangles(&self) -> usize {
        self.objects
            .iter()
            .map(|object| self.meshes[object.mesh].indices.len() / 3)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    #[test]
    fn an_even_sky_lights_every_side_the_same() {
        let sky = Sky {
            sun_direction: Vec3::Y,
            sun_color: Vec3::ZERO,
            zenith: Vec3::ONE,
            horizon: Vec3::ONE,
            fog: 0.0,
            haze: 0.0,
            exposure: 1.0,
            map: None,
            weather: Weather::default(),
            look: Look::default(),
        };
        for light in sky.irradiance() {
            assert!((light.x - PI).abs() < 0.02, "{light}");
        }
    }

    #[test]
    fn only_time_that_moves_something_counts() {
        let scene = |name| crate::scenes::by_name(name).unwrap();
        assert!(!scene("demo").is_same_at(0.0, 1.0));
        assert!(!scene("outdoor").is_same_at(0.0, 1.0));
        let mut still = scene("demo");
        still
            .objects
            .iter_mut()
            .for_each(|object| object.motion = None);
        still
            .lights
            .iter_mut()
            .for_each(|light| light.motion = None);
        assert!(still.is_same_at(0.0, 1.0));
    }

    #[test]
    fn a_circle_moves_and_a_spin_does_not() {
        let object = |motion| Object {
            sway: 0.0,
            clear: 0.0,
            random: 0.5,
            mesh: 0,
            material: 0,
            transform: Mat4::from_translation(Vec3::X),
            motion: Some(motion),
        };
        let spin = object(Motion::Spin {
            vertical: 1.0,
            horizontal: 1.0,
        });
        assert!(
            spin.transform_at(2.0)
                .w_axis
                .truncate()
                .abs_diff_eq(Vec3::X, 1e-6)
        );
        let circle = object(Motion::Circle {
            radii: [2.0, 2.0],
            speed: 1.0,
            phase: 0.0,
        });
        let position = circle.transform_at(0.0).w_axis.truncate();
        assert!(position.abs_diff_eq(Vec3::X * 3.0, 1e-6));
    }

    #[test]
    fn a_spot_lamp_turns_with_what_moves_it() {
        let up = Mat4::from_rotation_x(PI * 0.5) * Mat4::from_translation(Vec3::ZERO);
        let lamp = |motion| Light {
            position: Vec3::ZERO,
            color: Vec3::ONE,
            range: 5.0,
            size: 0.0,
            beam: Beam::Cone {
                angle: 1.0,
                softness: 0.2,
            },
            turn: Quat::IDENTITY,
            motion: Some(motion),
            keys: None,
        };
        let shines = |lamp: &Light, time| lamp.at(time).turn * Vec3::NEG_Z;
        let keys = lamp(Motion::Keys(Arc::new(move |_| up)));
        assert!(shines(&keys, 0.0).abs_diff_eq(Vec3::Y, 1e-5));
        let tumbling = lamp(Motion::Edited {
            radii: [0.0; 2],
            speed: 0.0,
            phase: 0.0,
            turning: 0.0,
            tumbling: PI,
            scale: Vec3::ONE,
        });
        assert!(shines(&tumbling, 0.0).abs_diff_eq(Vec3::NEG_Z, 1e-5));
        assert!(shines(&tumbling, 0.5).abs_diff_eq(Vec3::Y, 1e-5));
        let placed = lamp(Motion::Placed(Box::new(Placed::new(0, Vec3::ZERO, up))));
        assert!(shines(&placed, 0.0).abs_diff_eq(Vec3::Y, 1e-5));
    }
}
