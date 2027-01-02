//! Draws the editor's interface with `wgpu`.
//!
//! `egui` decides what the interface looks like and gives triangles. Its own `egui-wgpu` needs an older
//! `wgpu` than the engine uses.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use egui::{
    ClippedPrimitive, ColorImage, ImageData, TextureId,
    epaint::{ImageDelta, Primitive, textures::TexturesDelta},
};
use glam::UVec2;
use wgpu::{BufferUsages, TextureUsages};

use crate::{gfx, upscaler::Sent};

/// An interface that is ready to be drawn.
pub struct Picture {
    pub primitives: Vec<ClippedPrimitive>,
    pub textures: TexturesDelta,
    pub pixels_per_point: f32,
}

impl Picture {
    /// True if both look the same, as long as no texture changed.
    pub fn looks_like(&self, other: &Self) -> bool {
        let same = |a: &ClippedPrimitive, b: &ClippedPrimitive| {
            let meshes = (&a.primitive, &b.primitive);
            let (Primitive::Mesh(a_mesh), Primitive::Mesh(b_mesh)) = meshes else {
                return false;
            };
            a.clip_rect == b.clip_rect && a_mesh == b_mesh
        };
        self.pixels_per_point == other.pixels_per_point
            && self.primitives.len() == other.primitives.len()
            && (self.primitives.iter().zip(&other.primitives)).all(|(a, b)| same(a, b))
    }
}

/// Must match the inputs of `vs_main` in ui.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position: [f32; 2],
    uv: [f32; 2],
    color: [u8; 4],
}

/// Triangles that share a texture and a part of the window.
struct Batch {
    texture: TextureId,
    /// Left, top, width and height in pixels.
    clip: [u32; 4],
    indices: std::ops::Range<u32>,
}

/// Of windows and pictures that can be brighter than the white of a page. They are linear.
pub const BRIGHT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Draws what egui made. All of a frame is in one buffer for the vertices and one for the indices.
pub struct UiPainter {
    /// For a usual window, then for one that gets brighter than the white of a page, and for pictures in
    /// that which do, too.
    pipelines: [wgpu::RenderPipeline; 3],
    layout: wgpu::BindGroupLayout,
    white: wgpu::Buffer,
    sampler: wgpu::Sampler,
    textures: HashMap<TextureId, (wgpu::Texture, wgpu::BindGroup)>,
    /// What the interface gave, which it does only once.
    images: Images,
    /// Every frame ends with the interface.
    pub sent: Sent,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
}

/// The pictures of the interface itself, such as its letters.
pub type Images = HashMap<TextureId, ColorImage>;

