//! Draws by following light through the scene: the pictures that techniques are compared with,
//! and the editor's viewport while it is path tracing.
//!
//! This uses ray queries. On a Mac without ray tracing hardware they run in software, which is
//! slow but gives the same picture.

use std::{error::Error, ops::Range, task::Poll};

use bytemuck::{Pod, Zeroable};
use glam::UVec2;
use wgpu::BufferUsages as Usage;

use crate::{
    denoiser::{self, Denoiser, Work},
    gfx::{self, view},
    gpu::Gpu,
    materials::Graphs,
    particles::{Moment, Traced},
    path_methods::{self, Memory, Recalled},
    path_settings::{Guides, Method, PathSettings, PathUniform},
    profiler::Reading,
    rays::{Detail, World},
    renderer::{Frame, FrameUniform, Renderer},
    scene_data::Edit,
    settings::Settings,
    still_denoiser::{self, StillDenoiser},
};

/// The part of the picture to draw. Must match `Part` in path_trace.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Part {
    first_row: u32,
    /// Follows one path for each block of this many pixels on a side.
    block: u32,
    half: u32,
    previous_block: u32,
    paths: PathUniform,
    recalled: Recalled,
}

impl Part {
    fn everything(paths: PathSettings) -> Self {
        Self {
            first_row: 0,
            block: 1,
            half: 0,
            previous_block: 0,
            paths: paths.uniform(),
            recalled: Recalled::zeroed(),
        }
    }

    fn recall(&mut self, memory: &Memory, sample: u32, moves: bool, denoise: bool) {
        self.half = memory.half;
        self.previous_block = memory.previous_block();
        self.recalled = memory.recall(sample, moves, denoise);
    }
}

/// Makes one path traced picture at a time, with as many samples as it is told.
pub struct Reference {
    pipeline: wgpu::ComputePipeline,
    /// The code of the materials that `pipeline` knows.
    graphs: String,
    part: wgpu::Buffer,
    /// The light of every pixel, from all samples so far.
    total: wgpu::Buffer,
    /// How much the samples of every pixel differ, to tell which ones are clean.
    spread: wgpu::TextureView,
    /// The same for the denoiser. Only a single pixel if there is none.
    for_denoiser: denoiser::Samples,
    bindings: wgpu::BindGroup,
    /// The texture in `bindings`. The renderer makes a new one for another size.
    hdr: wgpu::TextureView,
    /// The same, for objects that start or stop to glow.
    glow: wgpu::TextureView,
    /// The images in `bindings`. They are loaded when a picture is drawn.
    images: wgpu::TextureView,
    world: World,
    /// Only if the scene has any.
    particles: Option<Traced>,
    paths: PathSettings,
    memory: Memory,
}

impl Reference {
    pub fn new(gpu: &Gpu, renderer: &Renderer) -> Result<Self, Box<dyn Error>> {
        let device = &gpu.device;
        if !World::is_possible(device) {
            return Err(
                "path tracing needs a graphics card with ray queries, or --device cpu".into(),
            );
        }
        let world = World::new(
            device,
            &gpu.queue,
            &renderer.scene,
            renderer.data(),
            Detail::Everything,
            false,
        );
        let paths = PathSettings::default();
        let memory = Memory::new(device, paths.method, renderer.size());
        let particles = traced_particles(gpu, renderer);
        let has_particles = particles.is_some();
        let pipeline = create_pipeline(device, &renderer.scene.graphs, paths.method, has_particles);
        let part = Usage::UNIFORM | Usage::COPY_DST;
        // The pictures to compare with always use these. Others change them.
        let usual = Part::everything(paths);
        let part = gfx::buffer(device, "part", &[usual], part);
        let total = create_total(gpu, renderer, false);
        let spread = create_spread(device, renderer);
        let for_denoiser = denoiser::create_samples(device, (1, 1));
        Ok(Self {
            bindings: bind(
                device,
                renderer,
                &pipeline,
                &world,
                particles.as_ref(),
                &part,
                &total,
                &spread,
                &for_denoiser,
                &memory,
            ),
            total,
            spread,
            for_denoiser,
            hdr: renderer.hdr().clone(),
            glow: renderer.glow().clone(),
            images: renderer.data().colors.clone(),
            pipeline,
            graphs: renderer.scene.graphs.path_code(),
            part,
            world,
            particles,
            paths,
            memory,
        })
    }

    /// Call when the renderer has new textures or buffers.
    fn bind(&mut self, gpu: &Gpu, renderer: &Renderer) {
        let device = &gpu.device;
        let graphs = &renderer.scene.graphs;
        let code = graphs.path_code();
        let has_particles = !renderer.scene.emitters.is_empty();
        if self.graphs != code || self.particles.is_some() != has_particles {
            self.graphs = code;
            if self.particles.is_some() != has_particles {
                self.particles = traced_particles(gpu, renderer);
            }
            self.pipeline = create_pipeline(device, graphs, self.memory.method(), has_particles);
        }
        self.images = renderer.data().colors.clone();
        self.bindings = bind(
            device,
            renderer,
            &self.pipeline,
            &self.world,
            self.particles.as_ref(),
            &self.part,
            &self.total,
            &self.spread,
            &self.for_denoiser,
            &self.memory,
        );
    }

    /// Changes how `draw` makes pictures.
    pub fn set(&mut self, gpu: &Gpu, renderer: &Renderer, paths: PathSettings) {
        self.paths = paths;
        if paths.method != self.memory.method() {
            self.memory = Memory::new(&gpu.device, paths.method, renderer.size());
            self.pipeline = create_pipeline(
                &gpu.device,
                &renderer.scene.graphs,
                paths.method,
                self.particles.is_some(),
            );
            self.bind(gpu, renderer);
        }
    }

    /// Finds where all particles are. Call it once `world` is at the same time.
    fn place_particles(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Frame,
    ) {
        let Some(particles) = &mut self.particles else {
            return;
        };
        let known = (renderer.frame_buffer(), renderer.data());
        let moment = Moment {
            time: frame.time,
            wind: (renderer.scene.sky)(frame.time).weather.wind(),
            camera: frame.camera.position,
            toward: frame.camera.forward(),
        };
        let (device, queue) = (&gpu.device, &gpu.queue);
        let scene = &renderer.scene;
        if particles.follow(device, queue, encoder, known, &self.world, scene, moment) {
            self.bind(gpu, renderer);
        }
    }

    /// Draws a frame to `output`, following `samples` paths of light for each pixel.
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        renderer: &mut Renderer,
        output: &wgpu::TextureView,
        frame: &Frame,
        samples: u32,
    ) -> Result<(), Box<dyn Error>> {
        renderer.load_images(frame.settings.path_traced());
        if self.images != renderer.data().colors {
            self.bind(gpu, renderer);
        }
        let mut uniform = renderer.prepare(frame);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        self.world.bend(renderer.data());
        self.world.place(
            &mut encoder,
            &renderer.scene,
            renderer.data(),
            frame.time,
            false,
        );
        renderer.write_frame(&uniform);
        self.place_particles(gpu, renderer, &mut encoder, frame);
        gpu.queue.submit([encoder.finish()]);

        self.memory.forget();
        // One submission for each sample, so that no command runs long enough to be stopped.
        for sample in 0..samples {
            uniform.sample = sample;
            renderer.write_frame(&uniform);
            let mut part = Part::everything(self.paths);
            part.recall(&self.memory, sample, false, false);
            gpu.queue
                .write_buffer(&self.part, 0, bytemuck::bytes_of(&part));
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            self.memory.prepare(&mut encoder);
            gfx::compute(
                &mut encoder,
                &mut None,
                "path trace",
                &self.pipeline,
                &self.bindings,
                renderer.size().into(),
            );
            gpu.queue.submit([encoder.finish()]);
            self.memory.finish(1, uniform.screen());
            gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        }
        show(gpu, renderer, output);
        Ok(())
    }
}

