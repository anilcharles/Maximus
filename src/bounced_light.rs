//! Light that reaches a surface after bouncing off others.
//!
//! There are several ways to find it. All of them do the same for the renderer: they fill a
//! texture with the light that arrives at each pixel. So they can be swapped, and compared.

use glam::UVec2;

use crate::{
    camera::Camera,
    probes::{self, Probes},
    profiler::Profiler,
    scene::Scene,
    scene_data::SceneData,
    screen_light::{self, ScreenLight},
    settings::Settings,
    simulation::Snapshot,
};

/// The textures that a method can look at. They belong to the renderer.
pub struct Views<'a> {
    pub size: UVec2,
    pub normal: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    pub motion: &'a wgpu::TextureView,
    /// The lit picture. While a method runs, it still shows the frame before.
    pub lit: &'a wgpu::TextureView,
    pub frame_buffer: &'a wgpu::Buffer,
    pub data: &'a SceneData,
}

/// What changes with every frame.
pub struct Moment<'a> {
    pub snapshot: &'a Snapshot,
    pub camera: &'a Camera,
}

/// One way to find bounced light.
pub trait BouncedLight {
    /// Follows the world, before anything is drawn. Buffers can be sent here.
    fn update(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, moment: &Moment);

    /// False if it needs `bind` again, because its own buffers are new ones.
    fn is_bound(&self) -> bool;

    /// Uses other textures and buffers from now on.
    fn bind(&mut self, device: &wgpu::Device, views: &Views);

    /// Fills `light`. Runs after the G-buffer is drawn, and before it is lit.
    fn draw(&self, encoder: &mut wgpu::CommandEncoder, profiler: &mut Option<&mut Profiler>);

    /// For each pixel: all light that arrives after bouncing, or from the sky. Alpha is 1 if small
    /// things nearby may still block it, which ambient occlusion then adds.
    /// `None` before `bind`.
    fn light(&self) -> Option<&wgpu::TextureView>;
}

/// Makes a method ready for a scene.
type Maker = fn(&wgpu::Device, &Pipelines, &Scene) -> Box<dyn BouncedLight>;

/// Every method, by the name of its technique. If several are on, the first counts.
const METHODS: [(&str, Maker); 2] = [
    ("probes", |device, pipelines, scene| {
        Box::new(Probes::new(device, &pipelines.probes, scene))
    }),
    ("screengi", |device, pipelines, _| {
        Box::new(ScreenLight::new(device, &pipelines.screen))
    }),
];

/// The pipelines of all methods. They are made at the start, whichever method is used.
#[derive(Clone)]
pub struct Pipelines {
    probes: probes::Pipelines,
    screen: screen_light::Pipelines,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            probes: probes::Pipelines::new(device),
            screen: screen_light::Pipelines::new(device),
        }
    }
}

/// The method that is on, if any.
pub fn method(settings: Settings) -> Option<&'static str> {
    let mut names = METHODS.iter().map(|(name, _)| *name);
    names.find(|name| settings.has(name))
}

pub fn create(
    name: &str,
    device: &wgpu::Device,
    pipelines: &Pipelines,
    scene: &Scene,
) -> Option<Box<dyn BouncedLight>> {
    let (_, make) = METHODS.iter().find(|(known, _)| *known == name)?;
    Some(make(device, pipelines, scene))
}
