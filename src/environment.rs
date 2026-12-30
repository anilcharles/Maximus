//! An HDRI: a picture of everything around the scene, which lights it.

use std::{f32::consts::PI, path::Path, sync::Arc};

use glam::{Vec3, vec3};
use image::{Rgb, Rgb32FImage};

/// The size of the panorama on the graphics card. All are brought to it.
pub const WIDTH: u32 = 2048;
pub const HEIGHT: u32 = 1024;
/// No part of the sky is brighter. A real sun is thousands of times brighter than the sky around it,
/// which would sparkle in reflections. The scene has its own sun for that light.
const BRIGHTEST: f32 = 100.0;

pub struct Environment {
    /// The panorama and each half as large, as half floats with four channels.
    pub levels: Vec<Vec<u16>>,
    /// The light on a surface from the whole sky, as spherical harmonics ready for `irradiance`,
    /// from "An Efficient Representation for Irradiance Environment Maps" (Ramamoorthi and Hanrahan,
    /// 2001).
    pub irradiance: [Vec3; 9],
    /// Towards the brightest place, which is where the sun of a photo is.
    pub sun: Vec3,
    /// The color of the light there, with its brightest channel at 1.
    pub sun_color: Vec3,
}

/// The way that a place in the panorama is seen. Must match `panorama` in common.wgsl.
fn direction(u: f32, v: f32) -> Vec3 {
    let (sin_up, up) = (v * PI).sin_cos();
    let (x, z) = ((0.5 - u) * 2.0 * PI).sin_cos();
    vec3(sin_up * x, up, sin_up * z)
}

impl Environment {
    pub fn open(path: &Path) -> Result<Self, String> {
        let failed = |error: String| format!("Could not read {}: {error}", path.display());
        let image = image::ImageReader::open(path)
            .map_err(|error| failed(error.to_string()))?
            .decode()
            .map_err(|error| failed(error.to_string()))?;
        Ok(Self::new(image.into_rgb32f()))
    }

    pub fn new(mut image: Rgb32FImage) -> Self {
        for value in image.iter_mut() {
            *value = if value.is_nan() {
                0.0
            } else {
                value.clamp(0.0, BRIGHTEST)
            };
        }
        // Halving first, so that nothing is skipped.
        while image.width() >= 2 * WIDTH && image.height() >= 2 * HEIGHT {
            image = half_size(&image);
        }
        if image.dimensions() != (WIDTH, HEIGHT) {
            image = resized(&image);
        }
        let mut levels = Vec::new();
        let mut small = None;
        while image.width() > 1 || image.height() > 1 {
            let half = half_size(&image);
            levels.push(halves(&image));
            image = half;
            // Small enough to add up quickly, with nothing left out.
            if image.width() == 128 {
                small = Some(image.clone());
            }
        }
        levels.push(halves(&image));
        let small = small.expect("the panorama is larger than this");
        let (mut light, mut sun, mut brightest) = ([Vec3::ZERO; 9], Vec3::ZERO, 0.0_f32);
        let (width, height) = small.dimensions();
        let place = |x: u32, y: u32| {
            let u = (x as f32 + 0.5) / width as f32;
            let v = (y as f32 + 0.5) / height as f32;
            (direction(u, v), v)
        };
        let value = |pixel: &Rgb<f32>| Vec3::from_array(pixel.0).dot(vec3(0.2126, 0.7152, 0.0722));
        for (x, y, pixel) in small.enumerate_pixels() {
            let (toward, v) = place(x, y);
            let area = (v * PI).sin() * (2.0 * PI / width as f32) * (PI / height as f32);
            for (sum, part) in light.iter_mut().zip(basis(toward)) {
                *sum += Vec3::from_array(pixel.0) * part * area;
            }
            brightest = brightest.max(value(pixel));
        }
        // The middle of what is at least half as bright as the brightest place, around the first
        // of the brightest.
        let first = small
            .enumerate_pixels()
            .find(|(.., p)| value(p) >= brightest);
        let (first, _) = first.map_or((Vec3::Y, 0.0), |(x, y, _)| place(x, y));
        let mut color = Vec3::ZERO;
        for (x, y, pixel) in small.enumerate_pixels() {
            let (toward, _) = place(x, y);
            if value(pixel) >= 0.5 * brightest && toward.dot(first) > 0.97 {
                sun += toward * value(pixel);
                color += Vec3::from_array(pixel.0);
            }
        }
        let sun = sun.normalize_or(Vec3::Y);
        let sun_color = color / color.max_element().max(f32::MIN_POSITIVE);
        // How much each harmonic counts on a surface, and the square of its constant.
        let weights = [
            PI * 0.282_095 * 0.282_095,
            2.0 * PI / 3.0 * 0.488_603 * 0.488_603,
            2.0 * PI / 3.0 * 0.488_603 * 0.488_603,
            2.0 * PI / 3.0 * 0.488_603 * 0.488_603,
            PI / 4.0 * 1.092_548 * 1.092_548,
            PI / 4.0 * 1.092_548 * 1.092_548,
            PI / 4.0 * 0.315_392 * 0.315_392,
            PI / 4.0 * 1.092_548 * 1.092_548,
            PI / 4.0 * 0.546_274 * 0.546_274,
        ];
        Self {
            levels,
            irradiance: std::array::from_fn(|i| light[i] * weights[i]),
            sun,
            sun_color,
        }
    }
}

