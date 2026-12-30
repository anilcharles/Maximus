//! Shows the editor in a window, with the scene in its viewport. Also draws pictures of a scene for
//! AI tools, without the window.

use std::{error::Error, sync::Arc};

use glam::UVec2;
use wgpu::CurrentSurfaceTexture as Current;
use winit::{dpi::PhysicalSize, window::Window};

use crate::{
    gpu::Gpu,
    material_preview::{Order, Previews},
    path_settings::PathSettings,
    picture::{self, Canvas},
    reference::{Live, Reference},
    renderer::{Frame, Renderer},
    scene::Scene,
    ui_painter::{Picture, UiPainter},
};

pub struct WindowTarget {
    window: Arc<Window>,
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    pub renderer: Renderer,
    /// Draws the viewport instead of the renderer while path tracing.
    path_tracer: Option<Live>,
    painter: UiPainter,
    /// What the renderer draws to, and the interface shows as `VIEWPORT`.
    viewport: wgpu::TextureView,
    previews: Previews,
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
        Self {
            renderer: Renderer::new(&gpu, scene, config.format, size),
            viewport: create_shown(&gpu.device, &mut painter, VIEWPORT, config.format, size),
            previews: Previews::default(),
            path_tracer: None,
            painter,
            window,
            gpu,
            surface,
            config,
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

    /// Draws what is new about the materials, for the next frame of the interface.
    pub fn draw_previews(&mut self, order: Order) {
        let format = self.config.format;
        (self.previews).draw(&self.gpu, &mut self.painter, format, order);
    }

    /// Changes to another scene, or an edited version of this one.
    pub fn set_scene(&mut self, scene: Scene, time: f32) {
        match self.renderer.edit(scene, time) {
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

    /// False if this computer can't trace rays, or can't time how long that takes.
    pub fn can_path_trace(&self) -> bool {
        Live::is_possible(&self.gpu)
    }

    /// How many samples the picture has, and how many it will get. `None` if not path tracing.
    pub fn path_samples(&self) -> Option<(u32, u32)> {
        self.path_tracer.as_ref().map(Live::samples)
    }

    /// Draws a scene to a picture instead of the window, and waits until it is done. With
    /// `paths`, light is followed through the scene, without the denoiser.
    pub fn picture(
        &self,
        scene: Scene,
        frame: &Frame,
        size: UVec2,
        paths: Option<PathSettings>,
    ) -> Result<picture::Picture, Box<dyn Error>> {
        let gpu = &self.gpu;
        let mut renderer = Renderer::new(gpu, scene, picture::FORMAT, size);
        let canvas = Canvas::new(gpu, size);
        if let Some(paths) = paths {
            let frame = Frame {
                settings: frame.settings.path_traced(),
                grid: false,
                ..*frame
            };
            renderer.fit(frame.settings);
            let mut path_tracer = Reference::new(gpu, &renderer)?;
            path_tracer.set(gpu, paths);
            path_tracer.draw(gpu, &mut renderer, &canvas.view, &frame, paths.samples)?;
        } else {
            // Upscaling gets sharper with every frame.
            let upscales = frame.settings.has("upscaling") && renderer.can_upscale();
            for _ in 0..if upscales { 32 } else { 1 } {
                renderer.draw(&canvas.view, frame, None);
                gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
            }
        }
        canvas.read(gpu)
    }

    fn viewport_size(&self) -> UVec2 {
        let texture = self.viewport.texture();
        UVec2::new(texture.width(), texture.height())
    }

    /// Shows one frame, with a viewport of `size` pixels. Returns false if there was nothing to
    /// draw to. With `path_trace`, light is followed through the scene.
    pub fn show(
        &mut self,
        frame: &Frame,
        mut interface: Picture,
        size: UVec2,
        path_trace: Option<PathSettings>,
    ) -> bool {
        let device = &self.gpu.device;
        let size = size.clamp(UVec2::ONE, UVec2::splat(self.largest_texture()));
        if size != self.viewport_size() {
            self.viewport = create_shown(
                device,
                &mut self.painter,
                VIEWPORT,
                self.config.format,
                size,
            );
            self.renderer.resize(size);
        }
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
        let shown = self.show_picture(frame, &interface, path_trace.unwrap_or_default());
        self.painter.free_textures(&mut interface.textures);
        shown
    }

    fn show_picture(&mut self, frame: &Frame, interface: &Picture, paths: PathSettings) -> bool {
        let (output, reconfigure) = match self.surface.get_current_texture() {
            Current::Success(output) => (output, false),
            Current::Suboptimal(output) => (output, true),
            Current::Outdated => {
                self.resize(self.window.inner_size());
                return false;
            }
            Current::Lost => {
                self.surface = self
                    .gpu
                    .instance
                    .create_surface(self.window.clone())
                    .expect("could not recreate the drawing surface");
                self.surface.configure(&self.gpu.device, &self.config);
                return false;
            }
            Current::Timeout | Current::Occluded | Current::Validation => return false,
        };

        let view = output.texture.create_view(&Default::default());
        match &mut self.path_tracer {
            Some(path_tracer) => {
                path_tracer.draw(&self.gpu, &mut self.renderer, &self.viewport, frame, paths);
            }
            None => self.renderer.draw(&self.viewport, frame, None),
        }
        let size = UVec2::new(self.config.width, self.config.height);
        let (device, queue) = (&self.gpu.device, &self.gpu.queue);
        self.painter.draw(device, queue, &view, size, interface);
        self.window.pre_present_notify();
        self.gpu.queue.present(output);

        if reconfigure {
            self.resize(self.window.inner_size());
        }
        true
    }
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
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[plain],
        texture_binding_view_dimension: None,
    });
    let shown = texture.create_view(&wgpu::TextureViewDescriptor {
        format: Some(plain),
        usage: Some(wgpu::TextureUsages::TEXTURE_BINDING),
        ..Default::default()
    });
    painter.show_texture(device, id, &shown);
    texture.create_view(&Default::default())
}
