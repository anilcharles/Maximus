//! Draws by following light through the scene: the pictures that techniques are compared with,
//! and the editor's viewport while it is path tracing.
//!
//! This uses ray queries. On a Mac without ray tracing hardware they run in software, which is
//! slow but gives the same picture.

use std::{
    error::Error,
    ops::Range,
    sync::{
        Arc,
        mpsc::{self, TryRecvError},
    },
};

use bytemuck::{Pod, Zeroable};
use glam::UVec2;
use wgpu::BufferUsages as Usage;

use crate::{
    denoiser::{self, Denoiser, Work},
    gfx::{self, view},
    gpu::Gpu,
    materials::Graphs,
    mesh::Mesh,
    path_settings::{PathSettings, PathUniform},
    renderer::{Frame, FrameUniform, Renderer},
    scene::Scene,
    scene_data::{self, Edit},
    still_denoiser::{self, StillDenoiser},
};

/// What rays can hit. Must match the masks in path_trace.wgsl.
const GLOWING: u8 = 2;
const NOT_GLOWING: u8 = 1;

/// The part of the picture to draw. Must match `Part` in path_trace.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Part {
    first_row: u32,
    /// Follows one path for each block of this many pixels on a side.
    block: u32,
    padding: [u32; 2],
    paths: PathUniform,
}

impl Part {
    fn everything(paths: PathSettings) -> Self {
        Self {
            first_row: 0,
            block: 1,
            padding: [0; 2],
            paths: paths.uniform(),
        }
    }
}

pub struct Reference {
    pipeline: wgpu::ComputePipeline,
    /// The code of the materials that `pipeline` knows.
    graphs: String,
    meshes: wgpu::Buffer,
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
    blases: Vec<(Arc<Mesh>, wgpu::Blas)>,
    tlas: wgpu::Tlas,
}

impl Reference {
    pub fn new(gpu: &Gpu, renderer: &Renderer) -> Result<Self, Box<dyn Error>> {
        let device = &gpu.device;
        if !device
            .features()
            .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
        {
            return Err("path tracing needs a graphics card with ray queries".into());
        }
        let blases = create_blases(gpu, renderer, &[]);
        // Without this wait, the first picture of a large scene came out empty on Metal.
        gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        let tlas = create_tlas(device, &renderer.scene);

        let pipeline = create_pipeline(device, &renderer.scene.graphs);
        let meshes = create_starts(device, renderer);
        let part = Usage::UNIFORM | Usage::COPY_DST;
        // The pictures to compare with always use these. Others change them.
        let usual = Part::everything(PathSettings::default());
        let part = gfx::buffer(device, "part", &[usual], part);
        let total = create_total(device, renderer);
        let spread = create_spread(device, renderer);
        let for_denoiser = denoiser::create_samples(device, (1, 1));
        Ok(Self {
            bindings: bind(
                device,
                renderer,
                &pipeline,
                &tlas,
                &meshes,
                &part,
                &total,
                &spread,
                &for_denoiser,
            ),
            total,
            spread,
            for_denoiser,
            hdr: renderer.hdr().clone(),
            glow: renderer.glow().clone(),
            pipeline,
            graphs: renderer.scene.graphs.shader_code(),
            meshes,
            part,
            blases,
            tlas,
        })
    }

    /// Call when the renderer has new textures or buffers.
    fn bind(&mut self, device: &wgpu::Device, renderer: &Renderer) {
        let graphs = &renderer.scene.graphs;
        if self.graphs != graphs.shader_code() {
            self.graphs = graphs.shader_code();
            self.pipeline = create_pipeline(device, graphs);
        }
        self.bindings = bind(
            device,
            renderer,
            &self.pipeline,
            &self.tlas,
            &self.meshes,
            &self.part,
            &self.total,
            &self.spread,
            &self.for_denoiser,
        );
    }

    /// Puts every object where it is at `time`. With `only_moving`, the others are still right.
    fn place_objects(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        time: f32,
        only_moving: bool,
    ) {
        let materials = scene.materials_at(time);
        for (index, object) in scene.objects.iter().enumerate() {
            // A material that starts to glow changes the object, too.
            if only_moving && object.motion.is_none() && scene.changing_materials.is_empty() {
                continue;
            }
            let material = &materials[object.material];
            let glows = material.emission > 0.0;
            // The mesh was prepared for its own material, but the object can have another.
            let flags = match (self.blases[object.mesh].0.cutout, material.is_cut_out()) {
                (false, true) => wgpu::AccelerationStructureInstanceFlags::FORCE_NO_OPAQUE,
                (true, false) => wgpu::AccelerationStructureInstanceFlags::FORCE_OPAQUE,
                _ => wgpu::AccelerationStructureInstanceFlags::empty(),
            };
            let transform = scene_data::rows(object.transform_at(time));
            self.tlas[index] = Some(wgpu::TlasInstance::new(
                &self.blases[object.mesh].1,
                bytemuck::cast(transform),
                index as u32,
                if glows { GLOWING } else { NOT_GLOWING },
                0,
                flags,
            ));
        }
        encoder.build_acceleration_structures([], [&self.tlas]);
    }