impl UiPainter {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = &gfx::shader(device, "interface", include_str!("shaders/ui.wgsl"));
        let kinds = [
            (
                1,
                gfx::texture_kind(wgpu::TextureSampleType::Float { filterable: true }),
            ),
            (
                2,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            ),
            (3, gfx::buffer_kind(wgpu::BufferBindingType::Uniform)),
        ];
        let layout = gfx::fragment_layout(device, &kinds);
        let pipelines = [
            pipeline(device, module, &layout, "fs_main", format),
            pipeline(device, module, &layout, "fs_main", BRIGHT_FORMAT),
            pipeline(device, module, &layout, "fs_bright", BRIGHT_FORMAT),
        ];
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("interface"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            pipelines,
            layout,
            white: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("white of the interface"),
                size: 16,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sampler,
            textures: HashMap::new(),
            images: Images::new(),
            sent: Sent::default(),
            vertices: room(device, BufferUsages::VERTEX, 64 * 1024),
            indices: room(device, BufferUsages::INDEX, 64 * 1024),
        }
    }

    /// Takes over the new textures. They come only once, so this is needed even for a frame
    /// that can't be shown.
    pub fn update_textures(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        textures: &mut TexturesDelta,
    ) {
        for (id, deltas) in textures.set.drain() {
            for delta in deltas {
                self.update_texture(device, queue, id, &delta);
                let ImageData::Color(image) = delta.image;
                match (delta.pos, self.images.get_mut(&id)) {
                    (Some(at), Some(whole)) => put(whole, at, &image),
                    (Some(_), None) => {}
                    (None, _) => drop(self.images.insert(id, (*image).clone())),
                }
            }
        }
    }

    /// For a painter on another device, which knows nothing yet.
    pub fn take_images(&mut self) -> Images {
        std::mem::take(&mut self.images)
    }

    pub fn put_images(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, images: Images) {
        for (id, image) in &images {
            let whole = ImageDelta::full(image.clone(), Default::default());
            self.update_texture(device, queue, *id, &whole);
        }
        self.images = images;
    }

    /// Lets the interface show `view` as `id`.
    pub fn show_texture(&mut self, device: &wgpu::Device, id: TextureId, view: &wgpu::TextureView) {
        let bindings = self.bind(device, view);
        self.textures.insert(id, (view.texture().clone(), bindings));
    }

    /// The opposite of `show_texture`.
    pub fn forget(&mut self, id: TextureId) {
        self.textures.remove(&id);
    }

    fn bind(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        gfx::bind(
            device,
            &self.layout,
            &[
                (1, gfx::view(view)),
                (2, wgpu::BindingResource::Sampler(&self.sampler)),
                (3, self.white.as_entire_binding()),
            ],
        )
    }

    /// Forgets the textures that no later frame uses.
    pub fn free_textures(&mut self, textures: &mut TexturesDelta) {
        for id in textures.free.drain() {
            self.textures.remove(&id);
            self.images.remove(&id);
        }
    }

    fn update_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: TextureId,
        delta: &ImageDelta,
    ) {
        let ImageData::Color(image) = &delta.image;
        let [width, height] = image.resolution().map(|side| side as u32);
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        if delta.pos.is_none() {
            let view = gfx::texture(
                device,
                "interface",
                (width, height),
                wgpu::TextureFormat::Rgba8Unorm,
                TextureUsages::COPY_DST,
            );
            self.show_texture(device, id, &view);
        }
        let Some((texture, _)) = self.textures.get(&id) else {
            return;
        };
        let [x, y] = delta.pos.unwrap_or_default().map(|side| side as u32);
        let pixels: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: None,
            },
            size,
        );
    }

    /// Draws the interface to `output`, over an empty window. `white` is what the window calls the white of
    /// a page.
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output: &wgpu::TextureView,
        size: UVec2,
        picture: &Picture,
        white: f32,
    ) {
        let (vertices, indices, batches) = triangles(picture, size);
        upload(device, queue, &mut self.vertices, &vertices);
        upload(device, queue, &mut self.indices, &indices);
        queue.write_buffer(&self.white, 0, bytemuck::bytes_of(&[white; 4]));
        let is_bright = output.texture().format() == BRIGHT_FORMAT;
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("interface"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        for batch in batches {
            let Some((texture, bindings)) = self.textures.get(&batch.texture) else {
                continue;
            };
            pass.set_pipeline(match (is_bright, texture.format() == BRIGHT_FORMAT) {
                (false, _) => &self.pipelines[0],
                (true, false) => &self.pipelines[1],
                (true, true) => &self.pipelines[2],
            });
            let [x, y, width, height] = batch.clip;
            pass.set_scissor_rect(x, y, width, height);
            pass.set_bind_group(0, bindings, &[]);
            pass.draw_indexed(batch.indices, 0, 0..1);
        }
        drop(pass);
        queue.submit(
            [encoder.finish()]
                .into_iter()
                .chain(self.sent.watch(device)),
        );
    }
}

/// Changes a part of `whole`.
fn put(whole: &mut ColorImage, [x, y]: [usize; 2], part: &ColorImage) {
    let ([width, height], [across, _]) = (part.resolution(), whole.resolution());
    for row in 0..height {
        let from = (y + row) * across + x;
        whole.pixels_mut()[from..from + width]
            .copy_from_slice(&part.pixels()[row * width..(row + 1) * width]);
    }
}

fn pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    layout: &wgpu::BindGroupLayout,
    entry: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("interface"),
        layout: Some(&gfx::pipeline_layout(device, layout)),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4
                ],
            })],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Puts everything in one list of vertices and one of indices.
