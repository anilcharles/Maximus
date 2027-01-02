//! Drawing to a picture instead of a window, and comparing the results.

use std::{
    error::Error,
    fs,
    io::{BufWriter, ErrorKind, Write},
    path::{Path, PathBuf},
};

use glam::UVec2;

use crate::{gpu::Gpu, pictures::free_file};

/// What pictures are drawn to: 8-bit sRGB colors, like the ones in files.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// The colors of a picture: red, green and blue for each pixel.
#[derive(PartialEq)]
pub struct Picture {
    size: UVec2,
    rgb: Vec<u8>,
}

impl Picture {
    /// How different the colors of its lower half are from each other, from 0 to 255. A clear sky has
    /// next to none.
    pub fn lower_contrast(&self) -> f32 {
        let lower = &self.rgb[self.rgb.len() / 2..];
        let count = lower.len() as f32;
        let average = lower.iter().map(|part| f32::from(*part)).sum::<f32>() / count;
        let squares = lower
            .iter()
            .map(|part| (f32::from(*part) - average).powi(2));
        (squares.sum::<f32>() / count).sqrt()
    }

    /// The usual difference between the colors of two pictures, from 0 to 255.
    pub fn difference(&self, other: &Self) -> f32 {
        let squares = (self.rgb.iter().zip(&other.rgb))
            .map(|(a, b)| u64::from(a.abs_diff(*b)).pow(2))
            .sum::<u64>();
        (squares as f64 / self.rgb.len() as f64).sqrt() as f32
    }
}

#[cfg(test)]
impl Picture {
    /// How far from the middle something is drawn on black, where 1 is an edge of the picture.
    pub fn filled(&self) -> f32 {
        let size = self.size.as_vec2();
        let colors = self.rgb.chunks(3).enumerate();
        let drawn = colors.filter(|(_, color)| *color != [0; 3]);
        let places = drawn.map(|(index, _)| {
            let index = index as u32;
            UVec2::new(index % self.size.x, index / self.size.x).as_vec2()
        });
        let parts = places.map(|place| (place / size * 2.0 - 1.0).abs().max_element());
        parts.fold(0.0, f32::max)
    }

    /// The average of all colors, from 0 to 255.
    pub fn brightness(&self) -> f32 {
        let sum: u64 = self.rgb.iter().map(|&value| u64::from(value)).sum();
        sum as f32 / self.rgb.len() as f32
    }

    /// Red, green and blue of each.
    pub fn pixels(&self) -> &[[u8; 3]] {
        self.rgb.as_chunks::<3>().0
    }

    /// All of its light, to tell if a picture is darker than another.
    pub fn sum(&self) -> u64 {
        self.rgb.iter().map(|part| u64::from(*part)).sum()
    }

    /// How many colors are darker than in another picture by more than `least`, from 0 to 255.
    pub fn darker_parts(&self, other: &Self, least: u8) -> usize {
        let parts = self.rgb.iter().zip(&other.rgb);
        parts
            .filter(|(own, other)| other.saturating_sub(**own) > least)
            .count()
    }

    /// The average of every `times` x `times` pixels, as light and not as it is stored.
    pub fn smaller(&self, times: u32) -> Self {
        let size = self.size / times;
        let light = |value: u8| (f32::from(value) / 255.0).powf(2.2);
        let mut rgb = Vec::new();
        for (y, x) in (0..size.y).flat_map(|y| (0..size.x).map(move |x| (y, x))) {
            for part in 0..3 {
                let places =
                    (0..times * times).map(|i| (x * times + i % times, y * times + i / times));
                let sum: f32 = places
                    .map(|(x, y)| light(self.rgb[((y * self.size.x + x) * 3 + part) as usize]))
                    .sum();
                let average = (sum / (times * times) as f32).powf(1.0 / 2.2);
                rgb.push((average * 255.0).round() as u8);
            }
        }
        Self { size, rgb }
    }

    /// Stretched to another size, without anything that makes it sharper.
    #[cfg(test)]
    pub fn enlarged(&self, size: UVec2) -> Self {
        let own = image::RgbImage::from_raw(self.size.x, self.size.y, self.rgb.clone()).unwrap();
        let smooth = image::imageops::FilterType::Triangle;
        let rgb = image::imageops::resize(&own, size.x, size.y, smooth).into_raw();
        Self { size, rgb }
    }

    /// `difference` for one of `count` parts next to each other.
    pub fn part_difference(&self, other: &Self, part: u32, count: u32) -> f32 {
        let columns = self.size.x * part / count..self.size.x * (part + 1) / count;
        let pairs = self.rgb.iter().zip(&other.rgb).enumerate();
        let inside = pairs.filter(|(i, _)| columns.contains(&(*i as u32 / 3 % self.size.x)));
        let squares = inside.map(|(_, (a, b))| (f32::from(*a) - f32::from(*b)).powi(2));
        let (sum, number) =
            squares.fold((0.0, 0), |(sum, number), square| (sum + square, number + 1));
        (sum / number as f32).sqrt()
    }

    /// How much brighter or darker this picture is than `other`, on average in each square of
    /// `side` pixels, for each color.
    pub fn coarse_error(&self, other: &Self, side: u32) -> Vec<f32> {
        let squares = self.size.map(|length| length.div_ceil(side));
        let mut sums = vec![(0.0, 0.0); (squares.element_product() * 3) as usize];
        for (i, (a, b)) in self.rgb.iter().zip(&other.rgb).enumerate() {
            let pixel = i as u32 / 3;
            let at = UVec2::new(pixel % self.size.x, pixel / self.size.x) / side;
            let sum = &mut sums[(at.y * squares.x + at.x) as usize * 3 + i % 3];
            sum.0 += f32::from(*a) - f32::from(*b);
            sum.1 += 1.0;
        }
        sums.into_iter().map(|(sum, count)| sum / count).collect()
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
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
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
        Picture::read(gpu, &self.texture, UVec2::ZERO, self.size)
    }
}