    /// Changes how `draw` makes pictures.
    pub fn set(&self, gpu: &Gpu, paths: PathSettings) {
        let part = Part::everything(paths);
        gpu.queue
            .write_buffer(&self.part, 0, bytemuck::bytes_of(&part));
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
        let mut uniform = renderer.prepare(frame);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        self.place_objects(&mut encoder, &renderer.scene, frame.time, false);
        gpu.queue.submit([encoder.finish()]);

        // One submission for each sample, so that no command runs long enough to be stopped.
        for sample in 0..samples {
            uniform.sample = sample;
            renderer.write_frame(&uniform);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            gfx::compute(
                &mut encoder,
                &mut None,
                "path trace",
                &self.pipeline,
                &self.bindings,
                renderer.size().into(),
            );
            gpu.queue.submit([encoder.finish()]);
            gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        }
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        renderer.tonemap(&mut encoder, output, &mut None);
        gpu.queue.submit([encoder.finish()]);
        Ok(())
    }
}

fn create_pipeline(device: &wgpu::Device, graphs: &Graphs) -> wgpu::ComputePipeline {
    let source = include_str!("shaders/path_trace.wgsl");
    let module = gfx::shader_with(device, "path trace", &graphs.shader_code(), source);
    gfx::compute_pipeline(device, "path trace", &module, "main")
}

/// Room for all objects of a scene, which still have to be placed.
fn create_tlas(device: &wgpu::Device, scene: &Scene) -> wgpu::Tlas {
    device.create_tlas(&wgpu::CreateTlasDescriptor {
        label: Some("world"),
        max_instances: scene.objects.len().max(1) as u32,
        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
    })
}

fn create_total(device: &wgpu::Device, renderer: &Renderer) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("total light"),
        size: u64::from(renderer.size().element_product()) * 16,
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
    tlas: &wgpu::Tlas,
    meshes: &wgpu::Buffer,
    part: &wgpu::Buffer,
    total: &wgpu::Buffer,
    spread: &wgpu::TextureView,
    [matte, glossy]: &denoiser::Samples,
) -> wgpu::BindGroup {
    let data = renderer.data();
    gfx::bind(
        device,
        &pipeline.get_bind_group_layout(0),
        &[
            (0, renderer.frame_buffer().as_entire_binding()),
            (1, tlas.as_binding()),
            (2, data.objects.as_entire_binding()),
            (3, data.materials.as_entire_binding()),
            (4, meshes.as_entire_binding()),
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
            (11, data.uvs.as_entire_binding()),
            (12, view(&data.colors)),
            (13, view(&data.values)),
            (14, wgpu::BindingResource::Sampler(&data.image_sampler)),
            (17, data.parameters.as_entire_binding()),
            (15, view(matte)),
            (16, view(glossy)),
            (18, view(spread)),
        ],
    )
}