/// Shows the light that the renderer has, as it is.
fn show(gpu: &Gpu, renderer: &Renderer, output: &wgpu::TextureView) {
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    renderer.tonemap(&mut encoder, output, &mut None);
    gpu.queue.submit([encoder.finish()]);
}

fn traced_particles(gpu: &Gpu, renderer: &Renderer) -> Option<Traced> {
    let is_needed = !renderer.scene.emitters.is_empty();
    is_needed.then(|| Traced::new(&gpu.device, &gpu.queue))
}

fn create_pipeline(
    device: &wgpu::Device,
    graphs: &Graphs,
    method: Method,
    has_particles: bool,
) -> wgpu::ComputePipeline {
    let source = include_str!("shaders/path_trace.wgsl");
    let source = match graphs.soft {
        true => &format!("//#use tracks\n{source}"),
        false => source,
    };
    let module = gfx::shader_with(
        device,
        "path trace",
        &(graphs.path_code() + path_methods::code(method) + Traced::code(has_particles)),
        source,
    );
    gfx::compute_pipeline(device, "path trace", &module, "main")
}

/// With `guides`, there is also room for the color and the normal of every pixel, if so much fits.
fn create_total(gpu: &Gpu, renderer: &Renderer, guides: bool) -> wgpu::Buffer {
    let light = u64::from(renderer.size().element_product()) * 16;
    let size = if guides && light * 3 <= gpu.largest_buffer() {
        light * 3
    } else {
        light
    };
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("total light"),
        size,
        usage: Usage::STORAGE,
        mapped_at_creation: false,
    })
}

fn create_spread(device: &wgpu::Device, renderer: &Renderer) -> wgpu::TextureView {
    gfx::texture(
        device,
        "spread of samples",
        renderer.size().into(),
        wgpu::TextureFormat::R32Float,
        wgpu::TextureUsages::STORAGE_BINDING,
    )
}

#[expect(clippy::too_many_arguments, reason = "one for each thing to bind")]
fn bind(
    device: &wgpu::Device,
    renderer: &Renderer,
    pipeline: &wgpu::ComputePipeline,
    world: &World,
    particles: Option<&Traced>,
    part: &wgpu::Buffer,
    total: &wgpu::Buffer,
    spread: &wgpu::TextureView,
    [matte, glossy, _]: &denoiser::Samples,
    memory: &Memory,
) -> wgpu::BindGroup {
    let data = renderer.data();
    let mut bindings = vec![
        (0, renderer.frame_buffer().as_entire_binding()),
        (1, world.tlas.as_binding()),
        (2, data.objects.as_entire_binding()),
        (3, data.materials.as_entire_binding()),
        (4, world.meshes.as_entire_binding()),
        (5, data.vertices.as_entire_binding()),
        (6, data.indices.as_entire_binding()),
        (7, data.lights.as_entire_binding()),
        (20, view(&renderer.panorama().view)),
        (
            21,
            wgpu::BindingResource::Sampler(&renderer.panorama().sampler),
        ),
        (8, total.as_entire_binding()),
        (9, view(renderer.hdr())),
        (10, part.as_entire_binding()),
        (23, data.uvs.as_entire_binding()),
        (24, view(&data.colors)),
        (25, view(&data.values)),
        (26, wgpu::BindingResource::Sampler(&data.image_sampler)),
        (27, data.parameters.as_entire_binding()),
        (15, view(matte)),
        (16, view(glossy)),
        (22, view(spread)),
    ];
    if data.tracks.is_made() {
        bindings.push((40, data.tracks.buffer.as_entire_binding()));
    }
    if let Some(buffer) = &memory.buffer {
        bindings.push((28, buffer.as_entire_binding()));
    }
    bindings.extend(particles.into_iter().flat_map(Traced::bindings));
    gfx::bind(device, &pipeline.get_bind_group_layout(0), &bindings)
}

/// The graphics card's time for one frame of a live picture, in milliseconds.
const BUDGET: f32 = 20.0;
/// The same while something moves and there is a denoiser, which needs time too.
const MOVING_BUDGET: f32 = 12.0;
/// The same while a picture is made to be saved, which should not take longer than needed.
const STILL_BUDGET: f32 = 45.0;
/// How many times as long everything may take on the processor. More frames would be too coarse.
pub const PATIENCE: f32 = 4.0;
/// How long a path is expected to take before any have been timed. Rather too long.
const FIRST_COST: f32 = 0.0005;
/// The parts of the picture, from top to bottom, whose speed is known separately.
const STRIPS: usize = 32;
/// The largest block of pixels that one path stands for in a preview.
const LARGEST_BLOCK: u32 = 16;
/// For how many frames the denoiser gets blocks from the whole picture once nothing moves, before
/// real samples start. They would only change a part of the picture in each frame.
const SETTLING: u32 = 12;
/// How many samples the light from blocks counts for, with the first real one.
const PREVIEW_WORTH: u32 = 6;
/// The most frames that the denoiser keeps light for after an edit, and while nothing moves.
const AFTER_EDIT: f32 = 3.0;
const STANDING: f32 = 4096.0;
/// How many times as many it keeps while only the camera moves as while the scene does.
const ONLY_CAMERA: f32 = 6.0;
/// The exact picture has replaced the denoised one after this many samples, or after all of them.
const EXACT: u32 = 512;

/// A picture for the editor, which gets better for as long as nothing changes.
///
/// Every frame does a small part of the work, so that the interface stays quick. A change is
/// shown at once, in blocks of pixels. The blocks get smaller, and then samples are added up.
/// With the denoiser, the blocks stay as they are for a few frames before the samples start.
pub struct Live {
    reference: Reference,
    timer: Timer,
    /// How many milliseconds a path takes in each strip of the picture, from top to bottom.
    /// The sky can be ten times as fast as a city below it.
    costs: [f32; STRIPS],
    /// The costs from before clean pixels were left out, which made them look much cheaper.
    full_costs: Option<[f32; STRIPS]>,
    /// The strips that are being timed, and how long they were expected to take.
    timed: (Range<usize>, f32),
    /// What the picture shows. `None` if the scene itself changed.
    shown: Option<(Frame, FrameUniform)>,
    /// How the picture is made.
    paths: PathSettings,
    /// Which lights there are in it.
    settings: Option<Settings>,
    /// Hides noise, if it is turned on.
    denoiser: Option<Denoiser>,
    /// The denoiser was there for all of the picture. It can't start in the middle.
    is_denoiser_ready: bool,
    /// Cleans the picture up now and then, if it is a static one and that is turned on.
    still: Option<StillDenoiser>,
    had_particles: bool,
    /// The samples also have what Open Image Denoise can know about the surfaces.
    has_guides: bool,
    /// What went wrong, for the person to know.
    pub problem: Option<String>,
    /// How many times the picture started again.
    pictures: u32,
    /// How many whole pictures the denoiser got, to follow other paths in each.
    previews: u32,
    /// How many of them since something changed.
    settled: u32,
    /// The size of their blocks.
    preview_block: u32,
    /// What to draw next.
    part: Part,
    samples: u32,
    /// How long one frame may take the graphics card, in milliseconds.
    budget: f32,
    /// How many times as long as usual a frame may take. More where nothing else waits for it.
    pub patience: f32,
}

impl Live {
    pub fn is_possible(gpu: &Gpu) -> bool {
        // Without timers there is no telling how much fits in a frame.
        let needed = wgpu::Features::EXPERIMENTAL_RAY_QUERY | wgpu::Features::TIMESTAMP_QUERY;
        gpu.device.features().contains(needed)
    }

