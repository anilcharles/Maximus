//! What the engine would have to offer for style B: objects that each have their own update method.

use maximus::prelude::*;

/// What every object has.
#[derive(Clone)]
pub struct Body {
    pub tag: &'static str,
    pub position: Vec3,
    pub size: f32,
    pub model: Model,
    pub material: Material,
    pub health: f32,
    pub removed: bool,
}

impl Body {
    pub fn new(tag: &'static str, position: Vec3, model: Model, material: Material) -> Self {
        Self {
            tag,
            position,
            size: 1.0,
            model,
            material,
            health: 1.0,
            removed: false,
        }
    }
}

pub trait Behaviour {
    fn update(&mut self, me: &mut Body, scene: &mut Scene);
}

pub struct Scene {
    pub input: Input,
    pub delta: f32,
    pub text: String,
    pub banner: String,
    pub objects: Vec<(Body, Option<Box<dyn Behaviour>>)>,
    added: Vec<(Body, Option<Box<dyn Behaviour>>)>,
}

impl Scene {
    pub fn new() -> Self {
        Self {
            input: Input::default(),
            delta: 0.0,
            text: String::new(),
            banner: String::new(),
            objects: Vec::new(),
            added: Vec::new(),
        }
    }

    pub fn add(&mut self, body: Body, behaviour: impl Behaviour + 'static) {
        self.added.push((body, Some(Box::new(behaviour))));
    }

    /// All others with a tag. The object that is being updated is not among them.
    pub fn with_tag(&mut self, tag: &'static str) -> impl Iterator<Item = &mut Body> {
        let bodies = self
            .objects
            .iter_mut()
            .filter(|(_, behaviour)| behaviour.is_some());
        bodies
            .map(|(body, _)| body)
            .filter(move |body| body.tag == tag)
    }

    pub fn frame(&mut self, delta: f32) {
        self.delta = delta;
        self.objects.append(&mut self.added);
        for index in 0..self.objects.len() {
            // It is taken out, so that it can change itself and the scene.
            let (body, behaviour) = &mut self.objects[index];
            let Some(mut taken) = behaviour.take() else {
                continue;
            };
            let mut me = body.clone();
            taken.update(&mut me, self);
            self.objects[index] = (me, Some(taken));
        }
        self.objects.retain(|(body, _)| !body.removed);
    }
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}
