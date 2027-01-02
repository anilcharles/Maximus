//! Shows the editor in a window, with the scene in its viewport. Also draws previews and pictures of
//! cameras, and pictures for AI tools.

use std::{
    error::Error,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use glam::UVec2;
use wgpu::CurrentSurfaceTexture as Current;
use winit::{dpi::PhysicalSize, window::Window};

use crate::{
    gfx,
    gpu::Gpu,
    material_preview::{Order, Previews},
    memory::MemoryUse,
    path_settings::{Device, Devices, PathSettings},
    picture::{self, Canvas},
    pictures::{Saved, Source, Still},
    processor, processor_time,
    processor_tracer::ProcessorTracer,
    profiler::{FrameTimer, Work},
    reference::{Live, Reference},
    renderer::{Frame, Renderer, Side},
    scene::Scene,
    scene_data::{Edit, Keeping},
    settings::Settings,
    ui_painter::{BRIGHT_FORMAT, Picture, UiPainter},
};

/// The window, and everything that draws to it.
pub struct WindowTarget {
    window: Arc<Window>,
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// What the window has on a usual screen.
    usual_format: wgpu::TextureFormat,
    bright: Option<Bright>,
    /// What the screen can do, and when it was asked.
    asked_screen: Option<(Instant, Option<Screen>)>,
    pub renderer: Renderer,
    /// Draws the viewport instead of the renderer while path tracing.
    path_tracer: Option<Live>,
    /// The same if the processor does it. There is never more than one of the two.
    processor: Option<ProcessorTracer>,
    /// Processors that were told to end.
    ending: Vec<thread::JoinHandle<()>>,
    painter: UiPainter,
    /// The system says that nobody can see the window.
    pub is_hidden: bool,
    /// What the renderer draws to, and the interface shows as `VIEWPORT`.
    viewport: wgpu::TextureView,
    materials: Previews,
    /// What the cameras see, in the corner of the viewport.
    previews: Vec<Option<Preview>>,
    /// The picture that is being made to be saved.
    still: Option<Job>,
    /// Something else is where the viewport is, so the scene is not drawn.
    scene_is_hidden: bool,
    rest: Rest,
    settling: Settling,
    /// The last picture of the scene stays until the viewport keeps its size.
    changes_size: bool,
    /// The last frame didn't draw the scene, because it would look the same.
    pub is_resting: bool,
    /// The last frame didn't even draw the window, so nothing waited for the screen.
    pub was_skipped: bool,
    /// How many pictures the last frame showed. All but one of them are made up.
    pub shown_frames: u32,
    pace: Pace,
    /// The interface in the window, and since when. Nothing if the window has to be drawn again.
    presented: Option<(Picture, Instant)>,
    /// Times frames while the frame rate or what a technique costs is shown, or an AI tool measures.
    timer: Option<FrameTimer>,
}

/// How bright a screen gets.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Screen {
    /// Compared with the white of a page.
    white: f32,
    /// The number that this white has in the window.
    page: f32,
}

/// The sun would be hard to look at on a screen that can do more.
const MOST_WHITE: f32 = 8.0;
/// How often to ask for it, because it changes with the brightness that the person sets.
const ASK_SCREEN: Duration = Duration::from_millis(250);
/// The same while it only matters for the menu.
const ASK_UNUSED_SCREEN: Duration = Duration::from_secs(3);

impl Screen {
    /// Nothing if it gets no brighter than the white of a page.
    fn of(info: &wgpu::DisplayHdrInfo) -> Option<Self> {
        let now = info.tone_map_headroom()?;
        // A Mac only makes room for more once a window asks for it.
        let most = (info.headroom).and_then(|headroom| headroom.potential);
        if most.unwrap_or(now).max(now) < 1.05 {
            return None;
        }
        // On Windows, 1 is 80 candelas for each square meter, whatever white is.
        let nits = (info.luminance).and_then(|luminance| luminance.sdr_white_nits);
        // So small steps can't be seen, and everything would be drawn again for them.
        let white = (now.clamp(1.0, MOST_WHITE) * 32.0).round() / 32.0;
        let page = nits.map_or(1.0, |nits| nits / 80.0);
        Some(Self { white, page })
    }
}

/// What a window needs for a screen that gets brighter than the white of a page.
struct Bright {
    screen: Screen,
    /// The brighter version of the viewport.
    picture: wgpu::TextureView,
    /// If something was drawn to it.
    is_filled: bool,
    /// If that was for a screen that got as bright.
    is_current: bool,
    /// If the interface shows that one.
    is_shown: bool,
}

impl Bright {
    fn new(device: &wgpu::Device, size: UVec2, screen: Screen) -> Self {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let size = (size.x, size.y);
        Self {
            screen,
            picture: gfx::texture(device, "bright viewport", size, BRIGHT_FORMAT, usage),
            is_filled: false,
            is_current: false,
            is_shown: false,
        }
    }
}

/// How long the window can stay as it is. After that it is drawn again, in case the system lost it.
const LONGEST_SHOWN: Duration = Duration::from_millis(950);

/// Spreads made-up pictures evenly over the time until the next one is drawn.
#[derive(Default)]
struct Pace {
    /// When the last one was drawn, and how long this thread had worked until then.
    last: Option<(Instant, Option<Duration>)>,
    /// About how long each takes, and how much of that this thread has nothing to do.
    each: Duration,
    idle: Duration,
}

impl Pace {
    /// How much of the time is used. With all of it, a frame that was slow once would stay so. Only
    /// time without work is, because waiting any longer would make the next frame late.
    const PART: f32 = 0.9;
    /// Longer ones are no motion any more, such as after a pause.
    const LONGEST: Duration = Duration::from_millis(250);