/// The graphics card's time for one frame of a live picture, in milliseconds.
const BUDGET: f32 = 20.0;
/// The same while something moves and there is a denoiser, which needs time too.
const MOVING_BUDGET: f32 = 12.0;
/// The same while a picture is made to be saved, which should not take longer than needed.
const STILL_BUDGET: f32 = 45.0;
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
/// The most frames that the denoiser keeps light for: after an edit, while the scene moves, while
/// only the camera moves, and while nothing does.
const LONGEST: [f32; 4] = [3.0, 8.0, 48.0, 4096.0];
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
    /// What the objects were last placed for. `None` if the scene itself changed.
    placed: Option<f32>,
    /// How the picture is made.
    paths: PathSettings,
    /// Hides noise, if it is turned on.
    denoiser: Option<Denoiser>,
    /// The denoiser was there for all of the picture. It can't start in the middle.
    is_denoiser_ready: bool,
    /// Cleans the picture up now and then, if it is a static one and that is turned on.
    still: Option<StillDenoiser>,
    /// What went wrong, for the person to know.
    pub problem: Option<String>,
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
            placed: None,
            paths: PathSettings::default(),
            denoiser: None,
            is_denoiser_ready: false,
            still: None,
            problem: None,
            previews: 0,
            settled: 0,
            preview_block: 1,
            part: Part::everything(PathSettings::default()),
            samples: 0,
            budget: BUDGET,
        })
    }

    /// Call when the renderer has an edited version of the scene.
    pub fn scene_changed(&mut self, gpu: &Gpu, renderer: &Renderer, edit: Edit) {
        if edit == Edit::ReplacedMeshes {
            let known = std::mem::take(&mut self.reference.blases);
            self.reference.blases = create_blases(gpu, renderer, &known);
            // As in `Reference::new`. A lost device is noticed when the next frame is drawn.
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            self.reference.meshes = create_starts(&gpu.device, renderer);
        }
        if edit != Edit::Kept {
            self.reference.tlas = create_tlas(&gpu.device, &renderer.scene);
            self.reference.bind(&gpu.device, renderer);
        }
        self.shown = None;
        self.placed = None;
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

    /// True if a static picture has all of its samples, but they are still being denoised.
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
        // More samples go on from the ones that are there.
        if !paths.looks_like(self.paths) {
            self.shown = None;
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
        renderer.fit(frame.settings);
        let known = &self.reference;
        // Objects that start or stop to glow change what the denoiser reads.
        let resized = known.hdr != *renderer.hdr() || known.glow != *renderer.glow();
        if resized {
            let known = &mut self.reference;
            known.hdr = renderer.hdr().clone();
            known.glow = renderer.glow().clone();
            known.total = create_total(&gpu.device, renderer);
            known.spread = create_spread(&gpu.device, renderer);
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
        if let Some(time) = self.timer.read(gpu) {
            let (rows, expected) = self.timed.clone();
            // Slow down at once, but don't trust one fast time.
            let change = (time / expected).max(0.7);
            for cost in &mut self.costs[rows] {
                *cost *= change;
            }
        }
        self.update_still(gpu, renderer, output, paths);
        // Work must not pile up, and `output` still has a whole picture, unless it is new.
        if self.timer.is_busy() && !resized {
            return;
        }

        let size = renderer.size();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        // Time alone changes nothing if nothing moves, so the samples stay right.
        let mut longest = LONGEST[0];
        let frame = match self.shown {
            Some((known, _)) if renderer.scene.is_same_at(known.time, frame.time) => {
                longest = LONGEST[2];
                Frame {
                    time: known.time,
                    ..frame
                }
            }
            Some(_) => {
                longest = LONGEST[1];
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
                && still.is_due(self.samples, paths.samples)
            {
                still.send(gpu, renderer, &self.reference.total, self.samples);
            }
        }
        let (uniform, rows) = match known {
            Some(_) if self.samples >= paths.samples => return,
            Some((_, uniform)) => {
                longest = LONGEST[3];
                let rows = match self.is_settling() {
                    true => size.y,
                    false => self.rows_in_budget(size),
                };
                (uniform, rows)
            }
            None => {
                let uniform = renderer.prepare(&frame);
                let scene = &renderer.scene;
                let moves = || {
                    !scene.changing_materials.is_empty()
                        || scene.objects.iter().any(|object| object.motion.is_some())
                };
                if self.placed.is_none_or(|time| time != frame.time && moves()) {
                    let only_moving = self.placed.is_some();
                    self.reference
                        .place_objects(&mut encoder, scene, frame.time, only_moving);
                    self.placed = Some(frame.time);
                }
                if self.denoiser.is_some() {
                    renderer.draw_surfaces(&mut encoder);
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
                    ..Part::everything(paths)
                };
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

    /// Turns the denoiser for static pictures on or off, and shows what it has done.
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
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                renderer.tonemap(&mut encoder, output, &mut None);
                gpu.queue.submit([encoder.finish()]);
            }
            return;
        }
        if self.still.is_none() && still_denoiser::library().is_some() {
            self.still = Some(StillDenoiser::new(gpu));
        }
        let Some(still) = &mut self.still else { return };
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
                self.problem = Some(format!("Static pictures can't be denoised: {error}"));
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                renderer.tonemap(&mut encoder, output, &mut None);
                gpu.queue.submit([encoder.finish()]);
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
        known.bind(&gpu.device, renderer);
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
            if end > self.part.first_row && time > self.budget || end == size.y {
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
        let paths = (budget / average).max(1.0);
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
    /// Tells that the time of the last pass has arrived.
    running: Option<mpsc::Receiver<bool>>,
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
        let (sender, receiver) = mpsc::channel();
        self.readback
            .map_async(wgpu::MapMode::Read, .., move |result| {
                let _ = sender.send(result.is_ok());
            });
        self.running = Some(receiver);
    }

    /// The time of the last pass in milliseconds, once it is done.
    fn read(&mut self, gpu: &Gpu) -> Option<f32> {
        let receiver = self.running.as_ref()?;
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        let arrived = match receiver.try_recv() {
            Err(TryRecvError::Empty) => return None,
            result => result == Ok(true),
        };
        self.running = None;
        if !arrived {
            return None;
        }
        let range = self.readback.get_mapped_range(..).ok()?;
        let ticks: Vec<u64> = bytemuck::pod_collect_to_vec(&range);
        drop(range);
        self.readback.unmap();
        // Some graphics cards now and then give times that make no sense.
        let ticks = ticks[1].checked_sub(ticks[0]).filter(|ticks| *ticks > 0)?;
        Some(ticks as f32 * gpu.queue.get_timestamp_period() / 1e6)
    }
}

/// Where the triangles and the vertices of each mesh start.
fn create_starts(device: &wgpu::Device, renderer: &Renderer) -> wgpu::Buffer {
    let meshes = renderer.data().meshes.iter();
    let starts: Vec<[u32; 2]> = meshes
        .map(|mesh| [mesh.lods[0].0.start, mesh.vertices.start])
        .collect();
    gfx::buffer(device, "mesh starts", &starts, Usage::STORAGE)
}

/// Prepares every mesh for tracing rays, except for those that are `known` already.
fn create_blases(
    gpu: &Gpu,
    renderer: &Renderer,
    known: &[(Arc<Mesh>, wgpu::Blas)],
) -> Vec<(Arc<Mesh>, wgpu::Blas)> {
    let data = renderer.data();
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let blases = data
        .meshes
        .iter()
        .zip(&renderer.scene.meshes)
        .map(|(mesh, source)| {
            if let Some(known) = known.iter().find(|(known, _)| Arc::ptr_eq(known, source)) {
                return known.clone();
            }
            let indices = &mesh.lods[0].0;
            let size = wgpu::BlasTriangleGeometrySizeDescriptor {
                vertex_format: wgpu::VertexFormat::Float32x3,
                vertex_count: mesh.vertices.len() as u32,
                index_format: Some(wgpu::IndexFormat::Uint32),
                index_count: Some(indices.len() as u32),
                // Rays only have to look at the images of what has holes.
                flags: if mesh.cutout {
                    wgpu::AccelerationStructureGeometryFlags::empty()
                } else {
                    wgpu::AccelerationStructureGeometryFlags::OPAQUE
                },
            };
            let blas = gpu.device.create_blas(
                &wgpu::CreateBlasDescriptor {
                    label: Some("mesh"),
                    flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                    update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                },
                wgpu::BlasGeometrySizeDescriptors::Triangles {
                    descriptors: vec![size.clone()],
                },
            );
            encoder.build_acceleration_structures(
                [&wgpu::BlasBuildEntry {
                    blas: &blas,
                    geometry: wgpu::BlasGeometries::TriangleGeometries(vec![
                        wgpu::BlasTriangleGeometry {
                            size: &size,
                            vertex_buffer: &data.vertices,
                            first_vertex: mesh.vertices.start,
                            vertex_stride: size_of::<crate::mesh::Vertex>() as u64,
                            index_buffer: Some(&data.indices),
                            first_index: Some(indices.start),
                            transform_buffer: None,
                            transform_buffer_offset: None,
                        },
                    ]),
                }],
                [],
            );
            (source.clone(), blas)
        })
        .collect();
    gpu.queue.submit([encoder.finish()]);
    blases
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        picture::{self, Canvas, Picture},
        profiler::Profiler,
        scenes,
        settings::Settings,
    };

    const SIZE: UVec2 = UVec2::new(320, 180);

    /// Without the denoiser for static pictures, as the editor does it outside of Static.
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
        let scene = scenes::by_name(scene).unwrap();
        let mut renderer = Renderer::new(gpu, scene, picture::FORMAT, SIZE);
        let mut live = Live::new(gpu, &renderer).unwrap();
        let canvas = Canvas::new(gpu, SIZE);
        let paths = PathSettings { denoise, ..usual() };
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
                longest: LONGEST[1],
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
                    // Sometimes it is turned off half way, as when changing to Static.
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
            let mut draw = |samples, denoise_static| {
                let paths = PathSettings {
                    samples,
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
            let exact = draw(16, false);
            let clean = draw(16, true);
            let [before, after] = [&exact, &clean].map(|picture| picture.difference(&expected));
            println!("{name}: {before:.1} without, {after:.1} with");
            assert!(after < before * 0.7, "{name}");
            assert!(
                draw(16, false) == exact,
                "turning it off shows the exact picture"
            );
            // More samples go on from there.
            assert!(draw(24, true).difference(&expected) < before);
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
