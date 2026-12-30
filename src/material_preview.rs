//! Pictures of materials: the large one next to the nodes, and a ball for each in the assets.
//!
//! Both are drawn like the scene itself, by a renderer of their own, and only when they change.

use std::{collections::VecDeque, sync::Arc};

use egui::TextureId;
use glam::{Mat4, UVec2, Vec3};

use crate::document::same_images;
use crate::{
    camera::Camera,
    document::Shape,
    editor::Editor,
    gpu::Gpu,
    material_graph::Graph,
    materials::{ImageAsset, MaterialAsset, Source, by_id},
    renderer::{Frame, Renderer},
    scene::{Material, Scene},
    settings::Settings,
    ui_painter::UiPainter,
    window_target::create_shown,
};

/// The picture next to the nodes.
pub const PREVIEW: TextureId = TextureId::User(1 << 33);
pub const SHAPES: [Shape; 3] = [Shape::Sphere, Shape::Cube, Shape::Plane];

/// The picture of a material on a ball.
pub fn ball(material: u32) -> TextureId {
    TextureId::User(1 << 32 | u64::from(material))
}

/// Larger than they are shown, so that their edges are smooth.
const BALL_SIZE: u32 = 256;
const BALLS_PER_FRAME: usize = 4;
/// So far apart that no ball is in the picture of another.
const GAP: f32 = 100.0;
/// From here a ball fills most of a square picture.
const DISTANCE: f32 = 2.08;

/// What changed, and has to be drawn again.
#[derive(Default)]
pub struct Order {
    /// The material next to the nodes.
    scene: Option<Scene>,
    /// How large it is in pixels, and the time in seconds. None if it is not seen.
    size: Option<(UVec2, f32)>,
    balls: Option<Scene>,
    /// The materials in the order of the balls in that scene.
    places: Vec<u32>,
    /// Those that look different now.
    changed: Vec<u32>,
    gone: Vec<u32>,
}

/// What the last pictures were made of.
#[derive(Default)]
pub struct Shown {
    draft: Option<Draft>,
    materials: Vec<Arc<MaterialAsset>>,
    images: Vec<Arc<ImageAsset>>,
    /// The size of the picture next to the nodes, in pixels.
    pub size: UVec2,
}

#[derive(PartialEq)]
struct Draft {
    material: u32,
    graph: Graph,
    previewed: Option<u32>,
    shape: usize,
    turned: [f32; 2],
    images: Vec<Arc<ImageAsset>>,
}

impl Shown {
    /// Lets all pictures be drawn again, for an image that changed.
    pub fn forget(&mut self) {
        self.draft = None;
        self.images.clear();
        self.materials.clear();
    }
}

impl Editor {
    /// What is new about the materials since the last call.
    pub fn take_previews(&mut self) -> Order {
        let mut order = Order::default();
        self.balls(&mut order);
        let Some((material, graph)) = self.shown_graph() else {
            self.materials.previews.draft = None;
            return order;
        };
        let tabs = &self.materials;
        order.size = Some((tabs.previews.size, self.seconds()));
        let draft = Draft {
            material,
            graph: graph.clone(),
            previewed: tabs.previewed,
            shape: tabs.shape,
            turned: tabs.turned,
            images: self.document.images.clone(),
        };
        if self.materials.previews.draft.as_ref() == Some(&draft) {
            return order;
        }
        let known = self.materials.previews.draft.as_ref();
        let is_other = known.is_none_or(|known| known.material != material);
        let mut is_right = false;
        let scene = self
            .library
            .stage(&self.document, draft.graph.images(), |maker| {
                let found = maker.graph(&draft.graph, draft.previewed);
                is_right = found.is_some();
                let [yaw, pitch] = draft.turned;
                let turn = Mat4::from_rotation_x(pitch) * Mat4::from_rotation_y(yaw);
                let shape = match SHAPES[draft.shape] {
                    Shape::Cube => turn * Mat4::from_scale(Vec3::splat(1.15)),
                    // It stands, to be seen from the front.
                    Shape::Plane => {
                        turn * Mat4::from_rotation_x(1.2) * Mat4::from_scale(Vec3::splat(1.9))
                    }
                    _ => turn,
                };
                let plain = Material::plain([0.2; 3], 0.6);
                vec![(SHAPES[draft.shape], found.unwrap_or(plain), shape)]
            });
        // With an error, the last one that worked stays.
        if is_right || is_other {
            order.scene = Some(scene);
        }
        self.materials.previews.draft = Some(draft);
        order
    }