    /// Call when a picture was drawn, and this thread has worked for `worked` since it started.
    /// Returns how long after each other `shown` pictures come, which are at least two.
    fn drawn(&mut self, now: Instant, worked: Option<Duration>, shown: u32) -> Duration {
        let last = self.last.replace((now, worked));
        let passed = last.map(|(last, before)| {
            let work = worked.zip(before).map(|(now, before)| now - before);
            (
                now - last,
                (now - last).saturating_sub(work.unwrap_or_default()),
            )
        });
        let Some((each, idle)) = passed.filter(|(each, _)| *each < Self::LONGEST) else {
            (self.each, self.idle) = Default::default();
            return Duration::ZERO;
        };
        let part = if self.each.is_zero() { 1.0 } else { 0.1 };
        self.each = self.each.mul_f32(1.0 - part) + each.mul_f32(part);
        self.idle = self.idle.mul_f32(1.0 - part) + idle.mul_f32(part);
        (self.each / shown)
            .min(self.idle / (shown - 1))
            .mul_f32(Self::PART)
    }
}

/// Tells when a picture that stands still needs no more frames.
#[derive(Default)]
struct Rest {
    /// What the last frame showed, or nothing if the scene changed.
    shown: Option<Frame>,
    frames: u32,
    since: Option<Instant>,
}

impl Rest {
    /// Upscaling, bounced light, automatic exposure and what is loaded in the background need a
    /// while. A slow graphics card needs longer for as many frames.
    const FRAMES: u32 = 120;
    const TIME: Duration = Duration::from_secs(3);

    fn needs(&self, frame: &Frame) -> bool {
        let is_early = self.since.is_none_or(|since| since.elapsed() < Self::TIME);
        self.shown != Some(*frame) || self.frames < Self::FRAMES || is_early
    }

    fn drawn(&mut self, frame: &Frame) {
        if self.shown != Some(*frame) {
            *self = Self {
                shown: Some(*frame),
                frames: 0,
                since: Some(Instant::now()),
            };
        }
        self.frames += 1;
    }
}

/// A size that the viewport should get, to wait until it stays the same. While a window is maximized or
/// its edge is dragged, it has another size in every frame, and making all textures for each of them
/// takes far longer than showing the last picture a little stretched. Where it doesn't, nothing waits.
#[derive(Default)]
struct Settling {
    size: UVec2,
    since: Option<Instant>,
    /// When the viewport got another size in the last frame.
    changed: Option<Instant>,
    /// If that took long.
    is_slow: bool,
}

impl Settling {
    const TIME: Duration = Duration::from_millis(100);
    /// A change that takes longer, with the frame after it, would make the window stutter.
    const SLOW: Duration = Duration::from_millis(30);

    /// Call once for each frame.
    fn next_frame(&mut self, now: Instant) {
        if let Some(changed) = self.changed.take() {
            self.is_slow = now - changed > Self::SLOW;
        }
    }

    /// True once the viewport should get `size`.
    fn is_over(&mut self, size: UVec2, now: Instant) -> bool {
        if !self.is_slow {
            return true;
        }
        if self.size != size || self.since.is_none() {
            (self.size, self.since) = (size, Some(now));
        }
        self.since.is_some_and(|since| now - since >= Self::TIME)
    }
}

/// A small picture next to the main one.
struct Preview {
    side: Side,
    view: wgpu::TextureView,
    size: UVec2,
    /// What it shows, or nothing if the scene changed.
    shown: Option<Frame>,
    /// How often it still has to be drawn, until the parts of images that it needs are there.
    redraws: u32,
}

struct Tracing {
    still: Still,
    paths: PathSettings,
    side: Side,
    view: wgpu::TextureView,
}

enum Job {
    Tracing(Box<Tracing>),
    /// Another thread writes the file.
    Saving(mpsc::Receiver<Result<Saved, String>>),
}

pub const VIEWPORT: egui::TextureId = egui::TextureId::User(0);
/// The picture that is being made.
pub const STILL: egui::TextureId = egui::TextureId::User(1);

/// What the interface shows a preview as.
pub const fn preview(index: usize) -> egui::TextureId {
    egui::TextureId::User(2 + index as u64)
}

/// The most pixels that a picture is drawn with. The textures for them take several gigabytes.
pub const MOST_PIXELS: u64 = 8192 * 8192;
/// The most pixels that are drawn with four times as many, for smooth edges.
const MOST_SMOOTH: u64 = 9_000_000;
/// How many finished frames wait for the screen, as `wgpu` has it by default.
const USUAL_LATENCY: u32 = 2;
/// How often a preview is drawn with virtual texturing before it stays as it is.
const PREVIEW_REDRAWS: u32 = 30;

impl WindowTarget {
    pub async fn new(window: Arc<Window>, scene: Scene) -> Self {
        let instance = Gpu::instance();
        let surface = instance
            .create_surface(window.clone())
            .expect("could not create a drawing surface");
        let gpu = Gpu::new(instance, Some(&surface), true).await;

        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .expect("the graphics card cannot draw to this window");
        // The shader outputs linear color, so prefer a format that converts to sRGB.
        if let Some(format) = surface
            .get_capabilities(&gpu.adapter)
            .formats
            .into_iter()
            .find(|format| format.has_srgb_suffix())
        {
            config.format = format;
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&gpu.device, &config);

        // The interface decides how large it really is.
        let size = UVec2::new(config.width, config.height);
        let mut painter = UiPainter::new(&gpu.device, config.format);
        let mut renderer = Renderer::new(&gpu, scene, config.format, size);
        keep_going(&mut renderer);
        Self {
            renderer,
            viewport: create_shown(&gpu.device, &mut painter, VIEWPORT, config.format, size),
            materials: Previews::default(),
            previews: Vec::new(),
            still: None,
            scene_is_hidden: false,
            rest: Rest::default(),
            settling: Settling::default(),
            changes_size: false,
            is_resting: false,
            was_skipped: false,
            shown_frames: 1,
            pace: Pace::default(),
            presented: None,
            timer: None,
            path_tracer: None,
            processor: None,
            ending: Vec::new(),
            painter,
            is_hidden: false,
            window,
            gpu,
            surface,
            usual_format: config.format,
            config,
            bright: None,
            asked_screen: None,
        }
    }

