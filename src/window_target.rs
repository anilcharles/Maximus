//! Shows frames in a window.

use std::sync::Arc;

use glam::UVec2;
use wgpu::CurrentSurfaceTexture as Current;
use winit::{dpi::PhysicalSize, window::Window};

use crate::{
    gpu::Gpu,
    renderer::{Frame, Renderer},
    scene::Scene,
};

pub struct WindowTarget {
    window: Arc<Window>,
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    pub renderer: Renderer,
}

impl WindowTarget {
    pub async fn new(window: Arc<Window>, scene: Scene) -> Self {
        let instance = Gpu::instance();
        let surface = instance
            .create_surface(window.clone())
            .expect("could not create a drawing surface");
        let gpu = Gpu::new(instance, Some(&surface), false).await;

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

        Self {
            renderer: Renderer::new(
                &gpu,
                scene,
                config.format,
                UVec2::new(config.width, config.height),
            ),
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
        self.renderer.resize(UVec2::new(size.width, size.height));
    }

    /// Shows one frame. Returns false if there was nothing to draw to.
    pub fn show(&mut self, frame: &Frame) -> bool {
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

        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        let view = output.texture.create_view(&Default::default());
        self.renderer.draw(&mut encoder, &view, frame, None);
        self.gpu.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        self.gpu.queue.present(output);

        if reconfigure {
            self.resize(self.window.inner_size());
        }
        true
    }
}