    pub fn new(gpu: &Gpu, renderer: &Renderer) -> Result<Self, Box<dyn Error>> {
        Ok(Self {
            reference: Reference::new(gpu, renderer)?,
            timer: Timer::new(&gpu.device),
            costs: [FIRST_COST; STRIPS],
            full_costs: None,
            timed: (0..0, 0.0),
            shown: None,
            paths: PathSettings::default(),
            settings: None,
            denoiser: None,
            is_denoiser_ready: false,
            still: None,
            had_particles: false,
            has_guides: false,
            problem: None,
            previews: 0,
            pictures: 0,
            settled: 0,
            preview_block: 1,
            part: Part::everything(PathSettings::default()),
            samples: 0,
            budget: BUDGET,
            patience: 1.0,
        })
    }

    /// Call when the renderer has an edited version of the scene.
    pub fn scene_changed(&mut self, gpu: &Gpu, renderer: &Renderer, edit: Edit) {
        let (scene, data) = (&renderer.scene, renderer.data());
        (self.reference.world).edit(&gpu.device, &gpu.queue, scene, data, edit);
        if let Some(particles) = &mut self.reference.particles {
            particles.crowd.scene_changed();
        }
        if edit != Edit::Kept || self.reference.particles.is_some() == scene.emitters.is_empty() {
            self.reference.bind(gpu, renderer);
        }
        self.shown = None;
        self.reference.memory.forget();
    }

    /// Starts a new picture, which is saved once it has all of its samples.
    pub fn start_still(&mut self) {
        self.shown = None;
        self.budget = STILL_BUDGET;
    }

    /// Goes back to what the viewport shows.
    pub fn end_still(&mut self) {
        self.shown = None;
        self.budget = BUDGET;
    }

    /// The samples in the picture, and how many it will get.
    pub fn samples(&self) -> (u32, u32) {
        (self.samples, self.paths.samples)
    }

    /// True if a picture has all of its samples, but they are still being denoised.
    pub fn is_cleaning(&self) -> bool {
        let is_done = |still: &StillDenoiser| still.is_done(self.samples);
        self.samples >= self.paths.samples && !self.still.as_ref().is_none_or(is_done)
    }