    /// True once the graphics card gave up on a frame. Nothing is drawn after that, until
    /// `again` makes another connection to it.
    pub fn gave_up(&self) -> bool {
        self.painter.sent.has_failed()
    }

    /// The same window with everything new on the graphics card.
    pub async fn again(mut self, scene: Scene) -> Self {
        let (window, images) = (self.window.clone(), self.painter.take_images());
        // The window can only have one surface, and there may be no room for everything twice.
        drop(self);
        let mut target = Self::new(window, scene).await;
        let (device, queue) = (&target.gpu.device, &target.gpu.queue);
        target.painter.put_images(device, queue, images);
        target.renderer.leave_metal_fx();
        target
    }

    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        // A minimized window reports a size of zero, which cannot be drawn to.
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.presented = None;
        self.config.width = size.width;
        self.config.height = size.height;
        self.surface.configure(&self.gpu.device, &self.config);
    }

    /// Whether every frame waits for the screen, which can't show more of them anyway.
    pub fn wait_for_screen(&mut self, waits: bool) {
        let mode = match waits {
            true => wgpu::PresentMode::AutoVsync,
            false => wgpu::PresentMode::AutoNoVsync,
        };
        if self.config.present_mode != mode {
            self.presented = None;
            self.config.present_mode = mode;
            self.surface.configure(&self.gpu.device, &self.config);
        }
    }

    /// Lets what is brighter than the white of a page be brighter on the screen, if `wanted` and the screen
    /// can do that, but at most `limit` times as bright. Returns if it can.
    pub fn show_brighter(&mut self, wanted: bool, limit: Option<f32>) -> bool {
        let now = Instant::now();
        let often = if wanted {
            ASK_SCREEN
        } else {
            ASK_UNUSED_SCREEN
        };
        let known = (self.asked_screen).filter(|(asked, _)| now - *asked < often);
        let (_, screen) = *self.asked_screen.insert(known.unwrap_or_else(|| {
            let can = (self.surface.get_capabilities(&self.gpu.adapter))
                .color_spaces(BRIGHT_FORMAT)
                .contains(wgpu::SurfaceColorSpaces::EXTENDED_SRGB_LINEAR);
            let info = || self.surface.display_hdr_info(&self.gpu.adapter);
            (now, can.then(info).and_then(|info| Screen::of(&info)))
        }));
        let used = screen.filter(|_| wanted).map(|screen| Screen {
            white: screen.white.min(limit.unwrap_or(MOST_WHITE)),
            ..screen
        });
        if used.is_some() != self.bright.is_some() {
            use wgpu::SurfaceColorSpace::{Auto, ExtendedSrgbLinear};
            (self.config.format, self.config.color_space) = match used {
                Some(_) => (BRIGHT_FORMAT, ExtendedSrgbLinear),
                None => (self.usual_format, Auto),
            };
            self.surface.configure(&self.gpu.device, &self.config);
        }
        let last = self.bright.as_ref().map(|bright| bright.screen);
        if used != last {
            self.presented = None;
            self.rest = Rest::default();
        }
        let size = self.viewport_size();
        self.bright = used.map(|screen| Bright {
            screen,
            is_current: used == last && self.bright.as_ref().is_some_and(|one| one.is_current),
            ..(self.bright.take()).unwrap_or_else(|| Bright::new(&self.gpu.device, size, screen))
        });
        if self.bright.is_none() && last.is_some() {
            self.show_viewport(false);
        }
        screen.is_some()
    }

    /// Lets the interface show what was drawn, or its brighter version.
    fn show_viewport(&mut self, brighter: bool) {
        let device = &self.gpu.device;
        match self.bright.as_ref().filter(|_| brighter) {
            Some(bright) => self.painter.show_texture(device, VIEWPORT, &bright.picture),
            None => {
                let drawn = plain_view(self.viewport.texture());
                self.painter.show_texture(device, VIEWPORT, &drawn);
            }
        }
        if let Some(bright) = &mut self.bright {
            bright.is_shown = brighter;
        }
    }

    /// How many pictures a second the screen shows, if the system tells.
    pub fn refresh_rate(&self) -> Option<u32> {
        let rate = self.window.current_monitor()?.refresh_rate_millihertz()?;
        Some((rate + 500) / 1000)
    }

    /// Starts or stops timing frames. Returns false if that isn't possible.
    pub fn time_frames(&mut self, times: bool) -> bool {
        if !times {
            self.timer = None;
        } else if self.timer.is_none() {
            self.timer = FrameTimer::new(&self.gpu);
        }
        self.timer.is_some() == times
    }

    pub fn follow_memory(&self, memory: &mut MemoryUse) {
        memory.follow(&self.gpu);
    }

    /// How long the graphics card worked on a frame, once that is known. Each time is
    /// only told once. The path tracer decides itself how long it works, so it has none.
    pub fn work_time(&mut self) -> Option<Work> {
        self.timer.as_mut()?.read(&self.gpu)
    }

    /// Lets fewer finished frames wait for the screen, so that what is dragged stays at the mouse.
    /// Only for frames that are drawn quickly: with one that takes long, the next could not start.
    fn follow_mouse_closely(&mut self, closely: bool) {
        let waiting = if closely { 1 } else { USUAL_LATENCY };
        if self.config.desired_maximum_frame_latency != waiting {
            self.presented = None;
            self.config.desired_maximum_frame_latency = waiting;
            self.surface.configure(&self.gpu.device, &self.config);
        }
    }

    /// The largest width and height a texture can have.
    pub fn largest_texture(&self) -> u32 {
        self.gpu.device.limits().max_texture_dimension_2d
    }

    /// The most bytes that shaders can read from one buffer.
    pub fn largest_buffer(&self) -> u64 {
        self.gpu.largest_buffer()
    }

    /// Draws what is new about the materials, for the next frame of the interface.
    pub fn draw_material_previews(&mut self, order: Order) {
        if !order.is_empty() || self.materials.is_waiting() {
            self.presented = None;
        }
        let format = self.usual_format;
        (self.materials).draw(&self.gpu, &mut self.painter, format, order);
    }

    /// Changes to another scene, or an edited version of this one.
    pub fn set_scene(&mut self, scene: Scene, time: f32) {
        self.rest = Rest::default();
        if let Some(processor) = &mut self.processor {
            processor.scene_changed(scene.clone(), time);
        }
        match self.renderer.edit(scene, time) {
            Ok(edit) => {
                if edit != Edit::Kept {
                    self.previews.clear();
                }
                for preview in self.previews.iter_mut().flatten() {
                    preview.shown = None;
                    preview.side.forget_history();
                }
                if let Some(path_tracer) = &mut self.path_tracer {
                    path_tracer.scene_changed(&self.gpu, &self.renderer, edit);
                }
            }
            Err(scene) => {
                let size = self.viewport_size();
                self.renderer = Renderer::new(&self.gpu, *scene, self.usual_format, size);
                keep_going(&mut self.renderer);
                self.path_tracer = None;
                self.previews.clear();
            }
        }
    }

    fn keep(&mut self, keeping: Keeping) {
        if self.renderer.keep(keeping) {
            self.rest = Rest::default();
            self.path_tracer = None;
            self.previews.clear();
        }
    }

    /// True if small pictures still need more frames.
    pub fn is_catching_up(&self) -> bool {
        let previews = self.previews.iter().flatten();
        self.materials.is_waiting() || previews.into_iter().any(|preview| preview.redraws > 0)
    }

    /// Draws what cameras see, each for a place of this many pixels. Nothing is drawn again that
    /// looks the same, except for a while with virtual texturing, until the images are sharp.
    pub fn show_previews(&mut self, wanted: &[(Frame, UVec2)]) {
        self.renderer.keeps_whole_images = self.path_tracer.is_some();
        self.previews.resize_with(wanted.len(), || None);
        for (index, (frame, size)) in wanted.iter().enumerate() {
            let size = size.clamp(UVec2::ONE, UVec2::splat(self.largest_texture()));
            // So few pixels need smooth edges. Simpler meshes than this would also get wrong shadows.
            let mut settings = plain(frame.settings, 200);
            // The probes follow one camera. Small previews are not worth moving them.
            settings.switch("gi", false);
            // They would take turns with the pages and meshes that the viewport needs.
            settings.switch("streaming", false);
            // It would forget what the viewport saw.
            settings.switch("occlusion", false);
            settings.switch("virtualshadows", false);
            // It is not drawn again after the camera stops, so it would stay blurred.
            settings.switch("motionblur", false);
            // Its shadows need many frames, and a preview is only drawn once for each change.
            if settings.has("manylights") {
                settings.switch("manylights", false);
                settings.switch("lampshadows", true);
            }
            let frame = Frame { settings, ..*frame };
            let known = self.previews[index].take_if(|known| known.size == size);
            let mut known = known.unwrap_or_else(|| Preview {
                side: self.renderer.side(size, settings),
                view: create_shown(
                    &self.gpu.device,
                    &mut self.painter,
                    preview(index),
                    self.usual_format,
                    size,
                ),
                size,
                shown: None,
                redraws: 0,
            });
            if known.shown != Some(frame) {
                let loads = settings.has("virtualtexturing");
                known.redraws = if loads { PREVIEW_REDRAWS } else { 0 };
            }
            if known.shown != Some(frame) || known.redraws > 0 {
                self.presented = None;
                known.redraws = known.redraws.saturating_sub(1);
                self.renderer.swap(&mut known.side);
                self.renderer.draw(&known.view, &frame, None);
                self.renderer.swap(&mut known.side);
                known.shown = Some(frame);
            }
            self.previews[index] = Some(known);
        }
    }

    /// Starts to make a picture that is saved. Until it is done, the viewport stays as it is, and
    /// the scene must not change.
    pub fn start_still(&mut self, still: Still) -> Result<(), String> {
        if let Source::Viewport(corner) = still.source {
            let whole = self.viewport_size();
            let corner = corner.min(whole - 1);
            let size = still.size.min(whole - corner);
            let texture = self.viewport.texture().clone();
            return self.save_still(&still, &texture, corner, size);
        }
        let Still { size, .. } = still;
        let too_large =
            |reason: &str| format!("a picture of {} x {} pixels {reason}", size.x, size.y);
        let pixels = u64::from(size.x) * u64::from(size.y);
        if size.max_element() > self.largest_texture() || pixels > MOST_PIXELS {
            return Err(too_large("is too large. Choose a smaller size"));
        }
        let traced = matches!(still.source, Source::PathTraced(_));
        let on_processor =
            matches!(still.source, Source::PathTraced(paths) if self.needs_processor(paths));
        if traced && !on_processor && pixels * 16 > self.largest_buffer() {
            let reason =
                "is too large to be path traced on this graphics card. Choose a smaller size";
            return Err(too_large(reason));
        }
        let format = self.usual_format;
        let view = create_shown(&self.gpu.device, &mut self.painter, STILL, format, size);
        let Source::PathTraced(paths) = still.source else {
            // Four pixels become one, which smooths the edges.
            let smooth = pixels <= MOST_SMOOTH && size.max_element() * 2 <= self.largest_texture();
            let settings = plain(still.frame.settings, if smooth { 200 } else { 100 });
            let mut side = self.renderer.side(size, settings);
            let frame = Frame {
                settings,
                ..still.frame
            };
            self.renderer.swap(&mut side);
            // The picture may be of another place than the probes were lit for.
            self.renderer.restart_light();
            // It is only drawn once, so everything has to be there.
            self.renderer.loads_in_background = false;
            self.renderer.draw_settled(&view, &frame);
            self.renderer.loads_in_background = true;
            self.renderer.swap(&mut side);
            self.renderer.restart_light();
            return self.save_still(&still, view.texture(), UVec2::ZERO, size);
        };
        if let Some(failed) = self.processor.take_if(|processor| processor.has_failed) {
            self.ending.push(failed.end());
        }
        self.choose_tracer(Some(paths))
            .map_err(|error| error.to_string())?;
        if let Some(path_tracer) = &mut self.path_tracer {
            path_tracer.start_still();
        }
        if let Some(processor) = &mut self.processor {
            processor.start_still();
        }
        let settings = still.frame.settings.path_traced();
        let side = self.renderer.side(size, settings);
        self.still = Some(Job::Tracing(Box::new(Tracing {
            still,
            paths,
            side,
            view,
        })));
        Ok(())
    }

    /// Reads what was drawn, and lets another thread write it to a file.
    fn save_still(
        &mut self,
        still: &Still,
        texture: &wgpu::Texture,
        corner: UVec2,
        size: UVec2,
    ) -> Result<(), String> {
        let picture = picture::Picture::read(&self.gpu, texture, corner, size);
        let picture = picture.map_err(|error| error.to_string())?;
        let (sender, receiver) = mpsc::channel();
        let (folder, name) = (still.folder.clone(), still.name.clone());
        let is_around = still.frame.camera.is_panorama();
        thread::spawn(move || {
            let path = picture.save_new(&folder, &name, is_around);
            let saved = path.map(|path| Saved {
                path,
                size,
                small: picture.small(1024),
            });
            let _ = sender.send(saved.map_err(|error| error.to_string()));
        });
        self.still = Some(Job::Saving(receiver));
        Ok(())
    }

    /// Does the next part of the picture. Returns something once it is saved, or if that failed.
    pub fn continue_still(&mut self) -> Option<Result<Saved, String>> {
        match self.still.take()? {
            Job::Saving(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => {
                    self.still = Some(Job::Saving(receiver));
                    None
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("the program that saves it stopped".into()))
                }
            },
            Job::Tracing(mut job) => {
                let Tracing {
                    still,
                    paths,
                    side,
                    view,
                } = &mut *job;
                if let Some(processor) = &mut self.processor {
                    let Renderer { scene, marks, .. } = &mut self.renderer;
                    processor.draw(&self.gpu, scene, marks, view, &still.frame, *paths);
                    if processor.has_failed {
                        let why = processor.take_problem();
                        // The viewport starts a new one.
                        self.ending
                            .extend(self.processor.take().map(ProcessorTracer::end));
                        return Some(Err(why.unwrap_or("the processor stopped".into())));
                    }
                } else {
                    let path_tracer = self.path_tracer.as_mut()?;
                    self.renderer.swap(side);
                    path_tracer.draw(&self.gpu, &mut self.renderer, view, &still.frame, *paths);
                    self.renderer.swap(side);
                }
                let (samples, enough) = self.samples()?;
                if samples < enough || self.is_cleaning() {
                    self.still = Some(Job::Tracing(job));
                    return None;
                }
                self.end_still();
                let texture = view.texture().clone();
                self.save_still(&job.still, &texture, UVec2::ZERO, job.still.size)
                    .err()
                    .map(Err)
            }
        }
    }

    /// Forgets the picture that is being made.
    pub fn stop_still(&mut self) {
        if let Some(Job::Tracing(_)) = self.still.take() {
            self.end_still();
        }
    }

    fn end_still(&mut self) {
        if let Some(path_tracer) = &mut self.path_tracer {
            path_tracer.end_still();
        }
        if let Some(processor) = &mut self.processor {
            processor.end_still();
        }
    }

    /// If the graphics card is busy with it. A finished picture still has to be written to a file.
    pub fn is_tracing_still(&self) -> bool {
        matches!(self.still, Some(Job::Tracing(_)))
    }

    pub fn is_making_still(&self) -> bool {
        self.still.is_some()
    }

    /// The samples of the picture that is being made, and how many it will get.
    pub fn still_samples(&self) -> (u32, u32) {
        let samples = self.samples().filter(|_| self.is_tracing_still());
        samples.unwrap_or_default()
    }

    fn samples(&self) -> Option<(u32, u32)> {
        let processor = self.processor.as_ref().map(ProcessorTracer::samples);
        processor.or(self.path_tracer.as_ref().map(Live::samples))
    }

    /// The names of what can follow paths of light here. A graphics card has to trace rays, and
    /// tell how long that takes.
    pub fn devices(&self) -> Devices {
        let name = self.gpu.adapter.get_info().name;
        let can_trace = Live::is_possible(&self.gpu);
        let is_software = self.gpu.is_software();
        Devices {
            gpu: (can_trace && !is_software).then_some(name),
            cpu: (can_trace && is_software || processor::is_there()).then(processor::name),
        }
    }

    /// If another thread has to do it. A processor that stands in for a graphics card draws the
    /// window already.
    fn needs_processor(&self, paths: PathSettings) -> bool {
        let draws_window = self.gpu.is_software() && Live::is_possible(&self.gpu);
        self.devices().used(paths.device) == Device::Cpu && !draws_window
    }

    /// Gets what follows paths of light ready, or removes it.
    fn choose_tracer(&mut self, paths: Option<PathSettings>) -> Result<(), Box<dyn Error>> {
        let on_processor = paths.is_some_and(|paths| self.needs_processor(paths));
        if !on_processor && let Some(processor) = self.processor.take() {
            self.ending.push(processor.end());
        }
        self.ending.retain(|thread| !thread.is_finished());
        if paths.is_none() || on_processor {
            self.path_tracer = None;
        }
        if paths.is_none() {
            return Ok(());
        }
        // Path tracing shows everything exactly as it is.
        self.keep(Keeping::Everything);
        if on_processor {
            if self.processor.is_none() {
                let scene = self.renderer.scene.clone();
                self.processor = Some(ProcessorTracer::new(scene, self.usual_format));
            }
        } else if self.path_tracer.is_none() {
            self.path_tracer = Some(Live::new(&self.gpu, &self.renderer)?);
        }
        Ok(())
    }

    /// How many samples the picture has, and how many it will get. `None` if not path tracing.
    pub fn path_samples(&self) -> Option<(u32, u32)> {
        self.samples().filter(|_| !self.is_tracing_still())
    }

    /// Draws a scene to a picture instead of the window, and waits until it is done. With
    /// `paths`, light is followed through the scene, without a denoiser.
    pub fn picture(
        &self,
        scene: Scene,
        frame: &Frame,
        size: UVec2,
        paths: Option<PathSettings>,
    ) -> Result<picture::Picture, Box<dyn Error>> {
        let processor = match paths {
            Some(paths) if self.needs_processor(paths) => Some(Gpu::of_processor()?),
            _ => None,
        };
        let gpu = processor.as_ref().unwrap_or(&self.gpu);
        let mut renderer = Renderer::new(gpu, scene, picture::FORMAT, size);
        // There are only some while a game plays.
        renderer.marks.follow(&self.renderer.marks);
        let canvas = Canvas::new(gpu, size);
        if let Some(paths) = paths {
            let frame = Frame {
                settings: frame.settings.path_traced(),
                grid: false,
                ..*frame
            };
            renderer.fit(frame.settings);
            let mut path_tracer = Reference::new(gpu, &renderer)?;
            path_tracer.set(gpu, &renderer, paths);
            path_tracer.draw(gpu, &mut renderer, &canvas.view, &frame, paths.samples)?;
        } else {
            renderer.keep(Keeping::of(&frame.settings));
            // Upscaling gets sharper with every frame.
            let upscales = frame.settings.has("upscaling");
            for _ in 1..if upscales { 32 } else { 1 } {
                renderer.draw(&canvas.view, frame, None);
                gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
            }
            if upscales {
                renderer.draw(&canvas.view, frame, None);
            } else {
                renderer.draw_settled(&canvas.view, frame);
            }
        }
        canvas.read(gpu)
    }

    /// True if a path-traced picture has all of its samples, but will still get cleaner.
    pub fn is_cleaning(&self) -> bool {
        let processor = self.processor.as_ref();
        self.path_tracer.as_ref().is_some_and(Live::is_cleaning)
            || processor.is_some_and(ProcessorTracer::is_cleaning)
    }

    /// What went wrong while path tracing. Each problem is only told once.
    pub fn take_problem(&mut self) -> Option<String> {
        match &mut self.processor {
            Some(processor) => processor.take_problem(),
            None => self.path_tracer.as_mut()?.problem.take(),
        }
    }

    fn is_tracing(&self) -> bool {
        self.path_tracer.is_some() || self.processor.is_some()
    }

    fn viewport_size(&self) -> UVec2 {
        let texture = self.viewport.texture();
        UVec2::new(texture.width(), texture.height())
    }

    /// Shows one frame, with a viewport of `size` pixels. Returns false if there was nothing to
    /// draw to. With `path_trace`, light is followed through the scene. Without a `size`, something
    /// else is where the viewport is: the scene is not drawn, and stays as it was. With `rests`, it is
    /// only drawn until it looks finished, and again when something changes.
    pub fn show(
        &mut self,
        frame: &Frame,
        mut interface: Picture,
        size: Option<UVec2>,
        path_trace: Option<PathSettings>,
        rests: bool,
    ) -> bool {
        self.is_resting = false;
        self.scene_is_hidden = size.is_none();
        self.follow_mouse_closely(self.scene_is_hidden && !self.is_tracing_still());
        let size = size.map_or_else(
            || self.viewport_size(),
            |size| size.clamp(UVec2::ONE, UVec2::splat(self.largest_texture())),
        );
        let tracing = self.is_tracing_still();
        let other_size = size != self.viewport_size() && !tracing;
        let now = Instant::now();
        self.settling.next_frame(now);
        if !other_size {
            self.settling.since = None;
        }
        self.changes_size = other_size && !self.settling.is_over(size, now);
        if other_size && !self.changes_size {
            self.settling.changed = Some(now);
            let format = self.usual_format;
            self.viewport =
                create_shown(&self.gpu.device, &mut self.painter, VIEWPORT, format, size);
            if let Some(bright) = &mut self.bright {
                *bright = Bright::new(&self.gpu.device, size, bright.screen);
            }
            self.renderer.resize(size);
            self.rest = Rest::default();
        }
        if !rests {
            self.rest = Rest::default();
        }
        // Otherwise a picture needs the path tracer, or what it has so far stays for later.
        if !tracing && !self.scene_is_hidden {
            if let Err(error) = self.choose_tracer(path_trace) {
                log::warn!("could not start path tracing: {error}");
            }
            if self.path_tracer.is_none() && self.processor.is_none() {
                self.keep(Keeping::of(&frame.settings));
            }
        }
        if self.still.is_none() {
            self.painter.forget(STILL);
        }
        self.renderer.keeps_whole_images = self.path_tracer.is_some();
        let device = &self.gpu.device;
        let textures = &mut interface.textures;
        let has_new_textures = !textures.is_empty();
        self.painter
            .update_textures(device, &self.gpu.queue, textures);
        let paths = path_trace.unwrap_or_default();
        // Moving the mouse over things that don't react to it changes nothing.
        let is_finished = rests
            && !self.changes_size
            && self.still.is_none()
            && (self.scene_is_hidden || !self.is_tracing() && !self.rest.needs(frame));
        let is_same = !has_new_textures
            && self.presented.as_ref().is_some_and(|(last, since)| {
                since.elapsed() < LONGEST_SHOWN && interface.looks_like(last)
            });
        self.was_skipped = is_finished && is_same;
        if self.was_skipped {
            self.is_resting = true;
            return true;
        }
        let shown = self.show_picture(frame, &interface, paths, rests);
        self.painter.free_textures(&mut interface.textures);
        self.presented = (shown && rests).then(|| (interface, Instant::now()));
        shown
    }

    /// What to draw the window to, and whether it has to be set up again after that. `None` if it
    /// can't be drawn now.
    fn next_output(&mut self) -> Option<(wgpu::SurfaceTexture, bool)> {
        self.is_hidden = false;
        match self.surface.get_current_texture() {
            Current::Success(output) => return Some((output, false)),
            Current::Suboptimal(output) => return Some((output, true)),
            Current::Outdated => self.resize(self.window.inner_size()),
            Current::Lost => {
                self.surface = self
                    .gpu
                    .instance
                    .create_surface(self.window.clone())
                    .expect("could not recreate the drawing surface");
                self.surface.configure(&self.gpu.device, &self.config);
            }
            Current::Occluded => self.is_hidden = true,
            Current::Timeout | Current::Validation => {}
        }
        None
    }

    /// Draws the interface, with the viewport in it, and shows it in the window.
    fn present(&mut self, output: wgpu::SurfaceTexture, interface: &Picture) {
        let view = output.texture.create_view(&Default::default());
        let size = UVec2::new(self.config.width, self.config.height);
        let (device, queue) = (&self.gpu.device, &self.gpu.queue);
        let white = self.bright.as_ref().map_or(1.0, |one| one.screen.page);
        self.painter
            .draw(device, queue, &view, size, interface, white);
        self.window.pre_present_notify();
        queue.present(output);
    }

    fn show_picture(
        &mut self,
        frame: &Frame,
        interface: &Picture,
        paths: PathSettings,
        rests: bool,
    ) -> bool {
        let Some((output, mut reconfigure)) = self.next_output() else {
            return false;
        };
        self.shown_frames = 1;
        let mut moves = false;
        let wanted = self.renderer.shown_for_each(frame.settings);
        // Pictures that are made up, or come from the processor, are never brighter. Next to them, the
        // drawn ones would flicker.
        let makes_up = wanted > 1 && !rests && self.path_tracer.is_none();
        let bright = (self.bright.as_ref())
            .filter(|_| self.processor.is_none() && !makes_up)
            .map(|bright| (bright.picture.clone(), bright.screen.white));
        let (picture, white) = bright.unzip();
        let white = white.unwrap_or(1.0);
        self.renderer
            .show_brighter(&self.viewport, picture.as_ref(), white);
        let mut is_drawn = false;
        match (&mut self.path_tracer, &mut self.processor) {
            // The graphics card has enough to do.
            _ if matches!(self.still, Some(Job::Tracing(_))) => {}
            _ if self.scene_is_hidden => self.is_resting = rests,
            _ if self.changes_size => {}
            (_, Some(processor)) => {
                let Renderer { scene, marks, .. } = &mut self.renderer;
                processor.draw(&self.gpu, scene, marks, &self.viewport, frame, paths);
            }
            (Some(path_tracer), _) => {
                path_tracer.draw(&self.gpu, &mut self.renderer, &self.viewport, frame, paths);
                // A finished picture isn't drawn again by itself.
                is_drawn = self.bright.as_ref().is_some_and(|one| one.is_current)
                    || path_tracer.show_again(&self.gpu, &self.renderer, &self.viewport);
            }
            _ if !self.rest.needs(frame) => self.is_resting = true,
            _ => {
                self.rest.drawn(frame);
                self.renderer.takes_time = true;
                let profiler = self.timer.as_mut().and_then(FrameTimer::profiler);
                self.renderer.draw(&self.viewport, frame, profiler);
                self.renderer.takes_time = false;
                is_drawn = true;
                // A static picture is only drawn until it is finished.
                moves = !rests;
                if let Some(timer) = &mut self.timer {
                    timer.start_reading(&self.gpu);
                }
            }
        }
        if let Some(bright) = self.bright.as_mut().filter(|_| picture.is_some()) {
            bright.is_filled |= is_drawn;
            bright.is_current |= is_drawn;
        }
        let shows = (self.bright.as_ref()).is_some_and(|one| picture.is_some() && one.is_filled);
        if self.bright.as_ref().is_some_and(|one| one.is_shown) != shows {
            self.show_viewport(shows);
        }
        let mut output = Some(output);
        if moves && wanted > 1 {
            let (start, each) = {
                let now = Instant::now();
                let worked = processor_time::of_this_thread();
                (now, self.pace.drawn(now, worked, wanted))
            };
            // Without an event of the mouse since the last frame, that one already shows this.
            let wanted = match self.renderer.stands_still() {
                true => 1,
                false => wanted,
            };
            for index in 1..wanted {
                let made_up = self.renderer.make_up(&self.viewport, index, wanted - 1);
                let Some(made_up) = made_up else {
                    break;
                };
                (self.painter).show_texture(&self.gpu.device, VIEWPORT, made_up);
                // All have to be made, also while the window can't show them.
                let Some(now) = output.take() else {
                    continue;
                };
                self.present(now, interface);
                self.shown_frames += 1;
                let due = start + each * index;
                thread::sleep(due.saturating_duration_since(Instant::now()));
                output = self.next_output().map(|(next, outdated)| {
                    reconfigure |= outdated;
                    next
                });
            }
            let drawn = plain_view(self.viewport.texture());
            (self.painter).show_texture(&self.gpu.device, VIEWPORT, &drawn);
        } else {
            self.pace = Pace::default();
        }
        if let Some(output) = output {
            self.present(output, interface);
        }

        if reconfigure {
            self.resize(self.window.inner_size());
        }
        true
    }
}

