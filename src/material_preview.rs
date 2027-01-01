//! Pictures of materials: the large one next to the nodes, and a ball for each in the assets.
//!
//! Both are drawn like the scene itself, by a renderer of their own, and only when they change.

use std::{
    collections::VecDeque,
    sync::{Arc, mpsc},
    thread,
};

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
    /// It is another material than the one seen last.
    is_other: bool,
    /// How large it is in pixels, and the time in seconds. None if it is not seen.
    size: Option<(UVec2, f32)>,
    balls: Option<Scene>,
    /// The materials in the order of the balls in that scene.
    places: Vec<u32>,
    /// Those that look different now.
    changed: Vec<u32>,
    gone: Vec<u32>,
}

impl Order {
    /// True if no picture is drawn or thrown away. The one next to the nodes is, while it is seen.
    pub fn is_empty(&self) -> bool {
        self.scene.is_none()
            && self.size.is_none()
            && self.balls.is_none()
            && self.changed.is_empty()
            && self.gone.is_empty()
    }

    /// True if everything stays as it was.
    #[cfg(test)]
    pub fn draws_nothing_new(&self) -> bool {
        self.scene.is_none() && self.balls.is_none() && self.gone.is_empty()
    }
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

struct Draft {
    material: u32,
    graph: Graph,
    previewed: Option<u32>,
    shape: usize,
    turned: [f32; 2],
    images: Vec<Arc<ImageAsset>>,
}

impl Draft {
    /// True if the picture of both is the same. The places of the nodes are not in it.
    fn looks_like(&self, other: &Self) -> bool {
        self.material == other.material
            && self.graph.differs_only_in_layout(&other.graph)
            && (self.previewed, self.shape, self.turned)
                == (other.previewed, other.shape, other.turned)
            && self.images == other.images
    }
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
        let known = self.materials.previews.draft.as_ref();
        if known.is_some_and(|known| known.looks_like(&draft)) {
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
                let moved = Some((material, draft.graph.clone()));
                let moved = moved.filter(|_| draft.previewed.is_none());
                vec![(SHAPES[draft.shape], found.unwrap_or(plain), shape, moved)]
            });
        // With an error, the last one that worked stays.
        if is_right || is_other {
            order.scene = Some(scene);
            order.is_other = is_other;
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
            let chosen = materials
                .iter()
                .flat_map(|known| self.document.chosen_images(known));
            let images = graphs.flat_map(Graph::images).chain(chosen);
            order.places = materials.iter().map(|material| material.id).collect();
            order.balls = Some(self.library.stage(&self.document, images, |maker| {
                let balls = materials.iter().enumerate().map(|(place, material)| {
                    let found = maker.material(material.id);
                    let moved = material.resolve(materials);
                    let moved =
                        moved.map(|(_, graph, values)| (material.id, graph.with_values(&values)));
                    let material = found.unwrap_or(Material::plain([0.2; 3], 0.6));
                    let transform = Mat4::from_translation(Vec3::X * place as f32 * GAP);
                    (Shape::Sphere, material, transform, moved)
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
    preview: Compiled,
    view: Option<wgpu::TextureView>,
    /// The renderer still shows another material than the one that is open.
    is_behind: bool,
    balls: Compiled,
    /// The materials in the order of the balls, and those whose picture still has to be drawn.
    places: Vec<u32>,
    waiting: VecDeque<u32>,
}

impl Previews {
    /// True if some still have to be drawn.
    pub fn is_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    pub fn draw(
        &mut self,
        gpu: &Gpu,
        painter: &mut UiPainter,
        format: wgpu::TextureFormat,
        order: Order,
    ) {
        self.draw_preview(
            gpu,
            painter,
            format,
            order.scene,
            order.is_other,
            order.size,
        );
        for id in order.gone {
            self.waiting.retain(|waiting| *waiting != id);
            painter.forget(ball(id));
        }
        let size = UVec2::splat(BALL_SIZE);
        if let Some(scene) = order.balls {
            self.places = order.places;
            self.balls.wanted = Some(scene);
        }
        self.balls.update(gpu, format, size);
        self.waiting.retain(|id| !order.changed.contains(id));
        self.waiting.extend(order.changed);
        // Until the shaders are there, the old pictures stay.
        if self.balls.is_compiling() {
            return;
        }
        let Some(renderer) = &mut self.balls.renderer else {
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
        is_other: bool,
        size: Option<(UVec2, f32)>,
    ) {
        // While it is not seen, it is kept, because making it again takes a while.
        let Some((size, time)) = size else {
            return;
        };
        let size = size.clamp(UVec2::splat(16), UVec2::splat(2048));
        if let Some(scene) = scene {
            self.preview.wanted = Some(scene);
        }
        let mut is_new = self.preview.update(gpu, format, size);
        self.is_behind = (self.is_behind || is_other) && self.preview.is_compiling();
        // The picture of another material would be taken for this one.
        if self.is_behind {
            if is_other {
                self.view = Some(create_shown(&gpu.device, painter, PREVIEW, format, size));
            }
            return;
        }
        let view = self
            .view
            .get_or_insert_with(|| create_shown(&gpu.device, painter, PREVIEW, format, size));
        let Some(renderer) = &mut self.preview.renderer else {
            return;
        };
        let texture = view.texture();
        if UVec2::new(texture.width(), texture.height()) != size {
            *view = create_shown(&gpu.device, painter, PREVIEW, format, size);
            is_new = true;
        }
        if renderer.size() != size {
            renderer.resize(size);
            is_new = true;
        }
        if is_new || renderer.scene.graphs.change {
            draw(renderer, view, Vec3::ZERO, time);
        }
    }
}

/// A renderer for one of the pictures. Its shaders are compiled by another thread, so that the
/// window does not stop while they are.
#[derive(Default)]
struct Compiled {
    renderer: Option<Renderer>,
    /// The scene to show next.
    wanted: Option<Scene>,
    compiling: Option<mpsc::Receiver<Renderer>>,
}

impl Compiled {
    /// True if the renderer doesn't show the last scene yet.
    fn is_compiling(&self) -> bool {
        self.compiling.is_some() || self.wanted.is_some()
    }

    /// Returns true if the renderer now shows something else.
    fn update(&mut self, gpu: &Gpu, format: wgpu::TextureFormat, size: UVec2) -> bool {
        let mut is_new = false;
        if let Some(compiling) = &self.compiling {
            match compiling.try_recv() {
                Ok(renderer) => {
                    self.renderer = Some(renderer);
                    self.compiling = None;
                    is_new = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.compiling = None;
                    // It would draw what it has in the wrong places. A newer scene that waits
                    // is compiled next.
                    self.renderer = None;
                }
            }
        }
        let Some(scene) = self.wanted.take() else {
            return is_new;
        };
        if let Some(renderer) = &mut self.renderer
            && renderer.has_shaders_for(&scene)
        {
            // What is being compiled is out of date, such as after undo.
            self.compiling = None;
            let edited = renderer.edit(scene, 0.0);
            debug_assert!(edited.is_ok(), "it has the same meshes");
            return true;
        }
        if self.compiling.is_none() {
            let (sender, receiver) = mpsc::channel();
            let gpu = gpu.clone();
            thread::spawn(move || {
                let _ = sender.send(Renderer::for_previews(&gpu, scene, format, size));
            });
            self.compiling = Some(receiver);
        } else {
            self.wanted = Some(scene);
        }
        is_new
    }
}

fn draw(renderer: &mut Renderer, view: &wgpu::TextureView, center: Vec3, time: f32) {
    let settings =
        Settings::parse("none+sun+sky+culling+subsurface").expect("these techniques exist");
    let frame = Frame {
        camera: Camera::new(center + Vec3::Z * DISTANCE, center),
        time,
        settings,
        grid: false,
    };
    renderer.draw(view, &frame, None);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{
        document::{Document, Library},
        material_graph::{Graph, Kind, Wire},
    };

    fn wire(from: u32, to: u32, input: &str) -> Wire {
        Wire {
            from,
            output: "out".into(),
            to,
            input: input.into(),
        }
    }

    /// A ball whose color goes through this many nodes. Each makes another shader.
    fn scene(library: &Library, nodes: usize) -> Scene {
        let mut graph = Graph::default();
        let mut from = graph
            .add(Kind::Constant, [0.0; 2])
            .expect("it can be added");
        for _ in 0..nodes {
            let next = graph
                .add(Kind::OneMinus, [0.0; 2])
                .expect("it can be added");
            graph.wires.push(wire(from, next, "input"));
            from = next;
        }
        let main = graph.main().id;
        graph.wires.push(wire(from, main, "base_color"));
        let document = Document::default();
        library.stage(&document, std::iter::empty(), |maker| {
            let material = maker.graph(&graph, None).expect("the graph works");
            vec![(Shape::Sphere, material, Mat4::IDENTITY, None)]
        })
    }

    #[test]
    #[ignore = "needs a graphics card"]
    fn shaders_are_compiled_while_the_old_picture_stays() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut compiled = Compiled::default();
        // Scenes of one library have the same meshes.
        let library = Library::new();
        let wait = |compiled: &mut Compiled| {
            while !compiled.update(&gpu, format, UVec2::splat(64)) {
                thread::sleep(Duration::from_millis(5));
            }
        };
        compiled.wanted = Some(scene(&library, 0));
        assert!(!compiled.update(&gpu, format, UVec2::splat(64)));
        assert!(compiled.renderer.is_none() && compiled.is_compiling());
        wait(&mut compiled);
        assert!(!compiled.is_compiling());

        compiled.wanted = Some(scene(&library, 1));
        compiled.update(&gpu, format, UVec2::splat(64));
        let shown = compiled.renderer.as_ref().expect("the old one stays");
        assert!(!shown.has_shaders_for(&scene(&library, 1)) && compiled.is_compiling());
        wait(&mut compiled);
        let shown = compiled.renderer.as_ref().expect("it was compiled");
        assert!(shown.has_shaders_for(&scene(&library, 1)));

        // Going back before the next one is there needs no compiling.
        compiled.wanted = Some(scene(&library, 2));
        compiled.update(&gpu, format, UVec2::splat(64));
        compiled.wanted = Some(scene(&library, 1));
        assert!(compiled.update(&gpu, format, UVec2::splat(64)));
        assert!(!compiled.is_compiling());
    }
}