impl Picture {
    /// Copies a part of a texture with 8 bits for each color.
    pub fn read(
        gpu: &Gpu,
        texture: &wgpu::Texture,
        corner: UVec2,
        size: UVec2,
    ) -> Result<Self, Box<dyn Error>> {
        let (bytes_per_row, pixels) = Self::read_rows(gpu, texture, corner, size)?;
        let order = match texture.format().remove_srgb_suffix() {
            wgpu::TextureFormat::Rgba8Unorm => [0, 1, 2],
            wgpu::TextureFormat::Bgra8Unorm => [2, 1, 0],
            format => return Err(format!("can't save a picture made of {format:?}").into()),
        };
        let rgb = pixels
            .chunks(bytes_per_row as usize)
            .flat_map(|row| row[..size.x as usize * 4].as_chunks::<4>().0)
            .flat_map(|pixel| order.map(|index| pixel[index]))
            .collect();
        Ok(Self { size, rgb })
    }

    /// The same part as the texture has it. Also returns how many
    /// bytes there are from one row to the next.
    pub fn read_rows(
        gpu: &Gpu,
        texture: &wgpu::Texture,
        corner: UVec2,
        size: UVec2,
    ) -> Result<(u32, Vec<u8>), Box<dyn Error>> {
        let pixel = texture.format().block_copy_size(None).unwrap_or(4);
        let bytes_per_row = (size.x * pixel).next_multiple_of(256); // As copies require.
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("picture"),
            size: u64::from(bytes_per_row) * u64::from(size.y),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d {
                    x: corner.x,
                    y: corner.y,
                    z: 0,
                },
                ..texture.as_image_copy()
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit([encoder.finish()]);
        Ok((bytes_per_row, gpu.read_buffer(&buffer)?))
    }

    /// A copy that is at most this wide and high, for the editor to show.
    pub fn small(&self, most: u32) -> egui::ColorImage {
        let step = self.size.max_element().div_ceil(most).max(1);
        let size = (self.size / step).max(UVec2::ONE);
        let average = |x: u32, y: u32| {
            let mut sum = [0; 3];
            let mut count = 0;
            for row in y * step..((y + 1) * step).min(self.size.y) {
                for column in x * step..((x + 1) * step).min(self.size.x) {
                    let start = (row * self.size.x + column) as usize * 3;
                    for (sum, part) in sum.iter_mut().zip(&self.rgb[start..start + 3]) {
                        *sum += u32::from(*part);
                    }
                    count += 1;
                }
            }
            let [red, green, blue] = sum.map(|sum| (sum / count) as u8);
            egui::Color32::from_rgb(red, green, blue)
        };
        let pixels = (0..size.y).flat_map(|y| (0..size.x).map(move |x| (x, y)));
        let pixels = pixels.map(|(x, y)| average(x, y)).collect();
        egui::ColorImage::new([size.x as usize, size.y as usize], pixels)
    }

    /// Saves it as a new file in a folder, whatever is there already. Returns where it is.
    /// `is_around` says that it shows everything around the camera.
    pub fn save_new(
        &self,
        folder: &Path,
        name: &str,
        is_around: bool,
    ) -> Result<PathBuf, Box<dyn Error>> {
        fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
        let create = |path: &Path| match fs::File::create_new(path) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => None,
            result => Some(result),
        };
        let (path, file) = free_file(folder, name, create);
        let file = file.map_err(|error| format!("{}: {error}", path.display()))?;
        self.write_as(file, is_around).inspect_err(|_| {
            // Half a picture is of no use.
            let _ = fs::remove_file(&path);
        })?;
        Ok(path)
    }

    /// Writes it as a PNG file.
    pub fn write(&self, to: impl Write) -> Result<(), Box<dyn Error>> {
        self.write_as(to, false)
    }

    fn write_as(&self, to: impl Write, is_around: bool) -> Result<(), Box<dyn Error>> {
        let mut png = png::Encoder::new(BufWriter::new(to), self.size.x, self.size.y);
        png.set_color(png::ColorType::Rgb);
        png.set_depth(png::BitDepth::Eight);
        // The colors are for this kind of screen.
        png.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        if is_around {
            // Google's Photo Sphere XMP, by which viewers know that one can look around in it.
            let UVec2 { x, y } = self.size;
            let about = format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:GPano="http://ns.google.com/photos/1.0/panorama/" GPano:ProjectionType="equirectangular" GPano:UsePanoramaViewer="True" GPano:FullPanoWidthPixels="{x}" GPano:FullPanoHeightPixels="{y}" GPano:CroppedAreaImageWidthPixels="{x}" GPano:CroppedAreaImageHeightPixels="{y}" GPano:CroppedAreaLeftPixels="0" GPano:CroppedAreaTopPixels="0"/></rdf:RDF></x:xmpmeta>"#
            );
            png.add_itxt_chunk("XML:com.adobe.xmp".into(), about)?;
        }
        let mut writer = png.write_header()?;
        writer.write_image_data(&self.rgb)?;
        writer.finish()?;
        Ok(())
    }

    /// The largest difference of any color, from 0 to 255.
    #[cfg(test)]
    pub fn largest_difference(&self, other: &Self) -> u8 {
        let pairs = self.rgb.iter().zip(&other.rgb);
        pairs.map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0)
    }

    pub fn save(&self, path: &Path) -> Result<(), Box<dyn Error>> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        self.write(fs::File::create(path)?)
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