/// The threads use libraries that the end of the program takes away.
impl Drop for WindowTarget {
    fn drop(&mut self) {
        self.ending
            .extend(self.processor.take().map(ProcessorTracer::end));
        for thread in self.ending.drain(..) {
            let _ = thread.join();
        }
    }
}

/// The window goes on drawing while clusters are made and images are loaded, and doesn't wait until rays
/// see every character of a crowd bend.
fn keep_going(renderer: &mut Renderer) {
    renderer.builds_in_background = true;
    renderer.loads_in_background = true;
    renderer.bends_in_turns = true;
}

/// The same techniques at a size in percent, without help from earlier frames.
fn plain(mut settings: Settings, scale: u32) -> Settings {
    settings.switch("upscaling", false);
    settings.scale = scale;
    settings
}

/// A texture that the interface shows as `id`. The renderer writes linear colors to it, and the
/// interface reads it as sRGB, like its own pictures.
pub fn create_shown(
    device: &wgpu::Device,
    painter: &mut UiPainter,
    id: egui::TextureId,
    format: wgpu::TextureFormat,
    size: UVec2,
) -> wgpu::TextureView {
    let plain = format.remove_srgb_suffix();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shown in the interface"),
        size: wgpu::Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[plain],
        texture_binding_view_dimension: None,
    });
    painter.show_texture(device, id, &plain_view(&texture));
    texture.create_view(&Default::default())
}