/// Each pixel is the average of two by two. `image` has two or more columns or rows.
fn half_size(image: &Rgb32FImage) -> Rgb32FImage {
    let (width, height) = image.dimensions();
    Rgb32FImage::from_fn((width / 2).max(1), (height / 2).max(1), |x, y| {
        let mut sum = Vec3::ZERO;
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (x, y) = ((2 * x + dx).min(width - 1), (2 * y + dy).min(height - 1));
            sum += Vec3::from_array(image.get_pixel(x, y).0);
        }
        Rgb((sum / 4.0).to_array())
    })
}

/// The panorama in its usual size, mixed from the four nearest pixels. `imageops` would cut off
/// everything brighter than 1.
fn resized(image: &Rgb32FImage) -> Rgb32FImage {
    let (width, height) = image.dimensions();
    Rgb32FImage::from_fn(WIDTH, HEIGHT, |x, y| {
        let u = ((x as f32 + 0.5) / WIDTH as f32 * width as f32 - 0.5).max(0.0);
        let v = ((y as f32 + 0.5) / HEIGHT as f32 * height as f32 - 0.5).max(0.0);
        let (left, top) = (u as u32, v as u32);
        let pixel =
            |x: u32, y: u32| Vec3::from_array(image.get_pixel(x % width, y.min(height - 1)).0);
        let above = pixel(left, top).lerp(pixel(left + 1, top), u.fract());
        let below = pixel(left, top + 1).lerp(pixel(left + 1, top + 1), u.fract());
        Rgb(above.lerp(below, v.fract()).to_array())
    })
}

/// The spherical harmonics up to the second order, without their constants. Must match
/// `sky_irradiance` in common.wgsl.
fn basis(n: Vec3) -> [f32; 9] {
    [
        1.0,
        n.y,
        n.z,
        n.x,
        n.x * n.y,
        n.y * n.z,
        3.0 * n.z * n.z - 1.0,
        n.x * n.z,
        n.x * n.x - n.y * n.y,
    ]
}

/// Four half floats for each pixel.
fn halves(image: &Rgb32FImage) -> Vec<u16> {
    let pixels = image.pixels();
    pixels
        .flat_map(|pixel| [half(pixel[0]), half(pixel[1]), half(pixel[2]), half(1.0)])
        .collect()
}

/// The HDRI on the graphics card, which is black without one. It stays the same texture, so that
/// what is bound to it stays right.
pub struct Panorama {
    texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
    shown: Option<Arc<Environment>>,
}

impl Panorama {
    pub fn new(device: &wgpu::Device) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("environment"),
            size: wgpu::Extent3d {
                width: WIDTH,
                height: HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: WIDTH.ilog2() + 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        Self {
            view: texture.create_view(&Default::default()),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("environment"),
                address_mode_u: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            }),
            texture,
            shown: None,
        }
    }

    /// Sends an HDRI to the graphics card, unless it is there already.
    pub fn show(&mut self, queue: &wgpu::Queue, environment: Option<&Arc<Environment>>) {
        let Some(environment) = environment else {
            return;
        };
        let known = self.shown.as_ref();
        if known.is_some_and(|known| Arc::ptr_eq(known, environment)) {
            return;
        }
        for (level, pixels) in environment.levels.iter().enumerate() {
            let width = (WIDTH >> level).max(1);
            let size = wgpu::Extent3d {
                width,
                height: (HEIGHT >> level).max(1),
                depth_or_array_layers: 1,
            };
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    mip_level: level as u32,
                    ..self.texture.as_image_copy()
                },
                bytemuck::cast_slice(pixels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 8),
                    rows_per_image: None,
                },
                size,
            );
        }
        self.shown = Some(environment.clone());
    }
}

/// A half float. Only for numbers from 0 to 65504; smaller ones than it can hold become 0.
fn half(value: f32) -> u16 {
    let bits = value.to_bits();
    let exponent = (bits >> 23) as i32 - 127 + 15;
    if exponent <= 0 {
        return 0;
    }
    (((exponent as u32) << 10) | ((bits >> 13) & 0x3ff)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(environment: &Environment, normal: Vec3) -> Vec3 {
        let parts = basis(normal).into_iter().zip(environment.irradiance);
        parts.map(|(part, light)| light * part).sum()
    }

    #[test]
    fn an_even_panorama_lights_every_side_the_same() {
        let image = Rgb32FImage::from_pixel(64, 32, image::Rgb([1.0; 3]));
        let environment = Environment::new(image);
        for normal in [Vec3::X, Vec3::Y, Vec3::NEG_Y, Vec3::Z] {
            let found = light(&environment, normal);
            assert!((found.x - PI).abs() < 0.02, "{normal}: {found}");
        }
    }

    #[test]
    fn the_brightest_place_is_where_the_sun_is() {
        let mut image = Rgb32FImage::from_pixel(WIDTH, HEIGHT, image::Rgb([0.1; 3]));
        // Above the middle of the right half.
        for x in 0..64 {
            for y in 0..64 {
                image.put_pixel(1504 + x, 224 + y, image::Rgb([5000.0, 4000.0, 2000.0]));
            }
        }
        let environment = Environment::new(image);
        let expected = direction(1536.0 / WIDTH as f32, 256.0 / HEIGHT as f32);
        assert!(environment.sun.dot(expected) > 0.999, "{}", environment.sun);
        assert!(expected.y > 0.6 && expected.x < -0.6);
        assert_eq!(environment.sun_color, Vec3::ONE);
        assert!(light(&environment, expected).x > light(&environment, -expected).x);
    }

    #[test]
    fn half_floats() {
        assert_eq!(
            [half(0.0), half(1.0), half(0.5), half(100.0)],
            [0, 0x3c00, 0x3800, 0x5640]
        );
    }
}