    /// Does the next part of the picture, and shows it in `output`, which must still have what
    /// the last call left there.
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        renderer: &mut Renderer,
        output: &wgpu::TextureView,
        frame: &Frame,
        paths: PathSettings,
    ) {
        let could_remember = self.reference.memory.fits();
        // More samples go on from the ones that are there.
        if !paths.looks_like(self.paths) {
            self.shown = None;
            self.reference.memory.forget();
            self.reference.set(gpu, renderer, paths);
        }
        self.paths = paths;
        let mut settings = frame.settings.path_traced();
        // The denoiser looks at what the renderer draws. This makes that faster, and changes
        // nothing for the paths.
        settings.switch("culling", true);
        settings.switch("lod", true);
        let frame = Frame {
            settings,
            grid: false,
            ..*frame
        };
        if self.settings.replace(frame.settings) != Some(frame.settings) {
            self.reference.memory.forget();
        }
        renderer.fit(frame.settings);
        if self.reference.images != renderer.data().colors {
            self.reference.bind(gpu, renderer);
            self.shown = None;
        }
        let known = &self.reference;
        // Objects that start or stop to glow change what the denoiser reads.
        let mut resized = known.hdr != *renderer.hdr() || known.glow != *renderer.glow();
        // Once they are there they stay, so that the picture only starts again the first time.
        if paths.denoise_static
            && paths.denoise_guides != Guides::None
            && !self.has_guides
            && still_denoiser::library().is_some()
        {
            self.has_guides = true;
            resized = true;
        }
        if resized {
            let known = &mut self.reference;
            known.hdr = renderer.hdr().clone();
            known.glow = renderer.glow().clone();
            known.total = create_total(gpu, renderer, self.has_guides);
            known.spread = create_spread(&gpu.device, renderer);
            known.memory = Memory::new(&gpu.device, paths.method, renderer.size());
        }
        // Nothing of them may be left in what the denoiser adds.
        let has_particles = self.reference.particles.is_some();
        resized |= std::mem::replace(&mut self.had_particles, has_particles) && !has_particles;
        if could_remember && !self.reference.memory.fits() {
            let text =
                "The picture is too large to share light in it. It is made as with Brute Force.";
            self.problem = Some(text.into());
        }
        if resized || paths.denoise != self.denoiser.is_some() {
            if resized || !self.keeps_samples(paths) {
                self.shown = None;
            } else if let Some(denoiser) = &self.denoiser {
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                denoiser.show_exact(&gpu.queue, &mut encoder, renderer);
                renderer.tonemap(&mut encoder, output, &mut None);
                gpu.queue.submit([encoder.finish()]);
            }
            self.create_denoiser(gpu, renderer, paths.denoise);
        }
        // The exact picture may need more samples than when the denoiser was turned on.
        if self.denoiser.is_some()
            && !self.is_denoiser_ready
            && exact_share(self.samples, paths.samples) < 1.0
        {
            self.shown = None;
        }
        self.learn_costs(gpu);
        self.update_still(gpu, renderer, output, paths);
        // Work must not pile up, and `output` still has a whole picture, unless it is new.
        if self.timer.is_busy() && !resized {
            return;
        }

        let size = renderer.size();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        // Time alone changes nothing if nothing moves, so the samples stay right.
        let history = paths.denoise_history as f32;
        let mut longest = AFTER_EDIT.min(history);
        // Or lamps, or the sun.
        let mut objects_move = false;
        let frame = match self.shown {
            Some((known, _))
                if (renderer.data()).is_same_at(&renderer.scene, known.time, frame.time)
                    && (known.time == frame.time || renderer.scene.emitters.is_empty()) =>
            {
                longest = history * ONLY_CAMERA;
                Frame {
                    time: known.time,
                    ..frame
                }
            }
            Some(_) => {
                longest = history;
                objects_move = true;
                frame
            }
            None => frame,
        };
        let known = self.shown.filter(|(known, _)| *known == frame);
        let moved = known.is_none();
        if let Some(still) = &mut self.still {
            if moved {
                still.restart();
            } else if (self.part.first_row == 0 || self.samples >= paths.samples)
                && self.part.block == 1
                && still.is_due(self.samples, paths.denoise_start, paths.samples)
            {
                still.send(gpu, renderer, &self.reference.total, self.samples);
            }
        }
        let (uniform, rows) = match known {
            Some(_) if self.samples >= paths.samples => return,
            Some((_, uniform)) => {
                longest = STANDING;
                let rows = match self.is_settling() {
                    true => size.y,
                    false => self.rows_in_budget(size),
                };
                (uniform, rows)
            }
            None => {
                let uniform = renderer.prepare(&frame);
                self.reference.world.follow(
                    &mut encoder,
                    &renderer.scene,
                    renderer.data(),
                    frame.camera.position,
                    frame.time,
                    None,
                );
                renderer.write_frame(&uniform);
                (self.reference).place_particles(gpu, renderer, &mut encoder, &frame);
                if self.denoiser.is_some() {
                    renderer.draw_surfaces(&mut encoder);
                    if let Some(particles) = &mut self.reference.particles {
                        let veil = &self.reference.for_denoiser[2];
                        let world = &self.reference.world;
                        particles.draw_veil(gpu, &mut encoder, renderer, world, veil);
                    }
                    self.is_denoiser_ready = true;
                }
                self.shown = Some((frame, uniform));
                // A new picture needs all paths again, and must not take too long.
                if let Some(costs) = self.full_costs.take() {
                    self.costs = costs;
                }
                self.samples = 0;
                self.settled = 0;
                // All of it at once, or it would show two moments.
                self.part = Part {
                    block: self.first_block(size),
                    ..Part::everything(match self.denoiser {
                        // Previews have other numbers already, and the denoiser has to know them.
                        Some(_) => paths,
                        None => paths.reseeded(self.pictures),
                    })
                };
                self.pictures = self.pictures.wrapping_add(1);
                self.preview_block = self.part.block;
                (uniform, size.y)
            }
        };

        // The first picture after a change is a preview, even if it has a path for every pixel.
        // Its random numbers have to differ from the last one, and the real samples' must not.
        let preview = self.denoiser.is_some() && (moved || self.is_settling());
        let mut uniform = uniform;
        uniform.sample = match preview {
            true => (1 << 31) + self.previews,
            false => self.samples,
        };
        if paths.noise_threshold > 0.0 && !preview && self.samples >= paths.minimum_samples() {
            self.full_costs.get_or_insert(self.costs);
        }
        renderer.write_frame(&uniform);
        let memory = &mut self.reference.memory;
        let known_samples = if preview { 0 } else { self.samples };
        self.part
            .recall(memory, known_samples, objects_move, paths.denoise);
        memory.prepare(&mut encoder);
        if preview || self.part.first_row + rows >= size.y {
            memory.finish(self.part.block, uniform.screen());
        }
        let part = bytemuck::bytes_of(&self.part);
        gpu.queue.write_buffer(&self.reference.part, 0, part);
        let paths_in = UVec2::new(size.x, rows).map(|length| length.div_ceil(self.part.block));
        let time = self.expected_time(size, self.part.first_row..self.part.first_row + rows);
        let timed = !self.timer.is_busy();
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("path trace"),
                timestamp_writes: timed.then(|| self.timer.writes()),
            });
            pass.set_pipeline(&self.reference.pipeline);
            pass.set_bind_group(0, &self.reference.bindings, &[]);
            pass.dispatch_workgroups(paths_in.x.div_ceil(8), paths_in.y.div_ceil(8), 1);
        }
        if let Some(denoiser) = &mut self.denoiser
            && exact_share(self.samples, paths.samples) < 1.0
        {
            // The last rows of a sample complete it.
            let is_last = !preview && self.part.first_row + rows >= size.y;
            let exact = exact_share(self.samples + u32::from(is_last), paths.samples);
            // Light from blocks is worth no more than a few real samples.
            if !preview && self.preview_block > 1 {
                longest = (self.samples + PREVIEW_WORTH) as f32;
            }
            let work = Work {
                first_row: self.part.first_row,
                end_row: self.part.first_row + rows,
                block: self.part.block,
                seed: paths.seed_of(uniform.sample),
                moved: moved.into(),
                longest,
                exact,
                preview_block: self.preview_block,
                samples: self.samples,
                padding: [0; 3],
            };
            denoiser.draw(&gpu.queue, &mut encoder, renderer, work, &mut None);
        }
        // The denoised picture stays until there is a better one.
        if self
            .still
            .as_ref()
            .is_none_or(|still| still.shown().is_none())
        {
            renderer.tonemap(&mut encoder, output, &mut None);
        }
        if timed {
            self.timer.finish(&mut encoder);
        }
        gpu.queue.submit([encoder.finish()]);
        if timed {
            self.timer.start_reading();
            let last = strip(size, self.part.first_row + rows - 1);
            self.timed = (strip(size, self.part.first_row)..last + 1, time);
        }

        if preview {
            self.previews = (self.previews + 1) % (1 << 31);
            self.settled += 1;
            if !self.is_settling() {
                self.part.block = 1;
            }
            return;
        }
        self.part.first_row += rows;
        if self.part.first_row >= size.y {
            self.part.first_row = 0;
            if self.part.block == 1 {
                self.samples += 1;
            } else {
                self.part.block /= 2;
            }
        }
    }

    /// Shows what there is so far once more, after the screen got brighter or darker. Returns false if
    /// there is nothing yet.
    pub fn show_again(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        output: &wgpu::TextureView,
    ) -> bool {
        let Some((_, uniform)) = &mut self.shown else {
            return false;
        };
        renderer.follow_screen(uniform);
        renderer.write_frame(uniform);
        match self.still.as_ref().and_then(StillDenoiser::shown) {
            Some(picture) => {
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                renderer.tonemap_from(picture, &mut encoder, output, &mut None);
                gpu.queue.submit([encoder.finish()]);
            }
            None => show(gpu, renderer, output),
        }
        true
    }

    /// Corrects what paths are expected to cost, once the time of the last pass is known.
    fn learn_costs(&mut self, gpu: &Gpu) {
        if let Some(time) = self.timer.read(gpu) {
            let (rows, expected) = self.timed.clone();
            // Slow down at once, but don't trust one fast time.
            let change = (time / expected).max(0.7);
            for cost in &mut self.costs[rows] {
                *cost *= change;
            }
        }
    }

    /// Turns the denoiser for pictures that stand still on or off, and shows what it has done.
    fn update_still(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        output: &wgpu::TextureView,
        paths: PathSettings,
    ) {
        if !paths.denoise_static {
            let was_shown = self
                .still
                .take()
                .is_some_and(|still| still.shown().is_some());
            if was_shown && self.shown.is_some() {
                show(gpu, renderer, output);
            }
            return;
        }
        if self.still.is_none() && still_denoiser::library().is_some() {
            self.still = Some(StillDenoiser::new(gpu));
        }
        let Some(still) = &mut self.still else { return };
        still.follow(paths.clean_up());
        // Until there are enough samples, the picture shows what it is without.
        if self.samples < paths.denoise_start.min(paths.samples)
            && still.shown().is_some()
            && self.shown.is_some()
        {
            still.restart();
            show(gpu, renderer, output);
        }
        match still.receive(gpu, renderer) {
            Ok(false) => {}
            Ok(true) => {
                if let Some(picture) = still.shown() {
                    let mut encoder = gpu.device.create_command_encoder(&Default::default());
                    renderer.tonemap_from(picture, &mut encoder, output, &mut None);
                    gpu.queue.submit([encoder.finish()]);
                }
            }
            Err(error) => {
                self.problem = Some(format!("The picture can't be cleaned up: {error}"));
                show(gpu, renderer, output);
            }
        }
    }

    /// Or removes it. Also call this when the renderer has new textures.
    fn create_denoiser(&mut self, gpu: &Gpu, renderer: &Renderer, wanted: bool) {
        self.is_denoiser_ready = false;
        let known = &mut self.reference;
        let size = if wanted {
            renderer.size().into()
        } else {
            (1, 1)
        };
        known.for_denoiser = denoiser::create_samples(&gpu.device, size);
        known.bind(gpu, renderer);
        self.denoiser =
            wanted.then(|| Denoiser::new(&gpu.device, renderer, &known.for_denoiser, &known.total));
    }

    /// True if the picture can go on when the denoiser is turned on or off. To start in the middle,
    /// it would have to know the light from before.
    fn keeps_samples(&self, paths: PathSettings) -> bool {
        self.samples > 0 && (!paths.denoise || exact_share(self.samples, paths.samples) >= 1.0)
    }

    /// True while the denoiser still gets blocks, although nothing moves any more.
    fn is_settling(&self) -> bool {
        self.denoiser.is_some() && self.part.block > 1 && self.settled < SETTLING
    }

    /// The time to draw `rows` with the current blocks, in milliseconds.
    fn expected_time(&self, size: UVec2, rows: Range<u32>) -> f32 {
        let paths_in_row = size.x.div_ceil(self.part.block) as f32;
        rows.step_by(self.part.block as usize)
            .map(|row| self.costs[strip(size, row)] * paths_in_row)
            .sum()
    }

    /// How many of the next rows to draw in one frame.
    fn rows_in_budget(&self, size: UVec2) -> u32 {
        // The shader runs for groups of 8 x 8 paths.
        let group = self.part.block * 8;
        let mut end = self.part.first_row;
        let mut time = 0.0;
        loop {
            let next = (end + group).min(size.y);
            time += self.expected_time(size, end..next);
            // At least one group, or there would be no end to it.
            if end > self.part.first_row && time > self.budget * self.patience || end == size.y {
                return end - self.part.first_row;
            }
            end = next;
        }
    }

    /// The smallest blocks that let the whole picture be drawn in one frame.
    fn first_block(&self, size: UVec2) -> u32 {
        let average = self.costs.iter().sum::<f32>() / STRIPS as f32;
        let budget = match self.denoiser {
            Some(_) => MOVING_BUDGET,
            None => self.budget,
        };
        let paths = (budget * self.patience / average).max(1.0);
        let block = (size.as_vec2().element_product() / paths).sqrt().ceil();
        (block as u32).clamp(1, LARGEST_BLOCK)
    }
}

