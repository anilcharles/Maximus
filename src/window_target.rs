//! Shows the editor or a game in a window, with the scene in its viewport.

use std::{path::Path, sync::Arc, time::Instant};

use glam::UVec2;
use wgpu::CurrentSurfaceTexture as Current;
use winit::{dpi::PhysicalSize, window::Window};

use crate::{
    frame_timer::FrameTimer,
    gpu::Gpu,
    path_settings::PathSettings,
    profiler::Profiler,
    reference::Live,
    renderer::{Frame, Renderer},
    scene::Scene,
    simulation::Simulation,
    ui_painter::{Picture, UiPainter},
};

pub struct WindowTarget {
    window: Arc<Window>,
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    pub renderer: Renderer,
    /// The world that the renderer draws a copy of.
    simulation: Simulation,
    /// Draws the viewport instead of the renderer while path tracing.
    path_tracer: Option<Live>,
    painter: UiPainter,
    /// What the renderer draws to, and the interface shows as `VIEWPORT`.
    viewport: wgpu::TextureView,
    timer: Option<FrameTimer>,
}

pub const VIEWPORT: egui::TextureId = egui::TextureId::User(0);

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
        Live::get_ready(&gpu);
        Self {
            simulation: Simulation::new(&scene, 0.0),
            renderer: Renderer::new(&gpu, scene, config.format, size),
            viewport: create_viewport(&gpu.device, &mut painter, config.format, size),
            path_tracer: None,
            timer: None,
            painter,
            window,
            gpu,
            surface,
            config,
        }
    }

    /// Writes the times of every frame from now on to a file.
    pub fn log_frames(&mut self, file: &Path) -> Result<(), String> {
        self.timer = Some(FrameTimer::new(&self.gpu, Some(file), false)?);
        Ok(())
    }

    /// Call at the end, so that the times of the last frames are in the file as well.
    pub fn finish_log(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.finish(&self.gpu);
        }
    }

    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        // A minimized window reports a size of zero, which cannot be drawn to.
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.config.width = size.width;
        self.config.height = size.height;
        self.surface.configure(&self.gpu.device, &self.config);
    }

    /// The largest width and height a texture can have.
    pub fn largest_texture(&self) -> u32 {
        self.gpu.device.limits().max_texture_dimension_2d
    }

    /// The most bytes that shaders can read from one buffer.
    pub fn largest_buffer(&self) -> u64 {
        self.gpu.largest_buffer()
    }

    /// Changes to another scene, or an edited version of this one.
    pub fn set_scene(&mut self, scene: Scene, time: f32) {
        self.simulation = Simulation::new(&scene, time);
        match self.renderer.edit(scene) {
            Ok(edit) => {
                if let Some(path_tracer) = &mut self.path_tracer {
                    path_tracer.scene_changed(&self.gpu, &self.renderer, edit);
                }
            }
            Err(scene) => {
                let size = self.viewport_size();
                self.renderer = Renderer::new(&self.gpu, *scene, self.config.format, size);
                self.path_tracer = None;
            }
        }
    }

    /// Gives this world to be shown and takes the one from before. A game keeps its world, and only
    /// lends it for each frame.
    pub fn swap_world(&mut self, world: &mut Simulation) {
        std::mem::swap(&mut self.simulation, world);
    }

    /// False if this computer can't trace rays, or can't time how long that takes.
    pub fn can_path_trace(&self) -> bool {
        Live::is_possible(&self.gpu)
    }

    /// How many samples the picture has, and how many it will get. `None` if not path tracing.
    pub fn path_samples(&self) -> Option<(u32, u32)> {
        self.path_tracer.as_ref().map(Live::samples)
    }

    fn viewport_size(&self) -> UVec2 {
        let texture = self.viewport.texture();
        UVec2::new(texture.width(), texture.height())
    }

    /// Shows one frame, with a viewport of `size` pixels. Returns false if there was nothing to
    /// draw to. With `path_trace`, light is followed through the scene. The work on the frame
    /// started at `start`.
    pub fn show(
        &mut self,
        start: Instant,
        frame: &Frame,
        mut interface: Picture,
        size: UVec2,
        path_trace: Option<PathSettings>,
    ) -> bool {
        let device = &self.gpu.device;
        let size = size.clamp(UVec2::ONE, UVec2::splat(self.largest_texture()));
        if size != self.viewport_size() {
            self.viewport = create_viewport(device, &mut self.painter, self.config.format, size);
            self.renderer.resize(size);
        }
        self.simulation.update(frame.time);
        if path_trace.is_none() || !self.can_path_trace() {
            self.path_tracer = None;
        } else if self.path_tracer.is_none() {
            self.path_tracer = Live::new(&self.gpu, &self.renderer)
                .inspect_err(|error| log::warn!("could not start path tracing: {error}"))
                .ok();
        }
        let device = &self.gpu.device;
        let textures = &mut interface.textures;
        self.painter
            .update_textures(device, &self.gpu.queue, textures);
        let paths = path_trace.unwrap_or_default();
        let mut shown = false;
        match self.timer.take() {
            Some(mut timer) => {
                let gpu = self.gpu.clone();
                timer.frame(&gpu, start, |profiler| {
                    let waited;
                    (shown, waited) = self.show_picture(frame, &interface, paths, profiler);
                    waited
                });
                self.timer = Some(timer);
            }
            None => (shown, _) = self.show_picture(frame, &interface, paths, None),
        }
        self.painter.free_textures(&mut interface.textures);
        shown
    }

    /// Returns whether something was shown, and how many milliseconds were spent waiting for the
    /// screen to be ready for it.
    fn show_picture(
        &mut self,
        frame: &Frame,
        interface: &Picture,
        paths: PathSettings,
        profiler: Option<&mut Profiler>,
    ) -> (bool, f64) {
        let start = Instant::now();
        let texture = self.surface.get_current_texture();
        let waited = start.elapsed().as_secs_f64() * 1000.0;
        let (output, reconfigure) = match texture {
            Current::Success(output) => (output, false),
            Current::Suboptimal(output) => (output, true),
            Current::Outdated => {
                self.resize(self.window.inner_size());
                return (false, waited);
            }
            Current::Lost => {
                self.surface = self
                    .gpu
                    .instance
                    .create_surface(self.window.clone())
                    .expect("could not recreate the drawing surface");
                self.surface.configure(&self.gpu.device, &self.config);
                return (false, waited);
            }
            Current::Timeout | Current::Occluded | Current::Validation => return (false, waited),
        };

        let view = output.texture.create_view(&Default::default());
        let snapshot = self.simulation.snapshot();
        match &mut self.path_tracer {
            Some(path_tracer) => {
                path_tracer.draw(
                    &self.gpu,
                    &mut self.renderer,
                    &self.viewport,
                    frame,
                    snapshot,
                    paths,
                );
            }
            None => self
                .renderer
                .draw(&self.viewport, frame, snapshot, profiler),
        }
        let size = UVec2::new(self.config.width, self.config.height);
        let (device, queue) = (&self.gpu.device, &self.gpu.queue);
        self.painter.draw(device, queue, &view, size, interface);
        self.window.pre_present_notify();
        self.gpu.queue.present(output);

        if reconfigure {
            self.resize(self.window.inner_size());
        }
        (true, waited)
    }
}

/// The renderer writes linear colors to it, and the interface reads it as sRGB, like its own
/// pictures.
pub fn create_viewport(
    device: &wgpu::Device,
    painter: &mut UiPainter,
    format: wgpu::TextureFormat,
    size: UVec2,
) -> wgpu::TextureView {
    let plain = format.remove_srgb_suffix();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("viewport"),
        size: wgpu::Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[plain],
        texture_binding_view_dimension: None,
    });
    let shown = texture.create_view(&wgpu::TextureViewDescriptor {
        format: Some(plain),
        usage: Some(wgpu::TextureUsages::TEXTURE_BINDING),
        ..Default::default()
    });
    painter.show_texture(device, VIEWPORT, &shown);
    texture.create_view(&Default::default())
}