    fn balls(&mut self, order: &mut Order) {
        let shown = &self.materials.previews;
        let materials = &self.document.materials;
        let same_images = same_images(&shown.images, &self.document.images);
        let is_same = |material: &Arc<MaterialAsset>| {
            by_id(&shown.materials, material.id)
                .is_some_and(|known| Arc::ptr_eq(known, material) || known.looks_like(material))
        };
        let changed: Vec<u32> = materials
            .iter()
            .filter(|material| !same_images || !is_same(material))
            .map(|material| material.id)
            .collect();
        let gone = shown.materials.iter().map(|known| known.id);
        let gone = gone.filter(|id| by_id(materials, *id).is_none());
        order.gone = gone.collect();
        if changed.is_empty() && order.gone.is_empty() {
            return;
        }
        for material in materials {
            // It also looks different if one that it follows does.
            let mut next = Some(material);
            for _ in 0..=materials.len() {
                let Some(known) = next else { break };
                if changed.contains(&known.id) {
                    order.changed.push(material.id);
                    break;
                }
                next = match &known.source {
                    Source::Instance { parent, .. } => by_id(materials, *parent),
                    Source::Nodes { .. } => None,
                };
            }
        }
        if !order.changed.is_empty() {
            let graphs = materials.iter().filter_map(|known| match &known.source {
                Source::Nodes { graph, .. } => Some(graph),
                Source::Instance { .. } => None,
            });
            let images = graphs.flat_map(Graph::images);
            order.places = materials.iter().map(|material| material.id).collect();
            order.balls = Some(self.library.stage(&self.document, images, |maker| {
                let balls = materials.iter().enumerate().map(|(place, material)| {
                    let found = maker.material(material.id);
                    let material = found.unwrap_or(Material::plain([0.2; 3], 0.6));
                    let transform = Mat4::from_translation(Vec3::X * place as f32 * GAP);
                    (Shape::Sphere, material, transform)
                });
                balls.collect()
            }));
        }
        let shown = &mut self.materials.previews;
        shown.materials.clone_from(&self.document.materials);
        shown.images.clone_from(&self.document.images);
    }
}

/// The pictures on the graphics card.
#[derive(Default)]
pub struct Previews {
    preview: Option<(Renderer, wgpu::TextureView)>,
    balls: Option<Renderer>,
    /// The materials in the order of the balls, and those whose picture still has to be drawn.
    places: Vec<u32>,
    waiting: VecDeque<u32>,
}

impl Previews {
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        painter: &mut UiPainter,
        format: wgpu::TextureFormat,
        order: Order,
    ) {
        self.draw_preview(gpu, painter, format, order.scene, order.size);
        for id in order.gone {
            self.waiting.retain(|waiting| *waiting != id);
            painter.forget(ball(id));
        }
        let size = UVec2::splat(BALL_SIZE);
        if let Some(scene) = order.balls {
            self.places = order.places;
            show(&mut self.balls, scene, |scene| {
                Renderer::for_previews(gpu, scene, format, size)
            });
        }
        self.waiting.retain(|id| !order.changed.contains(id));
        self.waiting.extend(order.changed);
        let Some(renderer) = &mut self.balls else {
            return;
        };
        let count = self.waiting.len().min(BALLS_PER_FRAME);
        for id in self.waiting.drain(..count) {
            let Some(place) = self.places.iter().position(|known| *known == id) else {
                continue;
            };
            let view = create_shown(&gpu.device, painter, ball(id), format, size);
            draw(renderer, &view, Vec3::X * place as f32 * GAP, 0.0);
        }
    }

    fn draw_preview(
        &mut self,
        gpu: &Gpu,
        painter: &mut UiPainter,
        format: wgpu::TextureFormat,
        scene: Option<Scene>,
        size: Option<(UVec2, f32)>,
    ) {
        let Some((size, time)) = size else {
            self.preview = None;
            return;
        };
        let size = size.clamp(UVec2::splat(16), UVec2::splat(2048));
        let mut is_new = scene.is_some();
        if let Some(scene) = scene {
            let (renderer, view) = self.preview.take().unzip();
            let mut renderer = renderer;
            show(&mut renderer, scene, |scene| {
                Renderer::for_previews(gpu, scene, format, size)
            });
            let view =
                view.unwrap_or_else(|| create_shown(&gpu.device, painter, PREVIEW, format, size));
            self.preview = renderer.map(|renderer| (renderer, view));
        }
        let Some((renderer, view)) = &mut self.preview else {
            return;
        };
        let texture = view.texture();
        if UVec2::new(texture.width(), texture.height()) != size {
            renderer.resize(size);
            *view = create_shown(&gpu.device, painter, PREVIEW, format, size);
            is_new = true;
        }
        if is_new || renderer.scene.graphs.change {
            draw(renderer, view, Vec3::ZERO, time);
        }
    }
}

/// Lets a renderer show another scene.
fn show(known: &mut Option<Renderer>, scene: Scene, make: impl FnOnce(Scene) -> Renderer) {
    let scene = match known {
        Some(renderer) => match renderer.edit(scene, 0.0) {
            Ok(_) => return,
            Err(scene) => *scene,
        },
        None => scene,
    };
    *known = Some(make(scene));
}

fn draw(renderer: &mut Renderer, view: &wgpu::TextureView, center: Vec3, time: f32) {
    let settings = Settings::parse("none+sun+sky+culling").expect("these techniques exist");
    let frame = Frame {
        camera: Camera::new(center + Vec3::Z * DISTANCE, center),
        time,
        settings,
        grid: false,
    };
    renderer.draw(view, &frame, None);
}