/// How much of the exact picture to show instead of the denoised one, from 0 to 1.
/// `all` is how many samples there will be.
fn exact_share(samples: u32, all: u32) -> f32 {
    let end = all.min(EXACT) as f32;
    let start = end / 4.0;
    ((samples as f32 - start) / (end - start)).clamp(0.0, 1.0)
}

/// The strip of `Live::costs` that a row of pixels is in.
fn strip(size: UVec2, row: u32) -> usize {
    row as usize * STRIPS / size.y as usize
}

/// Times one pass at a time, without waiting for it.
struct Timer {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    readback: wgpu::Buffer,
    /// The time of the last pass.
    running: Option<Reading>,
}

impl Timer {
    fn new(device: &wgpu::Device) -> Self {
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("path trace time"),
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("path trace time"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolved: buffer(Usage::QUERY_RESOLVE | Usage::COPY_SRC),
            readback: buffer(Usage::MAP_READ | Usage::COPY_DST),
            running: None,
        }
    }

    fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    fn writes(&self) -> wgpu::ComputePassTimestampWrites<'_> {
        wgpu::ComputePassTimestampWrites {
            query_set: &self.queries,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
        }
    }

    fn finish(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.resolve_query_set(&self.queries, 0..2, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.readback, 0, 16);
    }

    /// Call after submitting the pass.
    fn start_reading(&mut self) {
        self.running = Some(Reading::start(&self.readback));
    }

    /// The time of the last pass in milliseconds, once it is done.
    fn read(&mut self, gpu: &Gpu) -> Option<f32> {
        let Poll::Ready(ticks) = self.running.as_ref()?.ticks(gpu) else {
            return None;
        };
        self.running = None;
        let ticks = ticks?;
        // Some graphics cards now and then give times that make no sense.
        let ticks = ticks[1].checked_sub(ticks[0]).filter(|ticks| *ticks > 0)?;
        Some(ticks as f32 * gpu.queue.get_timestamp_period() / 1e6)
    }
}

#[cfg(test)]
mod tests {
    use glam::{Vec3, vec3};

    use super::*;
    use crate::{
        camera::Camera,
        environment::Environment,
        path_settings::Choice,
        picture::{self, Canvas, Picture},
        profiler::Profiler,
        scene::{Scene, Sky, SkyMap},
        scenes,
    };

    const SIZE: UVec2 = UVec2::new(320, 180);

    /// Without the denoiser for pictures that stand still, as the editor does it while playing.
    fn usual() -> PathSettings {
        PathSettings {
            denoise_static: false,
            ..PathSettings::default()
        }
    }

    /// As if the graphics card were as slow as it takes for blocks of this size.
    fn set_block(gpu: &Gpu, live: &mut Live, block: u32, budget: f32) {
        live.timer.read(gpu);
        let pixels = SIZE.element_product() as f32;
        live.costs = [budget * (block * block) as f32 * 0.99 / pixels; STRIPS];
    }

    /// Plays a scene for a while with one path for each `block`, and returns the last picture.
    fn play(gpu: &Gpu, scene: &str, block: u32, frames: Range<u32>, denoise: bool) -> Picture {
        play_with(gpu, scene, block, frames, denoise, Method::BruteForce)
    }

    fn play_with(
        gpu: &Gpu,
        scene: &str,
        block: u32,
        frames: Range<u32>,
        denoise: bool,
        method: Method,
    ) -> Picture {
        let scene = scenes::by_name(scene).unwrap();
        let mut renderer = Renderer::new(gpu, scene, picture::FORMAT, SIZE);
        let mut live = Live::new(gpu, &renderer).unwrap();
        let canvas = Canvas::new(gpu, SIZE);
        let paths = PathSettings {
            method,
            denoise,
            ..usual()
        };
        for number in frames {
            let frame = frame(&renderer, number);
            let budget = if denoise { MOVING_BUDGET } else { BUDGET };
            set_block(gpu, &mut live, block, budget);
            live.draw(gpu, &mut renderer, &canvas.view, &frame, paths);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        }
        canvas.read(gpu).unwrap()
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_finished_picture_follows_the_screen() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let scene = scenes::by_name("night").unwrap();
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
        let mut live = Live::new(&gpu, &renderer).unwrap();
        let canvas = Canvas::new(&gpu, SIZE);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        let format = wgpu::TextureFormat::Rgba16Float;
        let bright = gfx::texture(&gpu.device, "bright", SIZE.into(), format, usage);
        let paths = PathSettings {
            samples: 4,
            denoise: false,
            ..usual()
        };
        let frame = frame(&renderer, 0);
        assert!(!live.show_again(&gpu, &renderer, &canvas.view));
        while live.samples < paths.samples {
            live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
            let waits = wgpu::PollType::wait_indefinitely();
            gpu.device.poll(waits).unwrap();
        }
        let usual = canvas.read(&gpu).unwrap();
        for white in [1.0, 2.0, 6.0] {
            renderer.show_brighter(&canvas.view, Some(&bright), white);
            live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
            assert!(live.show_again(&gpu, &renderer, &canvas.view));
            let (row, bytes) =
                Picture::read_rows(&gpu, bright.texture(), glam::UVec2::ZERO, SIZE).unwrap();
            let rows = bytes.chunks(row as usize);
            let most = rows
                .flat_map(|row| row[..SIZE.x as usize * 8].as_chunks::<2>().0)
                .map(|bytes| half::f16::from_le_bytes(*bytes).to_f32())
                .fold(0.0, f32::max);
            println!("white {white}: up to {most}");
            assert!(
                most > white * 0.7 && most <= white * 1.01,
                "{most} for {white}"
            );
            let again = canvas.read(&gpu).unwrap();
            assert!(again.difference(&usual) < 0.01, "the usual picture changed");
        }
    }

