//! Drawing to a file instead of a window, and comparing the results.

use std::{error::Error, fs, path::Path};

use glam::UVec2;

use crate::gpu::Gpu;

pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// The colors of a picture: red, green and blue for each pixel.
#[derive(PartialEq)]
pub struct Picture {
    size: UVec2,
    rgb: Vec<u8>,
}

#[cfg(test)]
impl Picture {
    /// All of its light, to tell if a picture is darker than another.
    pub fn sum(&self) -> u64 {
        self.rgb.iter().map(|part| u64::from(*part)).sum()
    }

    /// The usual difference between the colors of two pictures, from 0 to 255.
    pub fn difference(&self, other: &Self) -> f32 {
        let squares = (self.rgb.iter().zip(&other.rgb))
            .map(|(a, b)| u64::from(a.abs_diff(*b)).pow(2))
            .sum::<u64>();
        (squares as f64 / self.rgb.len() as f64).sqrt() as f32
    }

    /// The average red, green and blue of an area, whose sides are parts of the picture.
    pub fn average(&self, x: [f32; 2], y: [f32; 2]) -> glam::Vec3 {
        let range = |[from, to]: [f32; 2], side: u32| {
            (from * side as f32) as u32..(to * side as f32) as u32
        };
        let mut sum = glam::Vec4::ZERO;
        for row in range(y, self.size.y) {
            for column in range(x, self.size.x) {
                let at = (row * self.size.x + column) as usize * 3;
                let color = [0, 1, 2].map(|part| f32::from(self.rgb[at + part]));
                sum += glam::Vec3::from(color).extend(1.0);
            }
        }
        sum.truncate() / sum.w
    }
}

/// A texture to draw to, that can be saved as a picture.
pub struct Canvas {
    texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    size: UVec2,
}

impl Canvas {
    pub fn new(gpu: &Gpu, size: UVec2) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("canvas"),
            size: wgpu::Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        Self {
            view: texture.create_view(&Default::default()),
            texture,
            size,
        }
    }

    pub fn read(&self, gpu: &Gpu) -> Result<Picture, Box<dyn Error>> {
        let bytes_per_row = (self.size.x * 4).next_multiple_of(256); // As copies require.
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("picture"),
            size: u64::from(bytes_per_row) * u64::from(self.size.y),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: None,
                },
            },
            self.texture.size(),
        );
        gpu.queue.submit([encoder.finish()]);
        let pixels = gpu.read_buffer(&buffer)?;
        let rgb = pixels
            .chunks(bytes_per_row as usize)
            .flat_map(|row| row[..self.size.x as usize * 4].as_chunks::<4>().0)
            .flat_map(|&[r, g, b, _]| [r, g, b])
            .collect();
        Ok(Picture {
            size: self.size,
            rgb,
        })
    }
}

impl Picture {
    pub fn save(&self, path: &Path) -> Result<(), Box<dyn Error>> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut png = png::Encoder::new(fs::File::create(path)?, self.size.x, self.size.y);
        png.set_color(png::ColorType::Rgb);
        png.set_depth(png::BitDepth::Eight);
        png.write_header()?.write_image_data(&self.rgb)?;
        Ok(())
    }

    #[cfg(feature = "flip")]
    pub fn load(path: &Path) -> Result<Self, Box<dyn Error>> {
        let file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut reader = png::Decoder::new(std::io::BufReader::new(file)).read_info()?;
        let mut rgb = vec![
            0;
            reader
                .output_buffer_size()
                .ok_or("the picture is too large")?
        ];
        let info = reader.next_frame(&mut rgb)?;
        if (info.color_type, info.bit_depth) != (png::ColorType::Rgb, png::BitDepth::Eight) {
            return Err(format!("{}: not an 8-bit RGB picture", path.display()).into());
        }
        Ok(Self {
            size: UVec2::new(info.width, info.height),
            rgb,
        })
    }

    /// How different the pictures look, from 0 (the same) to 1, with NVIDIA's FLIP.
    /// Also gives a picture of where they differ.
    #[cfg(feature = "flip")]
    pub fn flip(&self, reference: &Self) -> Result<(f32, Self), Box<dyn Error>> {
        if self.size != reference.size {
            return Err("pictures of different sizes can't be compared".into());
        }
        let image = |picture: &Self| {
            nv_flip::FlipImageRgb8::with_data(picture.size.x, picture.size.y, &picture.rgb)
        };
        let errors = nv_flip::flip(
            &image(reference),
            &image(self),
            nv_flip::DEFAULT_PIXELS_PER_DEGREE,
        );
        let map = errors.apply_color_lut(&nv_flip::magma_lut());
        Ok((
            nv_flip::FlipPool::from_image(&errors).mean(),
            Self {
                size: self.size,
                rgb: map.to_vec(),
            },
        ))
    }
}

#[cfg(all(test, feature = "flip"))]
mod tests {
    use super::*;

    #[test]
    fn only_different_pictures_differ() {
        let picture = |brightness| Picture {
            size: UVec2::splat(64),
            rgb: vec![brightness; 64 * 64 * 3],
        };
        let (same, _) = picture(90).flip(&picture(90)).unwrap();
        let (close, _) = picture(90).flip(&picture(100)).unwrap();
        let (far, _) = picture(0).flip(&picture(255)).unwrap();
        assert!(same < 1e-4 && close > same && far > close && far > 0.9);
    }
}
