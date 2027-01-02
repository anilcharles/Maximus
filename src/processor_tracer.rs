//! Path tracing on the processor, while the graphics card goes on drawing the window.
//!
//! A thread of its own has a renderer and a path tracer that run on the processor: see processor.rs.
//! It gets the scene and what to draw, and gives back pictures.

use std::{
    error::Error,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use glam::UVec2;
use wgpu::TextureUsages;

use crate::{
    gfx,
    gpu::Gpu,
    path_settings::PathSettings,
    picture::Picture,
    reference::{self, Live},
    renderer::{Frame, Renderer},
    scene::{Motion, Scene},
    tracks::Marks,
};

/// How long a picture may wait to be shown while it only gets clearer.
const SHOWS_EVERY: Duration = Duration::from_millis(100);
/// How often to look whether Open Image Denoise is done.
const LOOKS_EVERY: Duration = Duration::from_millis(15);

enum Order {
    Scene(Box<Scene>, f32),
    /// Physics moved the objects.
    Places(Vec<Motion>),
    /// What was pressed into soft ground.
    Marks(Marks),
    Draw(Wanted),
}

#[derive(Clone, Copy, PartialEq)]
struct Wanted {
    frame: Frame,
    paths: PathSettings,
    size: UVec2,
    /// It is saved once it is done.
    is_still: bool,
    /// Counts what was wanted, so that late pictures can be told apart.
    number: u32,
}

/// A picture on its way to the window.
struct Finished {
    bytes_per_row: u32,
    pixels: Vec<u8>,
    size: UVec2,
    state: State,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct State {
    number: u32,
    samples: (u32, u32),
    is_cleaning: bool,
}

/// What the thread has for the window.
#[derive(Default)]
struct Results {
    /// Only the newest.
    picture: Option<Finished>,
    problem: Option<String>,
    /// The thread has ended, because it can't go on.
    has_failed: bool,
}

type Shared = Arc<Mutex<Results>>;

fn with<T>(shared: &Shared, change: impl FnOnce(&mut Results) -> T) -> T {
    change(&mut shared.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Path traces the viewport with the processor. It has its own thread, renderer and copy of the
/// scene, because a part of a picture takes far longer than a frame of the window.
pub struct ProcessorTracer {
    orders: Sender<Order>,
    shared: Shared,
    thread: JoinHandle<()>,
    wanted: Option<Wanted>,
    /// Those that the thread has.
    marks: Marks,
    number: u32,
    is_still: bool,
    /// The picture that the window got last.
    shown: State,
    pub has_failed: bool,
}

impl ProcessorTracer {
    pub fn new(scene: Scene, format: wgpu::TextureFormat) -> Self {
        let (orders, receiver) = mpsc::channel();
        let shared = Shared::default();
        // Also dropped if the thread panics.
        let end = End(shared.clone());
        let thread = thread::spawn(move || {
            let end = end;
            if let Err(error) = work(scene, format, &receiver, &end.0) {
                with(&end.0, |results| results.problem = Some(error.to_string()));
            }
        });
        Self {
            orders,
            shared,
            thread,
            wanted: None,
            marks: Marks::default(),
            number: 0,
            is_still: false,
            shown: State::default(),
            has_failed: false,
        }
    }

    /// Lets the thread end, which can take a moment if it is just compiling shaders.
    pub fn end(self) -> JoinHandle<()> {
        self.thread
    }

    fn order(&self, order: Order) {
        // If it has ended, `take_problem` says why.
        let _ = self.orders.send(order);
    }

    pub fn scene_changed(&mut self, scene: Scene, time: f32) {
        self.wanted = None;
        self.order(Order::Scene(Box::new(scene), time));
    }

    /// Starts a new picture, which is saved once it has all of its samples.
    pub fn start_still(&mut self) {
        self.is_still = true;
        self.wanted = None;
    }

    /// Goes back to what the viewport shows.
    pub fn end_still(&mut self) {
        self.is_still = false;
        self.wanted = None;
    }

    /// Says what to draw, and puts the last picture that is done into `output`. `scene` is the one
    /// that this has a copy of.
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        scene: &mut Scene,
        marks: &Marks,
        output: &wgpu::TextureView,
        frame: &Frame,
        paths: PathSettings,
    ) {
        let texture = output.texture();
        let size = UVec2::new(texture.width(), texture.height());
        let wanted = Wanted {
            frame: *frame,
            paths,
            size,
            is_still: self.is_still,
            number: self.number,
        };
        if self.wanted != Some(wanted) {
            let places = scene.places();
            if !places.is_empty() {
                self.order(Order::Places(places));
            }
            if self.marks.follow(marks) {
                self.order(Order::Marks(self.marks.clone()));
            }
            // While the scene plays, the last picture is as good as one can be.
            let only_plays = self.wanted.is_some_and(|known| {
                let frame = Frame {
                    time: known.frame.time,
                    ..wanted.frame
                };
                known == Wanted { frame, ..wanted } && !self.is_still
            });
            if !only_plays {
                self.number = self.number.wrapping_add(1);
            }
            let wanted = Wanted {
                number: self.number,
                ..wanted
            };
            self.wanted = Some(wanted);
            self.order(Order::Draw(wanted));
        }
        let picture = with(&self.shared, |results| {
            self.has_failed = results.has_failed;
            results.picture.take()
        });
        // One of another size doesn't fit, and only its own picture may be saved.
        let Some(picture) = picture.filter(|picture| {
            picture.size == size && (!self.is_still || picture.state.number == self.number)
        }) else {
            return;
        };
        self.shown = picture.state;
        gpu.queue.write_texture(
            texture.as_image_copy(),
            &picture.pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(picture.bytes_per_row),
                rows_per_image: None,
            },
            texture.size(),
        );
    }

    /// The samples in the picture, and how many it will get.
    pub fn samples(&self) -> (u32, u32) {
        match self.wanted {
            // What is shown is of something else.
            Some(wanted) if self.shown.number != self.number => (0, wanted.paths.samples),
            None => (0, 1),
            _ => self.shown.samples,
        }
    }

    /// True if a picture has all of its samples, but they are still being denoised.
    pub fn is_cleaning(&self) -> bool {
        self.shown.is_cleaning
    }

    pub fn take_problem(&mut self) -> Option<String> {
        with(&self.shared, |results| results.problem.take())
    }
}

/// Says that the thread has ended.
struct End(Shared);

impl Drop for End {
    fn drop(&mut self) {
        with(&self.0, |results| {
            results.has_failed = true;
            if thread::panicking() {
                let text = "The processor could not go on with the picture.";
                results.problem = Some(text.into());
            }
        });
    }
}

fn work(
    scene: Scene,
    format: wgpu::TextureFormat,
    orders: &Receiver<Order>,
    shared: &Shared,
) -> Result<(), Box<dyn Error>> {
    let gpu = Gpu::of_processor()
        .map_err(|error| format!("The processor can't follow paths of light: {error}"))?;
    let mut worker = Worker {
        renderer: Renderer::new(&gpu, scene, format, UVec2::ONE),
        gpu,
        format,
        live: None,
        canvas: None,
        wanted: None,
        refused: None,
        problem: None,
    };
    let mut said = State::default();
    let mut shown = None;
    let mut last = Instant::now();
    let mut waits = true;
    loop {
        let mut next = match waits {
            true => match orders.recv() {
                Ok(order) => Some(order),
                Err(_) => return Ok(()),
            },
            false => None,
        };
        // Only the last picture that is wanted matters.
        loop {
            if let Some(order) = next.take() {
                worker.follow(order);
            }
            match orders.try_recv() {
                Ok(order) => next = Some(order),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
        let state = worker.draw()?;
        let problem = worker.live.as_mut().and_then(|live| live.problem.take());
        if let Some(problem) = worker.problem.take().or(problem) {
            with(shared, |results| results.problem = Some(problem));
        }
        let Some(state) = state else {
            waits = true;
            continue;
        };
        let (samples, enough) = state.samples;
        let is_done = samples >= enough && !state.is_cleaning;
        let is_new = shown != worker.wanted || is_done && said != state;
        if is_new || last.elapsed() > SHOWS_EVERY {
            let picture = worker.read(state)?;
            with(shared, |results| results.picture = Some(picture));
            said = state;
            shown = worker.wanted;
            last = Instant::now();
        }
        waits = is_done;
        if samples >= enough && !is_done {
            thread::sleep(LOOKS_EVERY);
        }
    }
}

struct Worker {
    gpu: Gpu,
    renderer: Renderer,
    format: wgpu::TextureFormat,
    live: Option<Live>,
    canvas: Option<wgpu::TextureView>,
    wanted: Option<Wanted>,
    /// A size that was too large, which is said only once.
    refused: Option<UVec2>,
    problem: Option<String>,
}

impl Worker {
    fn follow(&mut self, order: Order) {
        match order {
            Order::Draw(wanted) => {
                let was_still = self.wanted.is_some_and(|known| known.is_still);
                if let Some(live) = &mut self.live {
                    match (was_still, wanted.is_still) {
                        (false, true) => live.start_still(),
                        (true, false) => live.end_still(),
                        _ => {}
                    }
                }
                self.wanted = Some(wanted);
            }
            Order::Places(places) => self.renderer.scene.place_like(places),
            Order::Marks(marks) => self.renderer.marks = marks,
            Order::Scene(scene, time) => match self.renderer.edit(*scene, time) {
                Ok(edit) => {
                    if let Some(live) = &mut self.live {
                        live.scene_changed(&self.gpu, &self.renderer, edit);
                    }
                }
                Err(scene) => {
                    let size = self.wanted.map_or(UVec2::ONE, |wanted| wanted.size);
                    self.live = None;
                    let marks = std::mem::take(&mut self.renderer.marks);
                    self.renderer = Renderer::new(&self.gpu, *scene, self.format, size);
                    self.renderer.marks = marks;
                }
            },
        }
    }

    /// Does the next part of the picture, if one is wanted.
    fn draw(&mut self) -> Result<Option<State>, Box<dyn Error>> {
        let Some(wanted) = self.wanted else {
            return Ok(None);
        };
        let size =
            |view: &wgpu::TextureView| UVec2::new(view.texture().width(), view.texture().height());
        let gpu = &self.gpu;
        let UVec2 { x, y } = wanted.size;
        if u64::from(x) * u64::from(y) * 16 > gpu.largest_buffer()
            || wanted.size.max_element() > gpu.device.limits().max_texture_dimension_2d
        {
            let reason = "is too large for the processor. Choose a smaller size, or GPU Compute";
            let problem = format!("A picture of {x} x {y} pixels {reason}.");
            if wanted.is_still {
                return Err(problem.into());
            }
            // The viewport can get smaller again.
            self.wanted = None;
            if self.refused.replace(wanted.size) != Some(wanted.size) {
                self.problem = Some(problem);
            }
            return Ok(None);
        }
        self.refused = None;
        let canvas = (self.canvas.take())
            .filter(|canvas| size(canvas) == wanted.size)
            .unwrap_or_else(|| {
                self.renderer.resize(wanted.size);
                let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC;
                let size = wanted.size.into();
                gfx::texture(&gpu.device, "canvas", size, self.format, usage)
            });
        let live = match &mut self.live {
            Some(live) => live,
            None => {
                let mut live = Live::new(gpu, &self.renderer)?;
                live.patience = reference::PATIENCE;
                if wanted.is_still {
                    live.start_still();
                }
                self.live.insert(live)
            }
        };
        let Wanted { frame, paths, .. } = &wanted;
        live.draw(gpu, &mut self.renderer, &canvas, frame, *paths);
        // Nothing else slows this down.
        gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        self.canvas = Some(canvas);
        Ok(Some(State {
            number: wanted.number,
            samples: live.samples(),
            is_cleaning: live.is_cleaning(),
        }))
    }

    fn read(&self, state: State) -> Result<Finished, Box<dyn Error>> {
        let canvas = self.canvas.as_ref().ok_or("nothing was drawn")?;
        let texture = canvas.texture();
        let size = UVec2::new(texture.width(), texture.height());
        let (bytes_per_row, pixels) = Picture::read_rows(&self.gpu, texture, UVec2::ZERO, size)?;
        Ok(Finished {
            bytes_per_row,
            pixels,
            size,
            state,
        })
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::{
        animation::Moves,
        document::{Document, Library, Object, Shape},
        material_graph::{Blend, Graph, Shading},
        materials::Source,
        picture::{self, Canvas},
        processor, scenes,
        settings::Settings,
    };

    const SIZE: UVec2 = UVec2::new(96, 54);
    const SAMPLES: u32 = 8;

    fn paths() -> PathSettings {
        PathSettings {
            samples: SAMPLES,
            denoise: false,
            denoise_static: false,
            ..PathSettings::default()
        }
    }

    fn gpu() -> Gpu {
        pollster::block_on(Gpu::new(Gpu::instance(), None, true))
    }

    /// Asks for a picture until it is done.
    fn wait(
        gpu: &Gpu,
        processor: &mut ProcessorTracer,
        scene: &mut Scene,
        frame: &Frame,
        canvas: &wgpu::TextureView,
    ) {
        for _ in 0..12_000 {
            processor.draw(gpu, scene, &Marks::default(), canvas, frame, paths());
            assert_eq!(processor.take_problem(), None);
            if processor.samples().0 == SAMPLES {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("the picture was never finished");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn the_processor_draws_what_the_graphics_card_draws() {
        let gpu = gpu();
        if !processor::is_there() {
            let needed = std::env::var_os("NEEDS_CPU_RENDERER");
            assert!(needed.is_none(), "the processor can't be used");
            return;
        }
        let mut scene = scenes::by_name("indoor").unwrap();
        let mut frame = Frame {
            camera: (scene.path)(0.0),
            time: 0.0,
            settings: Settings::default().path_traced(),
            grid: false,
        };
        let mut renderer = Renderer::new(&gpu, scene.clone(), picture::FORMAT, SIZE);
        // Without it, there is at least a picture, and another one after each change.
        let mut live = Live::is_possible(&gpu).then(|| Live::new(&gpu, &renderer).unwrap());
        let mut processor = ProcessorTracer::new(scene.clone(), picture::FORMAT);
        let [expected, shown] = [(); 2].map(|()| Canvas::new(&gpu, SIZE));
        let mut last = None;
        for change in ["none", "camera", "scene", "still"] {
            match change {
                "camera" => frame.camera.position += Vec3::new(0.3, 0.1, 0.0),
                "scene" => {
                    scene.lights.clear();
                    let edit = renderer.edit(scene.clone(), 0.0).ok().unwrap();
                    if let Some(live) = &mut live {
                        live.scene_changed(&gpu, &renderer, edit);
                    }
                    processor.scene_changed(scene.clone(), 0.0);
                }
                "still" => {
                    if let Some(live) = &mut live {
                        live.start_still();
                    }
                    processor.start_still();
                    assert_eq!(processor.samples().0, 0, "it took the last picture");
                }
                _ => {}
            }
            wait(&gpu, &mut processor, &mut scene, &frame, &shown.view);
            while let Some(live) = &mut live {
                live.draw(&gpu, &mut renderer, &expected.view, &frame, paths());
                (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
                if live.samples().0 == SAMPLES {
                    break;
                }
            }
            let [expected, shown] = [&expected, &shown].map(|canvas| canvas.read(&gpu).unwrap());
            if live.is_some() {
                let difference = expected.difference(&shown);
                println!("{change}: {difference:.2}");
                assert!(difference < 3.0, "{change}: {difference}");
            }
            assert!(change == "scene" || shown.brightness() > 5.0, "{change}");
            assert!(
                change == "still" || last.as_ref() != Some(&shown),
                "{change}"
            );
            last = Some(shown);
        }
        drop(processor.end());
    }

    /// The more a shader can do, the longer the processor takes to get it ready, and Windows gives up
    /// on what takes too long.
    fn draws(shadings: &[Shading], with_glass: bool) {
        if !processor::is_there() {
            return;
        }
        let gpu = gpu();
        let mut document = Document::default();
        for (index, shading) in shadings.iter().enumerate() {
            let mut graph = Graph::default();
            graph.shade(*shading);
            let source = Source::Nodes { graph, draft: None };
            let mut ball = Object::new(Shape::Sphere);
            ball.position = Vec3::new(index as f32 - 3.0, 2.0, 0.0);
            ball.material = Some(document.add_material(shading.name(), source));
            document.objects.push(ball);
        }
        if with_glass {
            let graph = Graph {
                blend: Blend::Translucent,
                ..Graph::default()
            };
            let source = Source::Nodes { graph, draft: None };
            let mut pane = Object::new(Shape::Cube);
            pane.scale = Vec3::new(8.0, 4.0, 0.1);
            pane.position = Vec3::new(0.0, 2.0, 1.0);
            pane.material = Some(document.add_material("Glass", source));
            document.objects.push(pane);
        }
        let mut scene = Library::new().scene(&document, Moves::Game);
        assert_eq!(scene.graphs.see_through, with_glass);
        let frame = Frame {
            camera: (scene.path)(0.0),
            time: 0.0,
            settings: Settings::default().path_traced(),
            grid: false,
        };
        let mut processor = ProcessorTracer::new(scene.clone(), picture::FORMAT);
        let canvas = Canvas::new(&gpu, SIZE);
        wait(&gpu, &mut processor, &mut scene, &frame, &canvas.view);
        let brightness = canvas.read(&gpu).unwrap().brightness();
        assert!(brightness > 5.0, "{brightness}");
        drop(processor.end());
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn the_processor_draws_every_shading_model() {
        draws(&Shading::ALL, false);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn the_processor_draws_glass() {
        draws(&[Shading::DefaultLit], true);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn the_processor_draws_glass_and_varnish() {
        draws(&[Shading::DefaultLit, Shading::ClearCoat], true);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn the_processor_draws_glass_and_wax() {
        draws(&[Shading::DefaultLit, Shading::Subsurface], true);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_picture_that_is_too_large_says_so() {
        let gpu = gpu();
        if !processor::is_there() {
            return;
        }
        let mut scene = scenes::by_name("indoor").unwrap();
        let frame = Frame {
            camera: (scene.path)(0.0),
            time: 0.0,
            settings: Settings::default().path_traced(),
            grid: false,
        };
        for saves in [false, true] {
            let mut processor = ProcessorTracer::new(scene.clone(), picture::FORMAT);
            let view = Canvas::new(&gpu, SIZE).view;
            processor.draw(&gpu, &mut scene, &Marks::default(), &view, &frame, paths());
            processor.order(Order::Draw(Wanted {
                size: UVec2::splat(40_000),
                is_still: saves,
                ..processor.wanted.unwrap()
            }));
            let started = Instant::now();
            loop {
                processor.draw(&gpu, &mut scene, &Marks::default(), &view, &frame, paths());
                // A thread that ends says why first.
                let is_over = processor.has_failed || !saves;
                if is_over && let Some(problem) = processor.take_problem() {
                    assert!(problem.contains("too large"), "{problem}");
                    // The viewport can get smaller again, but a picture to save has failed.
                    assert_eq!(processor.has_failed, saves);
                    break;
                }
                assert!(started.elapsed().as_secs() < 60, "it never said so");
                thread::sleep(Duration::from_millis(10));
            }
            if !saves {
                // It goes on with a size that fits.
                processor.wanted = None;
                while processor.samples().0 == 0 {
                    processor.draw(&gpu, &mut scene, &Marks::default(), &view, &frame, paths());
                    assert!(started.elapsed().as_secs() < 90, "it did not go on");
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }
}