fn triangles(picture: &Picture, size: UVec2) -> (Vec<Vertex>, Vec<u32>, Vec<Batch>) {
    let (mut vertices, mut indices, mut batches) = (Vec::new(), Vec::new(), Vec::new());
    let scale = picture.pixels_per_point;
    let points = size.as_vec2() / scale;
    for ClippedPrimitive {
        clip_rect,
        primitive,
    } in &picture.primitives
    {
        // The editor uses no other kind.
        let Primitive::Mesh(mesh) = primitive else {
            continue;
        };
        let pixel = |point: f32, end: u32| ((point * scale).round().max(0.0) as u32).min(end);
        let (left, right) = (
            pixel(clip_rect.min.x, size.x),
            pixel(clip_rect.max.x, size.x),
        );
        let (top, bottom) = (
            pixel(clip_rect.min.y, size.y),
            pixel(clip_rect.max.y, size.y),
        );
        if left >= right || top >= bottom || mesh.indices.is_empty() {
            continue;
        }
        let (first_vertex, first_index) = (vertices.len() as u32, indices.len() as u32);
        vertices.extend(mesh.vertices.iter().map(|vertex| Vertex {
            position: [
                vertex.pos.x / points.x * 2.0 - 1.0,
                1.0 - vertex.pos.y / points.y * 2.0,
            ],
            uv: vertex.uv.into(),
            color: vertex.color.to_array(),
        }));
        indices.extend(mesh.indices.iter().map(|index| first_vertex + index));
        batches.push(Batch {
            texture: mesh.texture_id,
            clip: [left, top, right - left, bottom - top],
            indices: first_index..indices.len() as u32,
        });
    }
    (vertices, indices, batches)
}

fn room(device: &wgpu::Device, usage: BufferUsages, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("interface"),
        size,
        usage: usage | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Writes `data`, and only makes a new buffer if it doesn't fit.
fn upload<T: Pod>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    buffer: &mut wgpu::Buffer,
    data: &[T],
) {
    let bytes: &[u8] = bytemuck::cast_slice(data);
    if bytes.len() as u64 > buffer.size() {
        let size = (bytes.len() as u64).next_power_of_two();
        *buffer = room(device, buffer.usage() - BufferUsages::COPY_DST, size);
    }
    queue.write_buffer(buffer, 0, bytes);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Color32;
    use crate::gpu::Gpu;

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_bright_window_shows_the_interface_as_usual_and_pictures_brighter() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
        let (device, queue) = (&gpu.device, &gpu.queue);
        let mut painter = UiPainter::new(device, wgpu::TextureFormat::Rgba8UnormSrgb);
        let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC;
        let texture = |format| gfx::texture(device, "test", (8, 8), format, usage);
        let fill = |view: &wgpu::TextureView, value| {
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: value,
                            g: value,
                            b: value,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            queue.submit([encoder.finish()]);
        };
        let window = texture(BRIGHT_FORMAT);
        let mut shown = |format, value, tint| {
            let source = texture(format);
            fill(&source, value);
            let id = TextureId::User(1);
            painter.show_texture(device, id, &source);
            let mut mesh = egui::Mesh::with_texture(id);
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(8.0, 8.0));
            let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            mesh.add_rect_with_uv(rect, whole, tint);
            let picture = Picture {
                primitives: vec![ClippedPrimitive {
                    clip_rect: rect,
                    primitive: Primitive::Mesh(mesh),
                }],
                textures: Default::default(),
                pixels_per_point: 1.0,
            };
            painter.draw(device, queue, &window, UVec2::splat(8), &picture, 2.5);
            let size = UVec2::ONE;
            let bytes =
                crate::picture::Picture::read_rows(&gpu, window.texture(), UVec2::splat(4), size);
            let bytes = bytes.unwrap().1;
            half::f16::from_le_bytes([bytes[0], bytes[1]]).to_f32()
        };
        let white = egui::Color32::WHITE;
        let plain = wgpu::TextureFormat::Rgba8Unorm;
        // A page is as white as on every other window, and a middle gray as gray.
        assert!((shown(plain, 1.0, white) - 2.5).abs() < 0.01);
        assert!((shown(plain, 0.5, white) - 2.5 * 0.214).abs() < 0.01);
        assert!((shown(BRIGHT_FORMAT, 4.0, white) - 10.0).abs() < 0.02);
        let gray = egui::Color32::from_gray(128);
        assert!((shown(BRIGHT_FORMAT, 4.0, gray) - 10.0 * 0.2158).abs() < 0.03);
    }

    #[test]
    fn a_part_of_an_image_changes_only_that_part() {
        let mut whole = ColorImage::filled([4, 3], Color32::BLACK);
        put(
            &mut whole,
            [1, 1],
            &ColorImage::filled([2, 2], Color32::WHITE),
        );
        let white: Vec<_> = (0..12)
            .filter(|place| whole.pixels()[*place] == Color32::WHITE)
            .collect();
        assert_eq!(white, [5, 6, 9, 10]);
    }
}