    /// It only knows surfaces, so particles are drawn on what it made: see particle_veil.wgsl.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn the_denoiser_keeps_particles() {
        use crate::{
            animation::Moves,
            document::{Document, Library, Object, Shape},
        };
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let canvas = Canvas::new(&gpu, SIZE);
        let draw = |shapes: &[Shape], denoise: bool| {
            let mut document = Document::default();
            document.objects.remove(1);
            for (x, &shape) in [0.0, -1.5, 1.5].iter().zip(shapes) {
                let mut object = Object::new(shape);
                object.position = Vec3::new(*x, 0.3, 0.0);
                document.objects.push(object);
            }
            let scene = Library::new().scene(&document, Moves::Game);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            let mut live = Live::new(&gpu, &renderer).unwrap();
            let paths = PathSettings { denoise, ..usual() };
            let frame = Frame {
                camera: Camera::new(Vec3::new(0.0, 1.2, 4.5), Vec3::new(0.0, 0.8, 0.0)),
                ..frame(&renderer, 200)
            };
            let enough = if denoise { 0 } else { 64 };
            for picture in 0.. {
                let (block, budget) = if denoise {
                    (4, MOVING_BUDGET)
                } else {
                    (1, BUDGET)
                };
                set_block(&gpu, &mut live, block, budget);
                live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
                gpu.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .unwrap();
                if picture > 6 && live.samples().0 >= enough {
                    break;
                }
            }
            canvas.read(&gpu).unwrap()
        };
        let shapes = [Shape::Fire, Shape::Smoke, Shape::Sparks];
        let exact = draw(&shapes, false);
        let clean = draw(&shapes, true);
        let without = draw(&[], true);
        if let Ok(dir) = std::env::var("MAXIMUS_TEST_PICTURES") {
            let dir = std::path::Path::new(&dir);
            exact.save(&dir.join("particles-traced.png")).unwrap();
            clean.save(&dir.join("particles-denoised.png")).unwrap();
        }
        let (wrong, shown) = (clean.difference(&exact), without.difference(&exact));
        println!("{wrong} from the exact picture, and {shown} without them");
        assert!(wrong < 0.5 * shown, "{wrong} and {shown}");
    }

    /// Shows what the denoiser costs, with `--nocapture` and `--release`.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn the_denoiser_can_be_timed() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let frames = if gpu.is_software() { 2 } else { 120 };
        let Some(mut profiler) = Profiler::new(&gpu, frames).filter(|_| Live::is_possible(&gpu))
        else {
            return;
        };
        let size = UVec2::new(2560, 1440);
        let scene = scenes::by_name("indoor").unwrap();
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
        let mut live = Live::new(&gpu, &renderer).unwrap();
        live.create_denoiser(&gpu, &renderer, true);
        for number in 0..frames {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            renderer.prepare(&frame(&renderer, number));
            renderer.draw_surfaces(&mut encoder);
            profiler.start_frame();
            let work = Work {
                first_row: 0,
                end_row: size.y,
                block: 4,
                seed: number,
                moved: 1,
                longest: 8.0,
                exact: 0.0,
                preview_block: 4,
                samples: 0,
                padding: [0; 3],
            };
            let denoiser = live.denoiser.as_mut().unwrap();
            denoiser.draw(
                &gpu.queue,
                &mut encoder,
                &renderer,
                work,
                &mut Some(&mut profiler),
            );
            profiler.end_frame(&mut encoder);
            gpu.queue.submit([encoder.finish()]);
            (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
        }
        let times = profiler.read(&gpu).unwrap();
        let total = (times.iter().flatten())
            .map(|pass| pass.end - pass.start)
            .sum::<f64>();
        println!(
            "{:.2} ms for each frame at {size}",
            total / f64::from(frames)
        );
        assert!(total > 0.0);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn enough_samples_give_the_exact_picture() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        let size = UVec2::new(48, 27);
        for samples in [1, 20, EXACT] {
            let [exact, denoised, turned_off] = [0, samples, samples.div_ceil(2)].map(|denoised| {
                let scene = scenes::by_name("indoor").unwrap();
                let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
                let mut live = Live::new(&gpu, &renderer).unwrap();
                let canvas = Canvas::new(&gpu, size);
                let mut paths = PathSettings { samples, ..usual() };
                let frame = frame(&renderer, 0);
                for _ in 0..10_000 {
                    // Sometimes it is turned off half way, as in the settings.
                    paths.denoise = live.samples().0 < denoised;
                    live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
                    (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
                    if live.samples().0 == paths.samples {
                        return canvas.read(&gpu).unwrap();
                    }
                }
                panic!("the picture was never finished");
            });
            assert!(
                exact == denoised && exact == turned_off,
                "{samples} samples"
            );
        }
    }

    /// Shows how far off each picture is, with `--nocapture`.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_lower_noise_threshold_gives_a_cleaner_picture() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        let size = UVec2::new(96, 54);
        let draw = |samples, noise_threshold, seed| {
            let scene = scenes::by_name("indoor").unwrap();
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
            let mut live = Live::new(&gpu, &renderer).unwrap();
            let canvas = Canvas::new(&gpu, size);
            let paths = PathSettings {
                samples,
                noise_threshold,
                seed,
                denoise: false,
                ..usual()
            };
            let frame = frame(&renderer, 0);
            for _ in 0..100_000 {
                live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
                (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
                if live.samples().0 == samples {
                    return canvas.read(&gpu).unwrap();
                }
            }
            panic!("the picture was never finished");
        };
        // Other noise, so that it favours none of the pictures.
        let expected = draw(768, 0.0, 1);
        let [loose, strict, off] = [0.1, 0.02, 0.0].map(|threshold| {
            let picture = draw(192, threshold, 0);
            let error = picture.difference(&expected);
            println!("threshold {threshold}: {error:.2}");
            error
        });
        assert!(loose > strict && strict >= off, "{loose} {strict} {off}");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn surfaces_seen_from_behind_stay_with_the_denoiser() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        let [plain, denoised] = [false, true].map(|denoise| {
            let scene = scenes::by_name("demo").unwrap();
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            let mut live = Live::new(&gpu, &renderer).unwrap();
            let canvas = Canvas::new(&gpu, SIZE);
            let mut frame = frame(&renderer, 0);
            // Under the floor.
            frame.camera.position.y = -1.0;
            let paths = PathSettings {
                samples: 64,
                denoise,
                ..usual()
            };
            for _ in 0..10_000 {
                live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
                (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
                if live.samples().0 >= 8 {
                    return canvas.read(&gpu).unwrap();
                }
            }
            panic!("the picture was never finished");
        });
        let difference = plain.difference(&denoised);
        assert!(difference < 12.0, "{difference}");
    }

    /// Frame 59, with enough samples to compare with.
    fn expected(gpu: &Gpu, name: &str) -> Picture {
        let scene = scenes::by_name(name).unwrap();
        let mut renderer = Renderer::new(gpu, scene, picture::FORMAT, SIZE);
        let mut reference = Reference::new(gpu, &renderer).unwrap();
        let canvas = Canvas::new(gpu, SIZE);
        let mut last = frame(&renderer, 59);
        last.settings = last.settings.path_traced();
        reference
            .draw(gpu, &mut renderer, &canvas.view, &last, 64)
            .unwrap();
        canvas.read(gpu).unwrap()
    }

    /// When a game is paused, the picture should only get better.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn pausing_does_not_make_the_picture_jump() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        for name in ["indoor", "night"] {
            let (expected, block) = (expected(&gpu, name), 4);
            let scene = scenes::by_name(name).unwrap();
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            let mut live = Live::new(&gpu, &renderer).unwrap();
            let canvas = Canvas::new(&gpu, SIZE);
            let mut errors = Vec::new();
            let mut last: Option<Picture> = None;
            let mut jumps = Vec::new();
            for number in 45..125 {
                set_block(&gpu, &mut live, block, MOVING_BUDGET);
                let frame = frame(&renderer, number.min(59));
                live.draw(&gpu, &mut renderer, &canvas.view, &frame, usual());
                (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
                if number >= 59 {
                    let picture = canvas.read(&gpu).unwrap();
                    errors.push(picture.difference(&expected));
                    jumps.extend(last.map(|last| picture.difference(&last)));
                    last = Some(picture);
                }
            }
            println!("{name}\n{errors:.1?}\n{jumps:.1?}");
            let settled = errors[SETTLING as usize - 1];
            assert!(
                errors[SETTLING as usize..]
                    .iter()
                    .all(|error| *error < settled * 1.1)
            );
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_finished_picture_can_be_denoised_and_go_on() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        let scene = scenes::by_name("indoor").unwrap();
        let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
        let mut live = Live::new(&gpu, &renderer).unwrap();
        let canvas = Canvas::new(&gpu, SIZE);
        let frame = frame(&renderer, 59);
        let mut draw = |samples, denoise, until| {
            let paths = PathSettings {
                samples,
                denoise,
                ..usual()
            };
            for _ in 0..10_000 {
                live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
                (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
                if live.samples().0 == until {
                    return canvas.read(&gpu).unwrap();
                }
            }
            panic!("the picture was never finished");
        };
        let finished = draw(4, false, 4);
        assert!(draw(4, true, 4) == finished);
        // It starts again, because the denoiser knows nothing about the first samples.
        let denoised = draw(1024, true, 4);
        let expected = expected(&gpu, "indoor");
        assert!(denoised.difference(&expected) < finished.difference(&expected));
    }

    /// Noise that changes from frame to frame shows as blotches that crawl over the walls.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn the_blotches_of_a_playing_room_stay_calm() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        for block in [1, 4] {
            let change = flicker(&gpu, block);
            println!("indoor, blocks of {block}: the blotches change by {change:.2}");
            // Before the blur was made half as large, it was 1.67 and 2.71.
            let most = if block == 1 { 1.75 } else { 2.55 };
            assert!(change < most, "blocks of {block}");
        }
    }

    /// Plays the room, and returns how much the error of the denoised picture, averaged over
    /// squares of 8 x 8 pixels, changes from one frame to the next. What really moves is in
    /// the reference too, so it doesn't count.
    fn flicker(gpu: &Gpu, block: u32) -> f32 {
        let scene = scenes::by_name("indoor").unwrap();
        let mut renderer = Renderer::new(gpu, scene, picture::FORMAT, SIZE);
        let mut live = Live::new(gpu, &renderer).unwrap();
        let canvas = Canvas::new(gpu, SIZE);
        let mut reference = Reference::new(gpu, &renderer).unwrap();
        let mut reference_renderer = Renderer::new(
            gpu,
            scenes::by_name("indoor").unwrap(),
            picture::FORMAT,
            SIZE,
        );
        let exact = Canvas::new(gpu, SIZE);
        let mut errors: Vec<Vec<f32>> = Vec::new();
        for number in 30..56 {
            let frame = frame(&renderer, number);
            set_block(gpu, &mut live, block, MOVING_BUDGET);
            live.draw(gpu, &mut renderer, &canvas.view, &frame, usual());
            (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
            if number < 48 {
                continue;
            }
            let mut last = frame;
            last.settings = last.settings.path_traced();
            reference
                .draw(gpu, &mut reference_renderer, &exact.view, &last, 64)
                .unwrap();
            let picture = canvas.read(gpu).unwrap();
            errors.push(picture.coarse_error(&exact.read(gpu).unwrap(), 8));
        }
        let changes = errors.windows(2).flat_map(|pair| {
            (pair[0].iter().zip(&pair[1])).map(|(before, after)| (after - before).powi(2))
        });
        let count = (errors.len() - 1) * errors[0].len();
        (changes.sum::<f32>() / count as f32).sqrt()
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn every_method_can_be_played() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        for name in ["indoor", "night"] {
            let expected = expected(&gpu, name);
            let mut method = Method::BruteForce;
            for (block, denoise) in [(1, false), (1, true), (4, true)] {
                let mut usual = 0.0;
                for index in 0..method.names().len() {
                    method.choose(index);
                    let picture = play_with(&gpu, name, block, 44..60, denoise, method);
                    let off = picture.difference(&expected);
                    println!("{name}, blocks of {block}, {denoise}, {method:?}: {off:.1} off");
                    if let Some(dir) = std::env::var_os("PICTURES") {
                        let file = format!("play-{name}-{block}-{denoise}-{index}.png");
                        (picture.save(&std::path::Path::new(&dir).join(file))).unwrap();
                    }
                    if index == 0 {
                        usual = off;
                    }
                    assert!(off < usual * 1.15, "{name}, {method:?}");
                }
            }
        }
    }

    /// Also what a method remembers of the light has to go when it is switched off.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn no_method_keeps_the_sun_when_it_is_off() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        let mut method = Method::BruteForce;
        for index in 0..method.names().len() {
            method.choose(index);
            let draw = |parts: &[&str]| {
                let mut renderer = Renderer::new(&gpu, scene("indoor"), picture::FORMAT, SIZE);
                let mut live = Live::new(&gpu, &renderer).unwrap();
                let canvas = Canvas::new(&gpu, SIZE);
                let paths = PathSettings {
                    method,
                    denoise: false,
                    samples: 32,
                    ..usual()
                };
                for settings in parts {
                    let mut frame = frame(&renderer, 59);
                    frame.settings = Settings::parse(settings).unwrap();
                    for number in 0.. {
                        live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
                        (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
                        if number > 0 && live.samples().0 >= 32 {
                            break;
                        }
                    }
                }
                canvas.read(&gpu).unwrap()
            };
            let [fresh, after] =
                [&["none+lights"][..], &["none+lights+sun", "none+lights"]].map(draw);
            let errors = after.coarse_error(&fresh, 20);
            let off = errors.iter().sum::<f32>() / errors.len() as f32;
            println!("{method:?}: {off:.2} brighter");
            assert!(off < 0.5, "{method:?}: {off}");
        }
    }

    /// The demo in an HDRI, or without one in a sky that is just as bright, if it is `None`.
    fn demo_in(environment: Option<Environment>, [zenith, horizon]: [Vec3; 2]) -> Scene {
        let mut scene = scenes::by_name("demo").unwrap();
        let map = environment.is_some().then_some(SkyMap {
            turn: 0.7,
            strength: 1.0,
            background: true,
        });
        scene.environment = environment.map(Into::into);
        let sky = scene.sky;
        scene.sky = std::sync::Arc::new(move |time| Sky {
            zenith,
            horizon,
            map,
            haze: 0.0,
            fog: 0.0,
            sun_color: Vec3::ZERO,
            ..sky(time)
        });
        scene
    }

    /// `sky` is a sky that is dark but for one bright place, which few bounces find.
    fn scene(name: &str) -> Scene {
        if name != "sky" {
            return scenes::by_name(name).unwrap();
        }
        let image = image::Rgb32FImage::from_fn(256, 128, |x, y| {
            let is_bright = (60..68).contains(&x) && (30..38).contains(&y);
            image::Rgb(if is_bright {
                [90.0, 75.0, 60.0]
            } else {
                [0.05, 0.06, 0.08]
            })
        });
        demo_in(Some(Environment::new(image)), [Vec3::ZERO; 2])
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn an_hdri_lights_like_a_sky_that_looks_the_same() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        let colors = [vec3(4.0, 2.0, 1.0), vec3(0.1, 0.2, 0.3)];
        // As `Sky::color` does it.
        let image = image::Rgb32FImage::from_fn(512, 256, |_, y| {
            let up = ((y as f32 + 0.5) / 256.0 * std::f32::consts::PI).cos();
            let color = colors[1].lerp(colors[0], up.max(0.0).sqrt());
            image::Rgb(color.to_array())
        });
        let size = UVec2::new(160, 90);
        let [plain, hdri] = [None, Some(Environment::new(image))].map(|environment| {
            let mut renderer =
                Renderer::new(&gpu, demo_in(environment, colors), picture::FORMAT, size);
            let mut reference = Reference::new(&gpu, &renderer).unwrap();
            let canvas = Canvas::new(&gpu, size);
            let mut last = frame(&renderer, 59);
            last.settings = last.settings.path_traced();
            (reference.draw(&gpu, &mut renderer, &canvas.view, &last, 128)).unwrap();
            canvas.read(&gpu).unwrap()
        });
        let errors = hdri.coarse_error(&plain, 10);
        let off = errors.iter().map(|error| error.abs()).sum::<f32>() / errors.len() as f32;
        println!("{off:.2} off");
        assert!(off < 1.0, "{off}");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn the_methods_show_the_same_light() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        let size = UVec2::new(160, 90);
        for (name, most) in [("indoor", 5.0), ("sky", 2.0)] {
            let mut method = Method::BruteForce;
            let mut pictures = Vec::new();
            for index in 0..method.names().len() {
                method.choose(index);
                let mut renderer = Renderer::new(&gpu, scene(name), picture::FORMAT, size);
                let mut reference = Reference::new(&gpu, &renderer).unwrap();
                let paths = PathSettings { method, ..usual() };
                reference.set(&gpu, &renderer, paths);
                let canvas = Canvas::new(&gpu, size);
                let mut last = frame(&renderer, 59);
                last.settings = last.settings.path_traced();
                (reference.draw(&gpu, &mut renderer, &canvas.view, &last, 128)).unwrap();
                pictures.push(canvas.read(&gpu).unwrap());
                if let Some(dir) = std::env::var_os("PICTURES") {
                    let file = format!("same-{name}-{index}.png");
                    let path = std::path::Path::new(&dir).join(file);
                    pictures[index].save(&path).unwrap();
                }
            }
            for (index, picture) in pictures.iter().enumerate().skip(1) {
                let errors = picture.coarse_error(&pictures[0], 8);
                let off = errors.iter().map(|error| error.abs()).sum::<f32>() / errors.len() as f32;
                println!("{name}, method {index}: {off:.2} off");
                assert!(off < most, "{name}, method {index}: {off}");
            }
        }
    }

    /// How much noise each method leaves, and how long it takes. With `--nocapture`, and `SCENE`.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn the_methods_can_be_compared() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        let name = std::env::var("SCENE").unwrap_or("indoor".into());
        let size = UVec2::new(240, 136);
        let draw = |paths: PathSettings| {
            let scene = scene(&name);
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, size);
            let mut reference = Reference::new(&gpu, &renderer).unwrap();
            reference.set(&gpu, &renderer, paths);
            let canvas = Canvas::new(&gpu, size);
            let mut last = frame(&renderer, 59);
            last.settings = last.settings.path_traced();
            let start = std::time::Instant::now();
            let samples = paths.samples;
            (reference.draw(&gpu, &mut renderer, &canvas.view, &last, samples)).unwrap();
            let time = start.elapsed().as_secs_f32() * 1000.0;
            (canvas.read(&gpu).unwrap(), time)
        };
        let usual = PathSettings::default();
        let expected = draw(PathSettings {
            samples: std::env::var("EXPECTED").map_or(512, |count| count.parse().unwrap()),
            seed: 7,
            ..usual
        });
        let mut method = usual.method;
        for (index, title) in method.names().iter().enumerate() {
            if std::env::var("METHOD").is_ok_and(|only| only != index.to_string()) {
                continue;
            }
            method.choose(index);
            let only = std::env::var("SAMPLES").map(|count| count.parse::<u32>().unwrap());
            for samples in [1, 4, 16, 64, 256] {
                if only.as_ref().is_ok_and(|only| *only != samples) {
                    continue;
                }
                let (picture, time) = draw(PathSettings {
                    method,
                    samples,
                    ..usual
                });
                let off = picture.difference(&expected.0);
                println!("{name} {title}, {samples}: {off:.2} off, {time:.0} ms");
                if let Some(dir) = std::env::var_os("PICTURES") {
                    let file = format!("{name}-{index}-{samples}.png");
                    (picture.save(&std::path::Path::new(&dir).join(file))).unwrap();
                }
            }
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_static_picture_is_cleaned_up() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) || still_denoiser::library().is_none() {
            return;
        }
        for name in ["indoor", "night"] {
            let expected = expected(&gpu, name);
            let scene = scenes::by_name(name).unwrap();
            let mut renderer = Renderer::new(&gpu, scene, picture::FORMAT, SIZE);
            let mut live = Live::new(&gpu, &renderer).unwrap();
            let canvas = Canvas::new(&gpu, SIZE);
            let frame = frame(&renderer, 59);
            let mut draw = |samples, denoise_static, denoise_strength| {
                let paths = PathSettings {
                    samples,
                    denoise_strength,
                    denoise: false,
                    denoise_static,
                    ..usual()
                };
                for _ in 0..10_000 {
                    live.draw(&gpu, &mut renderer, &canvas.view, &frame, paths);
                    (gpu.device.poll(wgpu::PollType::wait_indefinitely())).unwrap();
                    assert_eq!(live.problem, None);
                    let is_clean = (live.still.as_ref())
                        .is_none_or(|still| still.is_done(samples) && still.shown().is_some());
                    if live.samples().0 >= samples && is_clean {
                        return canvas.read(&gpu).unwrap();
                    }
                    if live.samples().0 >= samples {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                }
                panic!("the picture was never finished");
            };
            let exact = draw(16, false, 1.0);
            let clean = draw(16, true, 1.0);
            let [before, after] = [&exact, &clean].map(|picture| picture.difference(&expected));
            println!("{name}: {before:.1} without, {after:.1} with");
            assert!(after < before * 0.7, "{name}");
            // The same samples are cleaned up again in the new way.
            let half = draw(16, true, 0.5);
            let [some, all] = [&half, &clean].map(|picture| picture.difference(&exact));
            assert!(
                0.0 < some && some < all * 0.8,
                "{name}: {some:.1} of {all:.1}"
            );
            assert!(
                draw(16, false, 1.0) == exact,
                "turning it off shows the exact picture"
            );
            // More samples go on from there.
            assert!(draw(24, true, 1.0).difference(&expected) < before);
            // As if the samples were lowered while a part of the next one is drawn.
            (live.samples, live.part.first_row) = (25, 8);
            let fewer = PathSettings {
                samples: 20,
                denoise_static: true,
                ..usual()
            };
            let is_done = (0..1000).any(|_| {
                live.draw(&gpu, &mut renderer, &canvas.view, &frame, fewer);
                std::thread::sleep(std::time::Duration::from_millis(5));
                !live.is_cleaning()
            });
            assert!(is_done, "it stays unfinished");
        }
    }

    fn frame(renderer: &Renderer, number: u32) -> Frame {
        let time = number as f32 / 30.0;
        Frame {
            camera: (renderer.scene.path)(time),
            time,
            settings: Settings::default(),
            grid: false,
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_denoised_room_looks_more_like_the_reference() {
        compare("indoor");
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_denoised_night_looks_more_like_the_reference() {
        compare("night");
    }

    fn compare(name: &str) {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        if !Live::is_possible(&gpu) {
            return;
        }
        let expected = expected(&gpu, name);
        {
            for block in [1, 4] {
                let [plain, denoised] = [false, true].map(|denoise| {
                    let picture = play(&gpu, name, block, 40..60, denoise);
                    // To look at them.
                    if let Some(dir) = std::env::var_os("PICTURES") {
                        let file = format!("{name}-{block}-{denoise}.png");
                        picture
                            .save(&std::path::Path::new(&dir).join(file))
                            .unwrap();
                        expected
                            .save(&std::path::Path::new(&dir).join(format!("{name}-expected.png")))
                            .unwrap();
                    }
                    picture.difference(&expected)
                });
                println!("{name}, blocks of {block}: {plain:.1} without, {denoised:.1} with");
                assert!(denoised < plain * 0.6, "{name}, blocks of {block}");
            }
        }
    }
}