/// For reading the colors of the screen out of a picture from `create_shown`.
fn plain_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        format: Some(texture.format().remove_srgb_suffix()),
        usage: Some(wgpu::TextureUsages::TEXTURE_BINDING),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use glam::Vec3;

    #[test]
    fn a_screen_tells_how_bright_it_gets() {
        let info = |headroom: Option<[f32; 2]>, nits: Option<[f32; 2]>| wgpu::DisplayHdrInfo {
            headroom: headroom.map(|[current, potential]| wgpu::DisplayHeadroom {
                current: Some(current),
                potential: Some(potential),
                ..Default::default()
            }),
            luminance: nits.map(|[most, white]| wgpu::DisplayLuminance {
                max_nits: Some(most),
                sdr_white_nits: Some(white),
                ..Default::default()
            }),
            ..Default::default()
        };
        let screen = |white, page| Some(Screen { white, page });
        assert_eq!(Screen::of(&info(None, None)), None, "nothing is known");
        assert_eq!(Screen::of(&info(Some([1.0, 1.0]), None)), None);
        // A Mac before and after it made room for more.
        assert_eq!(Screen::of(&info(Some([1.0, 2.0]), None)), screen(1.0, 1.0));
        assert_eq!(Screen::of(&info(Some([2.0, 2.0]), None)), screen(2.0, 1.0));
        assert_eq!(
            Screen::of(&info(Some([16.0, 16.0]), None)),
            screen(8.0, 1.0)
        );
        assert_eq!(
            Screen::of(&info(None, Some([1000.0, 200.0]))),
            screen(5.0, 2.5)
        );
        assert_eq!(Screen::of(&info(None, Some([200.0, 200.0]))), None);
    }

    #[test]
    fn made_up_pictures_come_evenly() {
        let mut pace = Pace::default();
        let start = Instant::now();
        let at = |milliseconds| start + Duration::from_millis(milliseconds);
        assert_eq!(pace.drawn(at(0), None, 4), Duration::ZERO);
        for frame in 1..50 {
            let each = pace.drawn(at(40 * frame), None, 4);
            assert!(each.abs_diff(Duration::from_millis(9)) < Duration::from_micros(50));
        }
        // After a pause, it is not known how long the next one takes.
        assert_eq!(pace.drawn(at(9000), None, 4), Duration::ZERO);
    }

    /// Plays frames where the processor works for 8 milliseconds and the graphics card for `card`.
    /// Returns how long each takes in the end, and how much of it was spent on waiting for the pace.
    fn paced(card: f32, shown: u32) -> [f32; 2] {
        let mut pace = Pace::default();
        let start = Instant::now();
        let (mut now, mut worked, mut took, mut slept) = (0.0, 0.0, 0.0, 0.0);
        let time = |milliseconds: f32| Duration::from_secs_f32(milliseconds / 1000.0);
        for _ in 0..300 {
            let each = pace.drawn(start + time(now), Some(time(worked)), shown);
            slept = each.as_secs_f32() * 1000.0 * (shown - 1) as f32;
            took = card.max(8.0 + slept);
            (now, worked) = (now + took, worked + 8.0);
        }
        [took, slept]
    }

    #[test]
    fn made_up_pictures_dont_slow_down_what_is_drawn() {
        for shown in [2, 4, 6] {
            let [took, _] = paced(5.0, shown);
            assert!(took < 8.5, "the processor is the limit: {took} ms");
            let [took, slept] = paced(40.0, shown);
            assert!(took < 40.1, "the graphics card is the limit: {took} ms");
            assert!(slept > 17.0, "they don't come evenly: {slept} ms");
        }
    }

    #[test]
    fn a_slow_viewport_waits_until_its_size_stays_the_same() {
        let mut settling = Settling::default();
        let start = Instant::now();
        let at = |part: u32| start + Settling::TIME * part / 4;
        assert!(settling.is_over(UVec2::new(5, 5), at(0)), "it may be quick");
        settling.changed = Some(at(0));
        settling.next_frame(at(0) + Settling::SLOW * 2);
        assert!(!settling.is_over(UVec2::new(10, 10), at(0)));
        assert!(!settling.is_over(UVec2::new(20, 10), at(3)));
        assert!(!settling.is_over(UVec2::new(20, 10), at(6)));
        assert!(settling.is_over(UVec2::new(20, 10), at(7)));
    }

    #[test]
    fn a_static_picture_is_drawn_until_it_is_finished() {
        let mut frame = Frame {
            camera: Camera::new(Vec3::ONE, Vec3::ZERO),
            time: 0.0,
            settings: Settings::default(),
            grid: false,
        };
        let mut rest = Rest::default();
        for _ in 0..Rest::FRAMES {
            assert!(rest.needs(&frame));
            rest.drawn(&frame);
        }
        assert!(rest.needs(&frame), "it was too quick for what takes time");
        rest.since = Instant::now().checked_sub(Rest::TIME);
        assert!(!rest.needs(&frame));
        frame.settings.switch("gtao", false);
        assert!(rest.needs(&frame));
        rest.drawn(&frame);
        assert!(rest.needs(&frame), "it starts from the beginning");
    }
}
