//! Reading 3D models from glTF and FBX files, with their images.

use std::{
    borrow::Cow,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use glam::{Affine2, Mat3, Mat4, Quat, Vec3};
use gltf::{image::Format, material::AlphaMode, mesh::Mode};
use image::{DynamicImage, ImageFormat, RgbaImage, imageops};
use intel_tex_2::{RgbaSurface, bc7};

use crate::{
    faces::{self, Face, Shape},
    mesh::Mesh,
    packed,
    read_files::Stamp,
    scene::{Images, Material},
    skeleton::{Animation, BoneTrack, Keys, Place, Rig, SkinVertex, upright},
    texture_cache::TextureCache,
};

mod bones;
mod fbx;

use bones::{Follows, Skeletons};

/// Larger images are made smaller, or a scene with many of them would fill the main memory. Only virtual
/// texturing shows them this large: see `LARGEST_WHOLE` in scene_data.rs.
const LARGEST_IMAGE: u32 = 4096;

/// Smaller images are compressed about as fast as a file is read.
const SMALLEST_CACHED: u32 = 256;

/// What a file has at the top level, such as each of several plants that stand side by side.
pub struct Piece {
    pub name: String,
    /// Where it is in the file. The meshes are relative to this.
    pub position: Vec3,
    /// A simpler version of another piece, which gets no object when the file is imported.
    pub coarser: bool,
    /// Each has one material.
    pub parts: Vec<(Mesh, Material)>,
    /// What moves it, if the file has something for that.
    pub rig: Option<Arc<Rig>>,
}

pub struct Model {
    /// None if the file only has animations for the characters of other files.
    pub pieces: Vec<Piece>,
    pub animations: Vec<Arc<Animation>>,
    /// What `Material::images` refers to.
    pub images: Vec<Arc<Image>>,
    /// What the file has that is not shown.
    pub notes: Vec<&'static str>,
    /// The other files that it was read from, or that were missing.
    pub files: Vec<Stamp>,
}

/// The object that a name is a level of detail of, and which level: `Rock_LOD2` is level 2 of `rock`.
fn level_of(name: &str) -> Option<(String, u32)> {
    let name = name.to_ascii_lowercase();
    let start = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let level = name[start.len()..].parse().ok()?;
    let object = start.strip_suffix("lod")?;
    let trimmed = object.trim_end_matches(['_', '-', '.', ' ']);
    // `Melod2` is a name of its own.
    (object.is_empty() || trimmed != object).then(|| (trimmed.to_owned(), level))
}

/// Which of these objects, side by side in a file, are simpler versions of another one of them.
/// The one with the most detail stays, or they would all be drawn inside each other.
fn coarser<'a>(names: impl Iterator<Item = &'a str>) -> Vec<bool> {
    let levels: Vec<_> = names.map(level_of).collect();
    let mut finest = HashMap::new();
    for (object, level) in levels.iter().flatten() {
        let finest = finest.entry(object).or_insert(*level);
        *finest = (*level).min(*finest);
    }
    let simpler = |(object, level): &(String, u32)| *level > finest[object];
    levels
        .iter()
        .map(|level| level.as_ref().is_some_and(simpler))
        .collect()
}

const ONE_LEVEL: &str =
    "Only the most detailed level of each object with levels of detail is shown.";
const SEE_THROUGH: &str = "Its see-through parts are either solid or left out.";
const NO_GLOW: &str = "Its glow is left out.";
const NO_GLOW_IMAGES: &str = "The images of what glows are left out.";
const NO_TRIANGLES: &str = "it has no triangles";

/// Says once that something in a file is not shown.
fn note(notes: &mut Vec<&'static str>, text: &'static str) {
    if !notes.contains(&text) {
        notes.push(text);
    }
}

/// A square image, followed by versions of it that are each half as large.
///
/// They are stored as BC7, which graphics cards read directly: 16 bytes for each block of 4 x 4
/// pixels, a quarter of what the pixels take. Versions smaller than a block still have one.
pub struct Image {
    pub levels: Vec<Vec<u8>>,
}

impl Image {
    /// Reads a PNG or JPEG file. All its channels are kept as they are.
    pub fn open(path: &Path, cache: Option<&TextureCache>) -> Result<Self, String> {
        let failed = |error: String| format!("Could not read {}: {error}", path.display());
        let image = packed::image(path)
            .and_then(|reader| reader.with_guessed_format())
            .map_err(|error| failed(error.to_string()))?
            .decode()
            .map_err(|error| failed(error.to_string()))?;
        let (image, is_new) = Self::cached(image.into_rgba8(), true, 0.0, cache);
        if let Some(cache) = cache.filter(|_| is_new) {
            cache.tidy();
        }
        Ok(image)
    }

    #[cfg(test)]
    pub fn of(image: RgbaImage) -> Self {
        Self::new(image, true, 0.5)
    }

    /// Like `new`, but only does the work if no earlier start did. Returns true if it did it now.
    fn cached(
        image: RgbaImage,
        is_color: bool,
        cutoff: f32,
        cache: Option<&TextureCache>,
    ) -> (Self, bool) {
        let size = Self::size_of(&image);
        let Some(cache) = cache.filter(|_| size >= SMALLEST_CACHED) else {
            return (Self::new(image, is_color, cutoff), false);
        };
        let place = cache.place(&image, (is_color, cutoff.to_bits()));
        if let Some(levels) = cache.read(&place, size) {
            return (Self { levels }, false);
        }
        let image = Self::new(image, is_color, cutoff);
        cache.write(&place, &image.levels);
        (image, true)
    }

    /// The size that an image gets.
    fn size_of(image: &RgbaImage) -> u32 {
        let size = image.width().max(image.height()).next_power_of_two();
        size.min(LARGEST_IMAGE)
    }

    /// `is_color` is false for images that hold numbers, such as how rough a surface is. Where the
    /// alpha is less than `cutoff`, the image has holes.
    fn new(image: RgbaImage, is_color: bool, cutoff: f32) -> Self {
        let size = Self::size_of(&image);
        let image = if image.dimensions() == (size, size) {
            image
        } else {
            imageops::resize(&image, size, size, imageops::FilterType::Triangle)
        };
        let mut levels = vec![image.into_raw()];
        let mut size = size as usize;
        while size > 1 {
            let next = halved(&levels[levels.len() - 1], size, is_color, cutoff > 0.0);
            levels.push(next);
            size /= 2;
        }
        if cutoff > 0.0 {
            let solid = solid_part(&levels[0], cutoff, 1.0);
            for level in &mut levels[1..] {
                keep_solid(level, cutoff, solid);
            }
        }
        let levels = levels.iter().map(|level| compress(level)).collect();
        Self { levels }
    }

    pub fn bytes(&self) -> u64 {
        self.levels.iter().map(|level| level.len() as u64).sum()
    }

    pub fn size(&self) -> u32 {
        1 << (self.levels.len() - 1)
    }

    /// The same image without the versions that are larger than `size`.
    pub fn at_most(&self, size: u32) -> Self {
        let skipped = (self.size() / size.min(self.size())).ilog2() as usize;
        let levels = self.levels[skipped..].to_vec();
        Self { levels }
    }

    /// The pixels of one level, with 4 bytes each.
    pub fn pixels(&self, level: usize) -> Vec<u8> {
        decompress(&self.levels[level], self.size() as usize >> level)
    }

    /// The image and its smaller versions, starting with one of `size`.
    pub fn levels_for(&self, size: u32) -> Vec<Cow<'_, [u8]>> {
        let own = self.size();
        let first = (own / size).max(1).ilog2() as usize;
        let known = self.levels[first..].iter().map(|level| level.into());
        // It shares an array with larger ones. Repeating its pixels shows the same picture.
        let mut levels = Vec::new();
        if size > own {
            let pixels = self.pixels(0);
            let own = own as usize;
            let mut factor = size as usize / own;
            while factor > 1 {
                // Four times as large, every pixel is a block. Then the blocks can be repeated.
                let by_pixel = factor.min(4);
                let mut blocks = compress(&repeated::<4>(&pixels, own, by_pixel));
                if factor > by_pixel {
                    blocks = repeated::<16>(&blocks, own, factor / by_pixel);
                }
                levels.push(blocks.into());
                factor /= 2;
            }
        }
        levels.extend(known);
        levels
    }
}

/// Repeats every item of a square, each `N` bytes, in both directions.
fn repeated<const N: usize>(items: &[u8], size: usize, factor: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(items.len() * factor * factor);
    for row in items.chunks(size * N) {
        let items = row.as_chunks::<N>().0.iter();
        let row: Vec<u8> = items.flat_map(|item| item.repeat(factor)).collect();
        for _ in 0..factor {
            out.extend_from_slice(&row);
        }
    }
    out
}

/// Turns the pixels of a square image into BC7 blocks.
fn compress(pixels: &[u8]) -> Vec<u8> {
    let mut size = (pixels.len() / 4).isqrt();
    let mut pixels = Cow::from(pixels);
    if size < 4 {
        // Graphics cards only look at the first pixels of the block.
        let places = (0..16).map(|index| index / 4 % size * size + index % 4 % size);
        let block = places.flat_map(|place| pixels.as_chunks::<4>().0[place]);
        pixels = block.collect::<Vec<_>>().into();
        size = 4;
    }
    // Slower settings gain less than 1 dB.
    let settings = if pixels
        .as_chunks::<4>()
        .0
        .iter()
        .all(|pixel| pixel[3] == 255)
    {
        bc7::opaque_very_fast_settings()
    } else {
        bc7::alpha_very_fast_settings()
    };
    let threads = std::thread::available_parallelism().map_or(1, |threads| threads.get());
    // Small images are done before a thread has started.
    let rows = (size / 4).div_ceil(threads).max(16) * 4;
    let mut blocks = vec![0; size * size];
    std::thread::scope(|scope| {
        for (pixels, blocks) in pixels
            .chunks(rows * size * 4)
            .zip(blocks.chunks_mut(rows * size))
        {
            let surface = RgbaSurface {
                data: pixels,
                width: size as u32,
                height: (pixels.len() / size / 4) as u32,
                stride: size as u32 * 4,
            };
            let mut work = move || bc7::compress_blocks_into(&settings, &surface, blocks);
            if size > 128 {
                scope.spawn(work);
            } else {
                work();
            }
        }
    });
    blocks
}

/// The opposite of `compress`.
pub fn decompress(blocks: &[u8], size: usize) -> Vec<u8> {
    let whole = size.max(4);
    let mut pixels = vec![0; whole * whole * 4];
    for (index, block) in blocks.as_chunks::<16>().0.iter().enumerate() {
        let (x, y) = (index % (whole / 4), index / (whole / 4));
        let start = (y * whole + x) * 4 * 4;
        bcdec_rs::bc7(block, &mut pixels[start..], whole * 4);
    }
    if size < whole {
        // The rest only fills the block.
        let rows = pixels.chunks(whole * 4).take(size);
        return rows.flat_map(|row| &row[..size * 4]).copied().collect();
    }
    pixels
}

/// How much of an image is solid, from 0 to 1, if its alpha is multiplied by `factor`.
fn solid_part(pixels: &[u8], cutoff: f32, factor: f32) -> f32 {
    let pixels = pixels.as_chunks::<4>().0;
    let solid = |pixel: &&[u8; 4]| f32::from(pixel[3]) * factor >= cutoff * 255.0;
    pixels.iter().filter(solid).count() as f32 / pixels.len() as f32
}

/// Makes at least as much of a smaller image solid as of the largest, or thin leaves would vanish in the
/// distance. From "Computing Alpha Mipmaps" (Castaño, 2010).
fn keep_solid(pixels: &mut [u8], cutoff: f32, solid: f32) {
    let (mut low, mut high) = (1.0, 16.0);
    if solid_part(pixels, cutoff, low) >= solid {
        return;
    }
    for _ in 0..12 {
        let middle = (low + high) / 2.0;
        if solid_part(pixels, cutoff, middle) < solid {
            low = middle;
        } else {
            high = middle;
        }
    }
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel[3] = (f32::from(pixel[3]) * high).min(255.0) as u8;
    }
}

/// The average of every 2 x 2 pixels. If the image has holes, what color they have counts for nothing:
/// it is often black, and would make leaves darker in the distance.
fn halved(pixels: &[u8], size: usize, is_color: bool, has_holes: bool) -> Vec<u8> {
    let half = size / 2;
    let mut out = Vec::with_capacity(half * half * 4);
    for y in 0..half {
        for x in 0..half {
            let four = [[0, 0], [1, 0], [0, 1], [1, 1]].map(|[dx, dy]| {
                let first = ((y * 2 + dy) * size + x * 2 + dx) * 4;
                [0, 1, 2, 3].map(|channel| f32::from(pixels[first + channel]))
            });
            for channel in 0..4 {
                let weights = four.map(|pixel| match has_holes && channel < 3 {
                    true => pixel[3] + 0.001,
                    false => 1.0,
                });
                let average = |value: fn(f32) -> f32| {
                    let parts = four.iter().zip(weights);
                    let sum: f32 = parts
                        .map(|(pixel, weight)| value(pixel[channel]) * weight)
                        .sum();
                    sum / weights.iter().sum::<f32>()
                };
                // Light adds up, and the numbers of a color are close to its square root.
                out.push(if is_color {
                    average(|v| v * v).sqrt() + 0.5
                } else {
                    average(|v| v) + 0.5
                } as u8);
            }
        }
    }
    out
}

/// Turns an image of any kind into one with 8 bits for each of four channels.
fn rgba(data: &gltf::image::Data) -> Result<RgbaImage, String> {
    // The channels, and which byte of each holds its highest bits.
    let (channels, bytes) = match data.format {
        Format::R8 => (1, 1),
        Format::R8G8 => (2, 1),
        Format::R8G8B8 => (3, 1),
        Format::R8G8B8A8 => (4, 1),
        Format::R16 => (1, 2),
        Format::R16G16 => (2, 2),
        Format::R16G16B16 => (3, 2),
        Format::R16G16B16A16 => (4, 2),
        _ => return Err("it has an image of a kind that can't be read".into()),
    };
    let pixels = data.pixels.chunks_exact(channels * bytes);
    let pixels = pixels.flat_map(|pixel| {
        let value = |channel: usize| pixel[channel * bytes + bytes - 1];
        match channels {
            1 => [value(0), value(0), value(0), 255],
            2 => [value(0), value(0), value(0), value(1)],
            3 => [value(0), value(1), value(2), 255],
            _ => [value(0), value(1), value(2), value(3)],
        }
    });
    RgbaImage::from_raw(data.width, data.height, pixels.collect())
        .ok_or_else(|| "it has a broken image".into())
}

/// How much light shines through, from the extension `KHR_materials_diffuse_transmission`. Its image
/// and its own color aren't used.
fn translucent(material: &gltf::Material) -> f32 {
    let known = material.extension_value("KHR_materials_diffuse_transmission");
    let factor = known.and_then(|known| known.get("diffuseTransmissionFactor"));
    let factor = factor.and_then(|factor| factor.as_f64()).unwrap_or(0.0);
    factor.clamp(0.0, 1.0) as f32
}

/// How much weaker it mirrors than usual, from the extension `KHR_materials_specular`. Its images aren't
/// used, and of its color only the brightness.
fn dull(material: &gltf::Material) -> f32 {
    let Some(known) = material.extension_value("KHR_materials_specular") else {
        return 0.0;
    };
    let number = |value: &gltf::json::Value| value.as_f64().unwrap_or(1.0);
    let factor = known.get("specularFactor").map_or(1.0, number);
    let color = known.get("specularColorFactor");
    let brightest = color
        .and_then(|color| color.as_array())
        .and_then(|color| color.iter().map(number).reduce(f64::max))
        .unwrap_or(1.0);
    (1.0 - factor * brightest).clamp(0.0, 1.0) as f32
}

/// How brightly it glows, by color. Its strength is in an extension, and is 1 without that.
fn glow(material: &gltf::Material) -> Vec3 {
    Vec3::from(material.emissive_factor()) * material.emissive_strength().unwrap_or(1.0)
}

/// If it becomes something that glows, which has neither a color of its own nor images. What only
/// glimmers stays as it is, and so does what has images of its color or of where it glows.
fn glows(material: &gltf::Material) -> bool {
    let surface = material.pbr_metallic_roughness();
    let has_image = surface
        .base_color_texture()
        .or(material.emissive_texture())
        .is_some();
    !has_image && glow(material).max_element() >= 0.1
}

/// If images say where `translucent` and `dull` apply. Without them, that is everywhere.
fn has_leaf_images(material: &gltf::Material) -> bool {
    [
        (
            "KHR_materials_diffuse_transmission",
            "diffuseTransmissionTexture",
        ),
        (
            "KHR_materials_diffuse_transmission",
            "diffuseTransmissionColorTexture",
        ),
        ("KHR_materials_specular", "specularTexture"),
        ("KHR_materials_specular", "specularColorTexture"),
    ]
    .iter()
    .any(|(extension, image)| {
        let known = material.extension_value(extension);
        known.is_some_and(|known| known.get(image).is_some())
    })
}

/// The images that are used, each once.
struct Known<'a> {
    data: &'a [gltf::image::Data],
    images: Vec<Arc<Image>>,
    /// By the image in the file, and the alpha that its simpler versions keep if it is a color. An
    /// image that is a color here and bumps there is needed twice.
    places: HashMap<(usize, Option<u32>), usize>,
    cache: Option<&'a TextureCache>,
    /// The cache has new files.
    has_written: bool,
}

impl Known<'_> {
    fn place(
        &mut self,
        texture: &gltf::Texture,
        is_color: bool,
        cutoff: f32,
    ) -> Result<usize, String> {
        let source = texture.source().index();
        let key = (source, is_color.then_some(cutoff.to_bits()));
        if let Some(&place) = self.places.get(&key) {
            return Ok(place);
        }
        let data = self.data.get(source).ok_or("an image is missing")?;
        let (image, is_new) = Image::cached(rgba(data)?, is_color, cutoff, self.cache);
        self.has_written |= is_new;
        self.images.push(Arc::new(image));
        self.places.insert(key, self.images.len() - 1);
        Ok(self.images.len() - 1)
    }

    fn material(&mut self, material: &gltf::Material) -> Result<Material, String> {
        let surface = material.pbr_metallic_roughness();
        let [r, g, b, _] = surface.base_color_factor();
        let cutoff = match material.alpha_mode() {
            // The holes are in the color image.
            _ if surface.base_color_texture().is_none() => 0.0,
            AlphaMode::Opaque => 0.0,
            // Compressing can make solid pixels a little less solid.
            AlphaMode::Mask => material.alpha_cutoff().unwrap_or(0.5).min(0.95),
            AlphaMode::Blend => 0.5,
        };
        let mut place = |texture: Option<gltf::Texture>, is_color| {
            texture
                .map(|texture| self.place(&texture, is_color, cutoff))
                .transpose()
        };
        let images = Images {
            color: place(surface.base_color_texture().map(|i| i.texture()), true)?,
            normal: place(material.normal_texture().map(|i| i.texture()), false)?,
            surface: place(
                surface.metallic_roughness_texture().map(|i| i.texture()),
                false,
            )?,
            cutoff,
        };
        if glows(material) {
            let glow = glow(material);
            let strength = glow.max_element();
            return Ok(Material::glowing(glow / strength, strength));
        }
        Ok(Material {
            color: Vec3::new(r, g, b),
            roughness: surface.roughness_factor(),
            metallic: surface.metallic_factor(),
            translucent: translucent(material),
            dull: dull(material),
            images,
            ..Material::plain([0.0; 3], 0.0)
        })
    }
}

impl Model {
    pub fn open(path: &Path, cache: Option<&TextureCache>) -> Result<Self, String> {
        Self::read(path, cache)
            .map_err(|error| format!("Could not read {}: {error}", path.display()))
    }

    fn read(path: &Path, cache: Option<&TextureCache>) -> Result<Self, String> {
        let ending = path.extension().unwrap_or_default();
        if ending.eq_ignore_ascii_case("fbx") {
            fbx::read(path, cache)
        } else {
            Self::read_gltf(path, cache)
        }
    }

    fn read_gltf(path: &Path, cache: Option<&TextureCache>) -> Result<Self, String> {
        let (document, buffers, data) = import(path)?;
        let files = files_beside(path, &document);
        let scene = document
            .default_scene()
            .or_else(|| document.scenes().next())
            .ok_or("it has no scene")?;
        let mut known = Known {
            data: &data,
            images: Vec::new(),
            places: HashMap::new(),
            cache,
            has_written: false,
        };
        let nodes = Nodes::new(&document, &scene)?;
        let mut notes = Vec::new();
        let roots: Vec<_> = scene.nodes().collect();
        let is_coarser = coarser(roots.iter().map(|node| node.name().unwrap_or_default()));
        if is_coarser.contains(&true) {
            note(&mut notes, ONE_LEVEL);
        }
        let skeletons = nodes.skeletons(&document, &roots, &is_coarser);
        // The parts of a root. With a rig, they are as they were before the bones moved them.
        let mut parts_of = |root: &gltf::Node, start: Mat4, mut rig: Option<&mut Rig>| {
            let mut parts = Vec::new();
            // Where the joints of each skin start in the rig.
            let mut skins = HashMap::new();
            let mut waiting = vec![(root.clone(), start)];
            while let Some((node, parent)) = waiting.pop() {
                let place = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
                let names = node
                    .children()
                    .map(|child| child.name().unwrap_or_default());
                for (child, is_coarser) in node.children().zip(coarser(names)) {
                    if is_coarser {
                        note(&mut notes, ONE_LEVEL);
                    } else {
                        waiting.push((child, place));
                    }
                }
                for primitive in node.mesh().iter().flat_map(|mesh| mesh.primitives()) {
                    if primitive.mode() != Mode::Triangles {
                        note(
                            &mut notes,
                            "Its points, lines and strips of triangles are left out.",
                        );
                        continue;
                    }
                    let material = primitive.material();
                    if material.alpha_mode() == AlphaMode::Blend {
                        note(&mut notes, SEE_THROUGH);
                    }
                    if has_leaf_images(&material) {
                        note(
                            &mut notes,
                            "Its images of what shines through or mirrors less are left out.",
                        );
                    }
                    if material.emissive_texture().is_some()
                        && material.emissive_factor() != [0.0; 3]
                    {
                        note(&mut notes, NO_GLOW_IMAGES);
                    } else if glow(&material) != Vec3::ZERO && !glows(&material) {
                        note(&mut notes, NO_GLOW);
                    }
                    let mut mesh = match &mut rig {
                        Some(rig) => {
                            let follows = nodes.follows(&node, rig, &mut skins, &buffers)?;
                            mesh(&primitive, &buffers, Mat4::IDENTITY, Some(follows))?
                        }
                        None => mesh(&primitive, &buffers, place, None)?,
                    };
                    if let Some(mesh_of) = node.mesh() {
                        add_shapes(&mut mesh, &mesh_of, &primitive, &buffers);
                    }
                    if !mesh.indices.is_empty() {
                        parts.push((mesh, known.material(&material)?));
                    }
                }
            }
            Ok::<_, String>(parts)
        };
        let mut pieces = Vec::new();
        for planned in skeletons.plan(roots.len()) {
            let (index, root) = (planned.root, &roots[planned.root]);
            let own = Mat4::from_cols_array_2d(&root.transform().matrix());
            let position = own.w_axis.truncate();
            let mut piece = Piece {
                name: root.name().unwrap_or_default().to_owned(),
                position,
                coarser: is_coarser[index] || planned.is_part,
                parts: Vec::new(),
                rig: None,
            };
            if let Some((members, bones)) = planned.group {
                let mut rig = Rig {
                    bones,
                    joints: Vec::new(),
                    base: Mat4::from_translation(-position),
                    bends: false,
                    face: Face::default(),
                };
                for member in members {
                    let parts = parts_of(&roots[member], Mat4::IDENTITY, Some(&mut rig))?;
                    piece.parts.extend(parts);
                }
                piece.hang_on(rig);
            } else {
                piece.parts = parts_of(root, Mat4::from_translation(-position), None)?;
            }
            for (mesh, material) in &mut piece.parts {
                mesh.cutout = material.images.cutoff > 0.0;
                mesh.tile_without_uvs(material.images.any());
            }
            if !piece.parts.is_empty() {
                pieces.push(piece);
            }
        }
        let animations = nodes.animations(&document, &buffers);
        let animations = bones::named(animations, path);
        if pieces.is_empty() && animations.is_empty() {
            return Err(NO_TRIANGLES.into());
        }
        if let Some(cache) = cache.filter(|_| known.has_written) {
            cache.tidy();
        }
        Ok(Self {
            pieces,
            animations,
            images: known.images,
            notes,
            files,
        })
    }
}

impl Piece {
    /// Puts its parts where the bones are when nothing plays.
    fn hang_on(&mut self, mut rig: Rig) {
        let meshes: Vec<&Mesh> = self.parts.iter().map(|(mesh, _)| mesh).collect();
        rig.face = Face::new(&meshes);
        let joints = rig.joints(&rig.rest());
        for (mesh, _) in &mut self.parts {
            let skin = faces::shaped(mesh, &rig.face, &rig.face.usual).into_owned();
            mesh.follow(&skin, &joints);
        }
        self.rig = Some(Arc::new(rig));
    }
}

/// How the objects of a glTF file hang on each other.
struct Nodes {
    names: Vec<String>,
    /// Those that the scene shows, each after the one that it hangs on.
    order: Vec<(usize, Option<usize>)>,
    rest: Vec<Place>,
}

impl Nodes {
    fn new(document: &gltf::Document, scene: &gltf::Scene) -> Result<Self, String> {
        let names = document
            .nodes()
            .map(|node| node.name().unwrap_or_default().to_owned());
        let rest = document.nodes().map(|node| {
            let (position, rotation, scale) = node.transform().decomposed();
            let rotation = Quat::from_array(rotation);
            Place {
                position: position.into(),
                rotation: upright(rotation),
                scale: scale.into(),
            }
        });
        let mut order = Vec::new();
        let mut waiting: Vec<_> = scene.nodes().map(|node| (node, None)).collect();
        while let Some((node, parent)) = waiting.pop() {
            order.push((node.index(), parent));
            if order.len() > document.nodes().len() {
                return Err("an object is inside itself".into());
            }
            waiting.extend(node.children().map(|child| (child, Some(node.index()))));
        }
        Ok(Self {
            names: bones::unlike(names),
            order,
            rest: rest.collect(),
        })
    }

    /// How what an object hangs on is turned when nothing plays.
    fn hangs(&self, node: usize) -> Quat {
        let parent = |node: usize| self.order.iter().find(|(own, _)| *own == node)?.1;
        let above = std::iter::successors(parent(node), |&node| parent(node));
        let turned = above.fold(Quat::IDENTITY, |below, node| {
            self.rest[node].rotation * below
        });
        turned.normalize()
    }

    fn skeletons(
        &self,
        document: &gltf::Document,
        roots: &[gltf::Node],
        is_coarser: &[bool],
    ) -> Skeletons {
        let mut skeletons = Skeletons::new(document.nodes().len());
        for &(node, parent) in &self.order {
            skeletons.add(node, parent, &self.names[node], self.rest[node]);
        }
        for node in document.nodes().filter(|node| node.mesh().is_some()) {
            skeletons.has_mesh(node.index());
            let shapes = node.mesh().into_iter().flat_map(|mesh| mesh.primitives());
            if shapes
                .flat_map(|part| part.morph_targets())
                .next()
                .is_some()
            {
                skeletons.moves(node.index());
            }
            for joint in node.skin().iter().flat_map(|skin| skin.joints()) {
                skeletons.join(node.index(), joint.index());
            }
        }
        for channel in document.animations().flat_map(|a| a.channels()) {
            skeletons.moves(channel.target().node().index());
        }
        let roots: Vec<_> = roots.iter().map(|root| root.index()).collect();
        skeletons.finish(&roots, is_coarser);
        skeletons
    }

    /// What the vertices of an object's mesh follow, which gets a place in the rig.
    fn follows(
        &self,
        node: &gltf::Node,
        rig: &mut Rig,
        skins: &mut HashMap<usize, u16>,
        buffers: &[gltf::buffer::Data],
    ) -> Result<Follows, String> {
        let bone = |node: usize| {
            let mut bones = rig.bones.iter();
            bones.position(|bone| bone.name == self.names[node])
        };
        let bones = node.skin().and_then(|skin| {
            let bones: Option<Vec<_>> = skin.joints().map(|joint| bone(joint.index())).collect();
            Some((skin, bones?))
        });
        let Some((skin, bones)) = bones else {
            // It moves as a whole.
            let own = bone(node.index()).ok_or("an object has no place")?;
            return Ok(Follows::One(bones::joint(rig, own, Mat4::IDENTITY)?));
        };
        rig.bends = true;
        if let Some(&first) = skins.get(&skin.index()) {
            return Ok(Follows::Several {
                first,
                count: bones.len(),
            });
        }
        let reader = skin.reader(|buffer| buffers.get(buffer.index()).map(|data| &data[..]));
        let inverses = reader.read_inverse_bind_matrices();
        let mut inverses = inverses.into_iter().flatten();
        let mut first = None;
        let count = bones.len();
        for bone in bones {
            let inverse = inverses.next();
            let inverse =
                inverse.map_or(Mat4::IDENTITY, |inverse| Mat4::from_cols_array_2d(&inverse));
            let joint = bones::joint(rig, bone, inverse)?;
            first.get_or_insert(joint);
        }
        let first = first.ok_or("a skin has no bones")?;
        skins.insert(skin.index(), first);
        Ok(Follows::Several { first, count })
    }

    fn animations(
        &self,
        document: &gltf::Document,
        buffers: &[gltf::buffer::Data],
    ) -> Vec<Animation> {
        let animations = document.animations().filter_map(|animation| {
            let mut tracks: Vec<BoneTrack> = Vec::new();
            let mut shapes = Vec::new();
            for channel in animation.channels() {
                if channel.target().property() == gltf::animation::Property::MorphTargetWeights {
                    read_shapes(&channel, buffers, &mut shapes);
                    continue;
                }
                let node = channel.target().node().index();
                let name = &self.names[node];
                let known = tracks.iter().position(|track| track.bone == *name);
                let known = known.unwrap_or_else(|| {
                    tracks.push(BoneTrack {
                        bone: name.clone(),
                        rest: self.rest[node],
                        hangs: self.hangs(node),
                        positions: Keys::default(),
                        rotations: Keys::default(),
                        scales: Keys::default(),
                    });
                    tracks.len() - 1
                });
                read_channel(&channel, buffers, &mut tracks[known]);
            }
            let name = animation.name().unwrap_or_default().to_owned();
            Animation::new(name, tracks, shapes)
        });
        animations.collect()
    }
}

/// Adds the keys of a channel to the track of its bone. What can't be read is left out.
fn read_channel(
    channel: &gltf::animation::Channel,
    buffers: &[gltf::buffer::Data],
    track: &mut BoneTrack,
) {
    use gltf::animation::{Interpolation, util::ReadOutputs};
    let reader = channel.reader(|buffer| buffers.get(buffer.index()).map(|data| &data[..]));
    let (Some(times), Some(values)) = (reader.read_inputs(), reader.read_outputs()) else {
        return;
    };
    let times: Vec<f32> = times.collect();
    let way = channel.sampler().interpolation();
    let vectors = |values: Vec<Vec3>| {
        let (times, values) = match way {
            Interpolation::CubicSpline => bones::without_curves(&times, &values)?,
            _ => (times.clone(), values),
        };
        Keys::new(times, values, way == Interpolation::Step)
            .filter(|keys| keys.values.iter().all(|value| value.is_finite()))
    };
    match values {
        ReadOutputs::Translations(values) => {
            track.positions = vectors(values.map(Vec3::from).collect()).unwrap_or_default();
        }
        ReadOutputs::Scales(values) => {
            track.scales = vectors(values.map(Vec3::from).collect()).unwrap_or_default();
        }
        ReadOutputs::Rotations(values) => {
            let values = values.into_f32().map(Quat::from_array).collect::<Vec<_>>();
            let keys = match way {
                Interpolation::CubicSpline => bones::without_curves(&times, &values),
                _ => Some((times.clone(), values)),
            };
            let keys = keys.and_then(|(times, values)| {
                let values = values.into_iter().map(upright).collect();
                Keys::new(times, values, way == Interpolation::Step)
            });
            track.rotations = keys.unwrap_or_default();
        }
        // See `read_shapes`.
        ReadOutputs::MorphTargetWeights(_) => {}
    }
}

/// What the shapes of a mesh are called. Programs write it where the format has room for anything.
fn shape_names(mesh: &gltf::Mesh) -> Vec<String> {
    let extras = mesh.extras().as_ref();
    let extras = extras.and_then(|text| serde_json::from_str::<serde_json::Value>(text.get()).ok());
    let names = extras
        .as_ref()
        .and_then(|extras| extras["targetNames"].as_array());
    let count = mesh.primitives().map(|part| part.morph_targets().count());
    let name = |index: usize| {
        let name = names.and_then(|names| names.get(index)?.as_str());
        name.map_or_else(|| format!("Shape {}", index + 1), str::to_owned)
    };
    bones::unlike((0..count.max().unwrap_or(0)).map(name))
}

/// Adds how strong an animation makes the shapes of a mesh.
fn read_shapes(
    channel: &gltf::animation::Channel,
    buffers: &[gltf::buffer::Data],
    all: &mut Vec<(String, Keys<f32>)>,
) {
    use gltf::animation::{Interpolation, util::ReadOutputs};
    let Some(mesh) = channel.target().node().mesh() else {
        return;
    };
    let reader = channel.reader(|buffer| buffers.get(buffer.index()).map(|data| &data[..]));
    let (Some(times), Some(ReadOutputs::MorphTargetWeights(values))) =
        (reader.read_inputs(), reader.read_outputs())
    else {
        return;
    };
    let times: Vec<f32> = times.collect();
    let values: Vec<f32> = values.into_f32().collect();
    let way = channel.sampler().interpolation();
    let names = shape_names(&mesh);
    for (shape, name) in names.iter().enumerate() {
        // At each time there is one for each shape.
        let own = values.iter().copied().skip(shape).step_by(names.len());
        let own: Vec<f32> = own.collect();
        let keys = match way {
            Interpolation::CubicSpline => bones::without_curves(&times, &own),
            _ => Some((times.clone(), own)),
        };
        let keys = keys.and_then(|(times, values)| {
            Keys::new(times, values, way == Interpolation::Step)
                .filter(|keys| keys.values.iter().all(|value| value.is_finite()))
        });
        if let Some(keys) = keys
            && !all.iter().any(|(known, _)| known == name)
        {
            all.push((name.clone(), keys));
        }
    }
}

/// Gives a mesh the shapes that its points can go towards.
fn add_shapes(
    mesh: &mut Mesh,
    source: &gltf::Mesh,
    primitive: &gltf::Primitive,
    buffers: &[gltf::buffer::Data],
) {
    let reader = primitive.reader(|buffer| buffers.get(buffer.index()).map(|data| &data[..]));
    // Without directions in the file, every corner of a triangle became a point of its own.
    let count = reader
        .read_positions()
        .map_or(0, |positions| positions.count());
    let has_normals = (reader.read_normals()).is_some_and(|normals| normals.count() == count);
    let corners: Option<Vec<u32>> = match has_normals {
        true => None,
        false => Some(match reader.read_indices() {
            Some(indices) => indices.into_u32().collect(),
            None => (0..count as u32).collect(),
        }),
    };
    let point = |vertex: usize| {
        let corner = |corners: &Vec<u32>| corners.get(vertex).map(|&point| point as usize);
        corners.as_ref().map_or(Some(vertex), corner)
    };
    // A part of a character that is also read without its bones stays as it is.
    if mesh.skin.is_empty() {
        return;
    }
    let names = shape_names(source);
    let usual = source.weights().unwrap_or_default();
    let shapes = reader.read_morph_targets().zip(&names).enumerate();
    for (index, ((positions, normals, _), name)) in shapes {
        let positions: Vec<Vec3> = positions.into_iter().flatten().map(Vec3::from).collect();
        let normals: Option<Vec<Vec3>> = normals
            .filter(|_| has_normals)
            .map(|normals| normals.map(Vec3::from).collect());
        let get = |all: &[Vec3], vertex| {
            let way = point(vertex).and_then(|point| all.get(point));
            way.copied().unwrap_or_default()
        };
        let turned = normals
            .as_ref()
            .map(|normals| |vertex: usize| get(normals, vertex));
        let turned = turned
            .as_ref()
            .map(|turned| turned as &dyn Fn(usize) -> Vec3);
        let mut shape = Shape::new(name, mesh, |vertex| get(&positions, vertex), turned);
        let usual = usual.get(index).copied().filter(|usual| usual.is_finite());
        shape.usual = usual.unwrap_or(0.0);
        if !shape.moves.is_empty() {
            mesh.shapes.push(shape);
        }
    }
}

/// The other files that a model can't be without, in the order in which they are read.
pub fn other_files(path: &Path) -> Result<Vec<PathBuf>, String> {
    let failed = |error: String| format!("Could not read {}: {error}", path.display());
    let ending = path.extension().unwrap_or_default();
    let files = if ending.eq_ignore_ascii_case("fbx") {
        Model::open(path, TextureCache::of_this_computer().as_ref())?.files
    } else {
        let model = gltf::Gltf::open(path).map_err(|error| failed(error.to_string()))?;
        files_beside(path, &model.document)
    };
    Ok(files.into_iter().map(Stamp::path).collect())
}

/// The files with points and images that a glTF file names.
fn files_beside(path: &Path, document: &gltf::Document) -> Vec<Stamp> {
    let buffers = document
        .buffers()
        .filter_map(|buffer| match buffer.source() {
            gltf::buffer::Source::Uri(uri) => Some(uri),
            gltf::buffer::Source::Bin => None,
        });
    let images = document.images().filter_map(|image| match image.source() {
        gltf::image::Source::Uri { uri, .. } => Some(uri),
        gltf::image::Source::View { .. } => None,
    });
    let folder = path.parent().unwrap_or(Path::new(""));
    let uris = buffers
        .chain(images)
        .filter(|uri| !uri.starts_with("data:"));
    uris.map(|uri| Stamp::of(place_of(folder, uri))).collect()
}

/// The file that a glTF file in this folder means.
fn place_of(folder: &Path, uri: &str) -> PathBuf {
    match uri.strip_prefix("file:") {
        Some(whole) => whole.strip_prefix("//").unwrap_or(whole).into(),
        None => folder.join(without_percents(uri)),
    }
}

/// What a glTF file is made of.
type Imported = (
    gltf::Document,
    Vec<gltf::buffer::Data>,
    Vec<gltf::image::Data>,
);

/// Like `gltf::import`, which can't read the files of an exported game.
fn import(path: &Path) -> Result<Imported, String> {
    let failed = |error: gltf::Error| error.to_string();
    let folder = path.parent().unwrap_or(Path::new(""));
    let source = packed::open(path).map_err(|error| error.to_string())?;
    let model = gltf::Gltf::from_reader(std::io::BufReader::new(source)).map_err(failed)?;
    let (document, mut blob) = (model.document, model.blob);
    let read = |uri: &str| {
        let place = place_of(folder, uri);
        packed::read(&place).map_err(|error| format!("{}: {error}", place.display()))
    };
    let mut buffers = Vec::new();
    for buffer in document.buffers() {
        let data = match buffer.source() {
            gltf::buffer::Source::Uri(uri) if !uri.starts_with("data:") => {
                let mut bytes = read(uri)?;
                bytes.resize(bytes.len().next_multiple_of(4), 0);
                gltf::buffer::Data(bytes)
            }
            inside => {
                gltf::buffer::Data::from_source_and_blob(inside, None, &mut blob).map_err(failed)?
            }
        };
        if data.len() < buffer.length() {
            return Err("its file with points is too short".into());
        }
        buffers.push(data);
    }
    let mut images = Vec::new();
    for image in document.images() {
        images.push(match image.source() {
            gltf::image::Source::Uri { uri, mime_type } if !uri.starts_with("data:") => {
                picture(&read(uri)?, uri, mime_type)?
            }
            inside => {
                gltf::image::Data::from_source(inside, Some(folder), &buffers).map_err(failed)?
            }
        });
    }
    Ok((document, buffers, images))
}

/// The pixels of an image that a glTF file names. Only PNG and JPEG files are allowed there.
fn picture(bytes: &[u8], uri: &str, kind: Option<&str>) -> Result<gltf::image::Data, String> {
    let kind = kind.or(match uri.rsplit('.').next() {
        Some("png") => Some("image/png"),
        Some("jpg" | "jpeg") => Some("image/jpeg"),
        _ => None,
    });
    let kind = match kind {
        Some("image/png") => Some(ImageFormat::Png),
        Some("image/jpeg") => Some(ImageFormat::Jpeg),
        _ => image::guess_format(bytes).ok(),
    };
    let kind = kind.filter(|kind| [ImageFormat::Png, ImageFormat::Jpeg].contains(kind));
    let kind = kind.ok_or_else(|| format!("{uri} is neither a PNG nor a JPEG file"))?;
    let image = image::load_from_memory_with_format(bytes, kind);
    let image = image.map_err(|error| format!("{uri}: {error}"))?;
    let (width, height) = (image.width(), image.height());
    let format = match &image {
        DynamicImage::ImageLuma8(_) => Format::R8,
        DynamicImage::ImageLumaA8(_) => Format::R8G8,
        DynamicImage::ImageRgb8(_) => Format::R8G8B8,
        DynamicImage::ImageRgba8(_) => Format::R8G8B8A8,
        DynamicImage::ImageLuma16(_) => Format::R16,
        DynamicImage::ImageLumaA16(_) => Format::R16G16,
        DynamicImage::ImageRgb16(_) => Format::R16G16B16,
        DynamicImage::ImageRgba16(_) => Format::R16G16B16A16,
        _ => return Err(format!("{uri} is an image of a kind that can't be read")),
    };
    Ok(gltf::image::Data {
        pixels: image.into_bytes(),
        format,
        width,
        height,
    })
}

/// Puts back what a URI has as numbers, such as `%20` for a space.
fn without_percents(uri: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = uri.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let code = after
            .get(..2)
            .and_then(|code| std::str::from_utf8(code).ok());
        let code = code.and_then(|code| u8::from_str_radix(code, 16).ok());
        let (byte, left) = match code.filter(|_| first == b'%') {
            Some(code) => (code, &after[2..]),
            None => (first, after),
        };
        bytes.push(byte);
        rest = left;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn mesh(
    primitive: &gltf::Primitive,
    buffers: &[gltf::buffer::Data],
    place: Mat4,
    follows: Option<Follows>,
) -> Result<Mesh, String> {
    let reader = primitive.reader(|buffer| buffers.get(buffer.index()).map(|data| &data[..]));
    let positions = reader.read_positions().ok_or("a mesh has no points")?;
    let positions: Vec<_> = positions
        .map(|point| place.transform_point3(point.into()))
        .collect();
    if !positions.iter().all(|point| point.is_finite()) {
        return Err("a mesh has a number that is too large".into());
    }
    let mut indices: Vec<u32> = match reader.read_indices() {
        Some(indices) => indices.into_u32().collect(),
        None => (0..positions.len() as u32).collect(),
    };
    indices.truncate(indices.len() / 3 * 3);
    if indices
        .iter()
        .any(|&index| index as usize >= positions.len())
    {
        return Err("a mesh refers to points that it doesn't have".into());
    }
    let turn = Mat3::from_mat4(place);
    if turn.determinant() < 0.0 {
        // A mirrored mesh would be inside out.
        for triangle in indices.as_chunks_mut::<3>().0 {
            triangle.swap(1, 2);
        }
    }
    // All images of a material are expected to use the same places.
    let material = primitive.material();
    let image = material.pbr_metallic_roughness().base_color_texture();
    let moved = image.as_ref().and_then(|image| image.texture_transform());
    let set = image.as_ref().map_or(0, |image| image.tex_coord());
    let set = moved.as_ref().and_then(|m| m.tex_coord()).unwrap_or(set);
    let moved = moved.map_or(Affine2::IDENTITY, |moved| {
        // The angle in the file goes the other way around, because v points down.
        let (scale, offset) = (moved.scale().into(), moved.offset().into());
        Affine2::from_scale_angle_translation(scale, -moved.rotation(), offset)
    });
    let uvs: Option<Vec<[f32; 2]>> = reader.read_tex_coords(set).map(|uvs| {
        let uvs = uvs.into_f32();
        uvs.map(|uv| moved.transform_point2(uv.into()).into())
            .collect()
    });
    let uvs = uvs.filter(|uvs| uvs.len() == positions.len());
    let normals: Option<Vec<Vec3>> = reader.read_normals().map(|normals| {
        let turn = turn.inverse().transpose();
        normals
            .map(|normal| (turn * Vec3::from(normal)).normalize_or(Vec3::Y))
            .collect()
    });
    let follow = follows.map(|follows| follows.of_vertices(&reader, positions.len()));
    let corners = indices.clone();
    let is_flat = normals.as_ref().is_none_or(|n| n.len() != positions.len());
    let mut mesh = match normals.filter(|normals| normals.len() == positions.len()) {
        Some(normals) => Mesh::new(positions.iter().copied().zip(normals), indices, uvs),
        // Without directions, every triangle is flat.
        None => {
            let flat = indices.as_chunks::<3>().0.iter().flat_map(|triangle| {
                let [a, b, c] = triangle.map(|index| positions[index as usize]);
                let normal = (b - a).cross(c - a).normalize_or(Vec3::Y);
                [a, b, c].map(|point| (point, normal))
            });
            let uvs = uvs.map(|uvs| indices.iter().map(|&index| uvs[index as usize]).collect());
            Mesh::new(flat, (0..indices.len() as u32).collect(), uvs)
        }
    };
    if let Some(follow) = follow {
        let vertices = mesh.vertices.iter().enumerate();
        let skin = vertices.map(|(index, vertex)| {
            let source = if is_flat {
                corners[index] as usize
            } else {
                index
            };
            let (position, normal) = (vertex.position.into(), vertex.normal.into());
            SkinVertex::new(position, normal, follow[source].iter().copied())
        });
        mesh.skin = skin.collect();
    }
    mesh.two_sided = material.double_sided();
    mesh.name = material.name().unwrap_or_default().to_owned();
    Ok(mesh)
}

#[cfg(test)]
pub mod tests {
    pub use super::fbx::tests::SQUARE as FBX_SQUARE;
    use super::*;
    use std::{fs, path::PathBuf};

    /// A square of two triangles, 2 wide, moved up by 3, with a 2 x 2 image on it.
    pub fn write_square(name: &str, indices: [u16; 6]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("maximus-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let corners = [[-1.0f32, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        let mut data = Vec::new();
        for [x, y] in corners {
            data.extend(bytemuck::bytes_of(&[x, y, 0.0]));
        }
        for [x, y] in corners {
            data.extend(bytemuck::bytes_of(&[x * 0.5 + 0.5, 0.5 - y * 0.5]));
        }
        data.extend(bytemuck::bytes_of(&indices));
        fs::write(dir.join("square.bin"), &data).unwrap();
        let mut png = png::Encoder::new(fs::File::create(dir.join("a.png")).unwrap(), 2, 2);
        png.set_color(png::ColorType::Rgb);
        let pixels = [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
        png.write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
        let path = dir.join("square.gltf");
        let text = r#"{"asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0, "translation": [0, 3, 0]}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "TEXCOORD_0": 1},
                "indices": 2, "material": 0}]}],
            "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0},
                "metallicFactor": 0, "roughnessFactor": 0.5}, "alphaMode": "MASK"}],
            "textures": [{"source": 0}], "images": [{"uri": "a.png"}],
            "buffers": [{"uri": "square.bin", "byteLength": 92}],
            "bufferViews": [{"buffer": 0, "byteLength": 48},
                {"buffer": 0, "byteOffset": 48, "byteLength": 32},
                {"buffer": 0, "byteOffset": 80, "byteLength": 12}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3",
                    "min": [-1, -1, 0], "max": [1, 1, 0]},
                {"bufferView": 1, "componentType": 5126, "count": 4, "type": "VEC2"},
                {"bufferView": 2, "componentType": 5123, "count": 6, "type": "SCALAR"}]}"#;
        fs::write(&path, text).unwrap();
        path
    }

    /// Files with a pillar of two bones, 2 high: `pillar.gltf` stands still in "Idle" and bends to -x in
    /// "Lean", which also takes it 2 away along z, and `wave.gltf` only has an animation to the other side.
    /// Each takes a second.
    pub fn write_pillar(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("maximus-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut data: Vec<u8> = Vec::new();
        let (mut views, mut accessors) = (Vec::new(), Vec::new());
        let mut add = |bytes: &[u8], component: u32, count: usize, kind: &str, high: f32| {
            views.push(serde_json::json!({
                "buffer": 0, "byteOffset": data.len(), "byteLength": bytes.len()
            }));
            data.extend(bytes);
            data.resize(data.len().next_multiple_of(4), 0);
            accessors.push(serde_json::json!({
                "bufferView": views.len() - 1, "componentType": component, "count": count,
                "type": kind, "min": [-0.25, 0.0, -0.25], "max": [0.25, high, 0.25]
            }));
            if kind != "VEC3" {
                let last = accessors.last_mut().unwrap().as_object_mut().unwrap();
                last.retain(|name, _| name != "min" && name != "max");
            }
            if kind == "SCALAR" && component == 5126 {
                accessors.last_mut().unwrap()["min"] = serde_json::json!([0.0]);
                accessors.last_mut().unwrap()["max"] = serde_json::json!([high]);
            }
            accessors.len() - 1
        };
        // Four sides of rings that are 0.25 apart.
        const RINGS: u16 = 9;
        let (mut places, mut normals) = (Vec::new(), Vec::new());
        let (mut joints, mut weights, mut indices) = (Vec::new(), Vec::new(), Vec::new());
        for side in 0..4_u16 {
            let angle = f32::from(side) * std::f32::consts::FRAC_PI_2;
            let (x, z) = (angle.cos().round(), angle.sin().round());
            for ring in 0..RINGS {
                let y = f32::from(ring) * 0.25;
                for edge in [-1.0, 1.0] {
                    places.push([(x - z * edge) * 0.25, y, (z + x * edge) * 0.25]);
                    normals.push([x, 0.0, z]);
                    let upper = (y - 0.75).clamp(0.0, 0.5) * 2.0;
                    joints.push([0_u8, 1, 0, 0]);
                    weights.push([1.0 - upper, upper, 0.0, 0.0]);
                }
                if ring + 1 < RINGS {
                    let first = (side * RINGS + ring) * 2;
                    indices.extend([0, 2, 1, 1, 2, 3].map(|corner| first + corner));
                }
            }
        }
        let count = places.len();
        let places = add(bytemuck::cast_slice(&places), 5126, count, "VEC3", 2.0);
        let normals = add(bytemuck::cast_slice(&normals), 5126, count, "VEC3", 1.0);
        let joints = add(bytemuck::cast_slice(&joints), 5121, count, "VEC4", 0.0);
        let weights = add(bytemuck::cast_slice(&weights), 5126, count, "VEC4", 0.0);
        let length = indices.len();
        let indices = add(bytemuck::cast_slice(&indices), 5123, length, "SCALAR", 0.0);
        let inverse = [0.0, -1.0].map(|y| glam::Mat4::from_translation(glam::Vec3::Y * y));
        let inverse = add(bytemuck::cast_slice(&inverse), 5126, 2, "MAT4", 0.0);
        let times = add(
            bytemuck::cast_slice(&[0.0_f32, 1.0]),
            5126,
            2,
            "SCALAR",
            1.0,
        );
        let angle = std::f32::consts::FRAC_PI_2;
        let [none, left, right] = [0.0, angle, -angle].map(glam::Quat::from_rotation_z);
        let still = add(bytemuck::cast_slice(&[none, none]), 5126, 2, "VEC4", 0.0);
        let left = add(bytemuck::cast_slice(&[none, left]), 5126, 2, "VEC4", 0.0);
        let right = add(bytemuck::cast_slice(&[none, right]), 5126, 2, "VEC4", 0.0);
        let way = [[0.0_f32; 3], [0.0, 0.0, 2.0]];
        let way = add(bytemuck::cast_slice(&way), 5126, 2, "VEC3", 2.0);
        let turn = |name: &str, values: usize, moves: bool| {
            let mut channels = vec![serde_json::json!({
                "sampler": 0, "target": { "node": 2, "path": "rotation" }
            })];
            if moves {
                channels.push(serde_json::json!({
                    "sampler": 1, "target": { "node": 1, "path": "translation" }
                }));
            }
            serde_json::json!({
                "name": name, "channels": channels,
                "samplers": [{ "input": times, "output": values }, { "input": times, "output": way }]
            })
        };
        let mut file = serde_json::json!({
            "asset": { "version": "2.0" }, "scene": 0,
            "scenes": [{ "nodes": [0, 3] }],
            "nodes": [
                { "name": "Armature", "children": [1] },
                { "name": "Hips", "children": [2] },
                { "name": "Spine", "translation": [0, 1, 0] },
                { "name": "Pillar", "mesh": 0, "skin": 0 }
            ],
            "meshes": [{ "primitives": [{
                "attributes": { "POSITION": places, "NORMAL": normals, "JOINTS_0": joints, "WEIGHTS_0": weights },
                "indices": indices
            }] }],
            "skins": [{ "joints": [1, 2], "inverseBindMatrices": inverse }],
            "animations": [turn("Armature|Lean", left, true), turn("Idle", still, false)],
            "buffers": [{ "uri": "pillar.bin", "byteLength": data.len() }],
            "bufferViews": views, "accessors": accessors
        });
        fs::write(dir.join("pillar.bin"), &data).unwrap();
        let path = dir.join("pillar.gltf");
        fs::write(&path, file.to_string()).unwrap();
        file["scenes"][0]["nodes"] = serde_json::json!([0]);
        file["nodes"].as_array_mut().unwrap().pop();
        file["animations"] = serde_json::json!([turn("mixamo.com", right, false)]);
        for unused in ["meshes", "skins"] {
            file.as_object_mut().unwrap().remove(unused);
        }
        fs::write(dir.join("wave.gltf"), file.to_string()).unwrap();
        path
    }

    /// Someone 1.8 m tall made of boxes, with the bones and names of Mixamo, arms out to the sides, who looks
    /// along z. They stand in "Idle" and walk 1.5 m in a second in "Walk".
    pub fn write_person(name: &str) -> PathBuf {
        use glam::{Mat4, Quat, Vec3, vec3};
        let dir = std::env::temp_dir().join(format!("maximus-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // The bone, what it hangs on, where it is, and the ends of its box.
        type Part = (&'static str, usize, [f32; 3], [f32; 3], [f32; 3]);
        let mut parts: Vec<Part> = vec![
            (
                "Hips",
                0,
                [0.0, 1.0, 0.0],
                [-0.16, 0.9, -0.1],
                [0.16, 1.08, 0.1],
            ),
            (
                "Spine",
                0,
                [0.0, 1.1, 0.0],
                [-0.17, 1.08, -0.11],
                [0.17, 1.45, 0.11],
            ),
            (
                "Head",
                1,
                [0.0, 1.5, 0.0],
                [-0.09, 1.5, -0.1],
                [0.09, 1.8, 0.1],
            ),
        ];
        for (left, side) in [(true, 1.0), (false, -1.0)] {
            let own =
                |left_name: &'static str, right_name| if left { left_name } else { right_name };
            let first = parts.len();
            let across = |near: f32, far: f32, y: [f32; 2], z: [f32; 2]| {
                let x = [near * side, far * side];
                let low = [x[0].min(x[1]), y[0], z[0]];
                (low, [x[0].max(x[1]), y[1], z[1]])
            };
            let mut add = |name, on, at: [f32; 3], (low, high): ([f32; 3], [f32; 3])| {
                parts.push((name, on, [at[0] * side, at[1], at[2]], low, high));
            };
            let (arm, leg) = ([1.36, 1.46], [-0.05, 0.05]);
            add(
                own("LeftArm", "RightArm"),
                1,
                [0.2, 1.41, 0.0],
                across(0.2, 0.47, arm, leg),
            );
            add(
                own("LeftForeArm", "RightForeArm"),
                first,
                [0.48, 1.41, 0.0],
                across(0.48, 0.73, arm, leg),
            );
            add(
                own("LeftUpLeg", "RightUpLeg"),
                0,
                [0.1, 0.92, 0.0],
                across(0.03, 0.17, [0.5, 0.9], [-0.07, 0.07]),
            );
            add(
                own("LeftLeg", "RightLeg"),
                first + 2,
                [0.1, 0.5, 0.0],
                across(0.05, 0.15, [0.1, 0.5], leg),
            );
            add(
                own("LeftFoot", "RightFoot"),
                first + 3,
                [0.1, 0.09, 0.0],
                across(0.05, 0.15, [0.0, 0.09], [-0.07, 0.18]),
            );
        }
        let mut data: Vec<u8> = Vec::new();
        let (mut views, mut accessors) = (Vec::new(), Vec::new());
        let mut add = |bytes: &[u8],
                       component: u32,
                       count: usize,
                       kind: &str,
                       ends: Option<[Vec3; 2]>| {
            views.push(serde_json::json!({
                "buffer": 0, "byteOffset": data.len(), "byteLength": bytes.len()
            }));
            data.extend(bytes);
            data.resize(data.len().next_multiple_of(4), 0);
            let mut accessor = serde_json::json!({
                "bufferView": views.len() - 1, "componentType": component, "count": count, "type": kind
            });
            if let Some([low, high]) = ends {
                let few = if kind == "SCALAR" { 1 } else { 3 };
                accessor["min"] = serde_json::json!(low.to_array()[..few]);
                accessor["max"] = serde_json::json!(high.to_array()[..few]);
            }
            accessors.push(accessor);
            accessors.len() - 1
        };
        let (mut places, mut normals, mut joints) = (Vec::new(), Vec::new(), Vec::new());
        let mut indices: Vec<u16> = Vec::new();
        for (joint, (.., low, high)) in parts.iter().enumerate() {
            let ends = [Vec3::from(*low), Vec3::from(*high)];
            for axis in 0..3 {
                for way in 0..2 {
                    let first = places.len() as u16;
                    for corner in 0..4 {
                        let mut at = [0; 3];
                        at[axis] = way;
                        at[(axis + 1) % 3] = corner & 1;
                        at[(axis + 2) % 3] = corner >> 1;
                        places.push([0, 1, 2].map(|axis| ends[at[axis]][axis]));
                        let mut normal = [0.0_f32; 3];
                        normal[axis] = way as f32 * 2.0 - 1.0;
                        normals.push(normal);
                        joints.push([joint as u8, 0, 0, 0]);
                    }
                    let order = if way == 1 {
                        [0, 1, 2, 2, 1, 3]
                    } else {
                        [0, 2, 1, 1, 2, 3]
                    };
                    indices.extend(order.map(|corner| first + corner));
                }
            }
        }
        let count = places.len();
        let weights = vec![[1.0_f32, 0.0, 0.0, 0.0]; count];
        let ends = Some([vec3(-0.73, 0.0, -0.11), vec3(0.73, 1.8, 0.18)]);
        let places = add(bytemuck::cast_slice(&places), 5126, count, "VEC3", ends);
        let normals = add(bytemuck::cast_slice(&normals), 5126, count, "VEC3", None);
        let joints = add(bytemuck::cast_slice(&joints), 5121, count, "VEC4", None);
        let weights = add(bytemuck::cast_slice(&weights), 5126, count, "VEC4", None);
        let length = indices.len();
        let indices = add(bytemuck::cast_slice(&indices), 5123, length, "SCALAR", None);
        let inverse: Vec<_> = (parts.iter())
            .map(|part| Mat4::from_translation(-Vec3::from(part.2)))
            .collect();
        let inverse = add(
            bytemuck::cast_slice(&inverse),
            5126,
            parts.len(),
            "MAT4",
            None,
        );
        let times = [0.0_f32, 0.25, 0.5, 0.75, 1.0];
        let ends = Some([Vec3::ZERO, Vec3::ONE]);
        let times = add(bytemuck::cast_slice(&times), 5126, 5, "SCALAR", ends);
        let way = [0.0, 0.25, 0.5, 0.75, 1.0].map(|part| vec3(0.0, 1.0, part * 1.5));
        let way = add(bytemuck::cast_slice(&way), 5126, 5, "VEC3", None);
        let mut samplers = vec![serde_json::json!({ "input": times, "output": way })];
        let mut channels = vec![serde_json::json!({
            "sampler": 0, "target": { "node": 0, "path": "translation" }
        })];
        let mut idle = Vec::new();
        // Arms down, and legs that swing against each other.
        let swings = [
            ("LeftArm", -1.3, 0.0),
            ("RightArm", 1.3, 0.0),
            ("LeftUpLeg", 0.0, 0.5),
            ("RightUpLeg", 0.0, -0.5),
        ];
        for (bone, down, swing) in swings {
            let node = parts.iter().position(|part| part.0 == bone).unwrap();
            let turns = [0.0, 1.0, 0.0, -1.0, 0.0]
                .map(|part: f32| Quat::from_rotation_z(down) * Quat::from_rotation_x(part * swing));
            let output = add(bytemuck::cast_slice(&turns), 5126, 5, "VEC4", None);
            samplers.push(serde_json::json!({ "input": times, "output": output }));
            let channel = serde_json::json!({
                "sampler": samplers.len() - 1, "target": { "node": node, "path": "rotation" }
            });
            if swing == 0.0 {
                idle.push(channel.clone());
            }
            channels.push(channel);
        }
        let mut nodes: Vec<_> = (parts.iter().enumerate())
            .map(|(index, &(name, on, at, ..))| {
                let from = if index == 0 {
                    Vec3::ZERO
                } else {
                    Vec3::from(parts[on].2)
                };
                let below =
                    (1..parts.len()).filter(|other| parts[*other].1 == index && index != *other);
                let below: Vec<_> = below.collect();
                let at = (Vec3::from(at) - from).to_array();
                let mut node =
                    serde_json::json!({ "name": format!("mixamorig:{name}"), "translation": at });
                if !below.is_empty() {
                    node["children"] = serde_json::json!(below);
                }
                node
            })
            .collect();
        nodes.push(serde_json::json!({ "name": "Person", "mesh": 0, "skin": 0 }));
        let file = serde_json::json!({
            "asset": { "version": "2.0" }, "scene": 0,
            "scenes": [{ "nodes": [0, parts.len()] }],
            "nodes": nodes,
            "meshes": [{ "primitives": [{
                "attributes": { "POSITION": places, "NORMAL": normals, "JOINTS_0": joints, "WEIGHTS_0": weights },
                "indices": indices
            }] }],
            "skins": [{ "joints": (0..parts.len()).collect::<Vec<_>>(), "inverseBindMatrices": inverse }],
            "animations": [
                { "name": "Idle", "channels": idle, "samplers": samplers },
                { "name": "Walk", "channels": channels, "samplers": samplers }
            ],
            "buffers": [{ "uri": "person.bin", "byteLength": data.len() }],
            "bufferViews": views, "accessors": accessors
        });
        fs::write(dir.join("person.bin"), &data).unwrap();
        let path = dir.join("person.gltf");
        fs::write(&path, file.to_string()).unwrap();
        path
    }

    /// The same pillar with a face: in "Lean", its shape "Bulge" gets as strong as the seconds that passed,
    /// and each of its points then is that many meters further out. Its shape "Blink" does the same to them.
    pub fn write_pillar_with_face(name: &str) -> PathBuf {
        let path = write_pillar(name);
        let text = fs::read_to_string(&path).unwrap();
        let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
        let out = file["meshes"][0]["primitives"][0]["attributes"]["NORMAL"].clone();
        let shape = serde_json::json!({ "POSITION": out });
        file["meshes"][0]["primitives"][0]["targets"] = serde_json::json!([shape, shape]);
        file["meshes"][0]["extras"] = serde_json::json!({ "targetNames": ["Bulge", "Blink"] });
        // One number for each shape at each of two times: 0, 0, 1 and 0.
        let bytes = bytemuck::cast_slice::<f32, u8>(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]).to_vec();
        fs::write(path.with_file_name("face.bin"), &bytes).unwrap();
        let mut add = |list: &str, one| {
            let list = file[list].as_array_mut().unwrap();
            list.push(one);
            list.len() - 1
        };
        let buffer = add(
            "buffers",
            serde_json::json!({ "uri": "face.bin", "byteLength": 24 }),
        );
        let view = serde_json::json!({ "buffer": buffer, "byteLength": 24 });
        let view = add("bufferViews", view);
        let mut accessor = |offset: usize, count: usize| {
            let one = serde_json::json!({
                "bufferView": view, "byteOffset": offset, "componentType": 5126, "count": count,
                "type": "SCALAR", "min": [0.0], "max": [1.0]
            });
            add("accessors", one)
        };
        let (values, times) = (accessor(0, 4), accessor(16, 2));
        let lean = &mut file["animations"][0];
        let samplers = lean["samplers"].as_array_mut().unwrap();
        samplers.push(serde_json::json!({ "input": times, "output": values }));
        let sampler = samplers.len() - 1;
        let channel = serde_json::json!({
            "sampler": sampler, "target": { "node": 3, "path": "weights" }
        });
        lean["channels"].as_array_mut().unwrap().push(channel);
        fs::write(&path, file.to_string()).unwrap();
        path
    }

    #[test]
    fn a_face_and_its_animations_are_read() {
        let path = write_pillar_with_face("face");
        let text = fs::read_to_string(&path).unwrap();
        let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
        file["meshes"][0]["weights"] = serde_json::json!([0.0, 0.25]);
        fs::write(&path, file.to_string()).unwrap();
        let model = Model::read(&path, None).unwrap();
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        let piece = &model.pieces[0];
        let rig = piece.rig.as_ref().unwrap();
        assert_eq!(rig.face.shapes, ["Bulge", "Blink"]);
        assert!(rig.face.can_blink() && !rig.face.can_talk());
        let (mesh, _) = &piece.parts[0];
        let keys = &model.animations[0].shapes;
        assert_eq!(keys[0].0, "Bulge");
        assert_eq!(keys[0].1.values, [0.0, 1.0]);
        assert_eq!(keys[1].1.values, [0.0, 0.0]);
        let skin = crate::faces::shaped(mesh, &rig.face, &[0.5, 0.0]);
        // The file says that it blinks a bit when nothing plays.
        assert_eq!(rig.face.usual, [0.0, 0.25]);
        for (moved, own) in skin.iter().zip(&mesh.skin) {
            let [moved_to, from, out] =
                [moved.position, own.position, own.normal].map(glam::Vec3::from);
            assert!(moved_to.distance(from + out * 0.5) < 1e-5);
            // Each side stays flat.
            assert!(glam::Vec3::from(moved.normal).distance(out) < 1e-3);
        }
    }

    #[test]
    fn parts_of_a_character_with_faces_are_read_without_bones_too() {
        let path = write_pillar_with_face("face-parts");
        let text = fs::read_to_string(&path).unwrap();
        let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
        file["scenes"][0]["nodes"] = serde_json::json!([0, 3, 4]);
        let hat = serde_json::json!({ "name": "Hat", "mesh": 0, "skin": 0 });
        file["nodes"].as_array_mut().unwrap().push(hat);
        fs::write(&path, file.to_string()).unwrap();
        let model = Model::read(&path, None).unwrap();
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        let shapes = model
            .pieces
            .iter()
            .map(|piece| piece.parts[0].0.shapes.len());
        assert_eq!(shapes.collect::<Vec<_>>(), [0, 0, 2]);
    }

    /// The same pillar, whose only material has a name.
    pub fn write_pillar_of(name: &str, material: &str) -> PathBuf {
        let path = write_pillar(name);
        let text = fs::read_to_string(&path).unwrap();
        let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
        file["materials"] = serde_json::json!([{ "name": material }]);
        file["meshes"][0]["primitives"][0]["material"] = serde_json::json!(0);
        fs::write(&path, file.to_string()).unwrap();
        path
    }

    #[test]
    fn a_character_of_several_meshes_is_one_and_old_scenes_keep_their_pieces() {
        let path = write_pillar("parts");
        let text = fs::read_to_string(&path).unwrap();
        let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
        file["scenes"][0]["nodes"] = serde_json::json!([0, 3, 4]);
        let hat = serde_json::json!({ "name": "Hat", "mesh": 0, "skin": 0 });
        file["nodes"].as_array_mut().unwrap().push(hat);
        fs::write(&path, file.to_string()).unwrap();
        let model = Model::read(&path, None).unwrap();
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        let pieces = model.pieces.iter();
        let pieces = pieces.map(|piece| (piece.coarser, piece.parts.len(), piece.rig.is_some()));
        let expected = [(true, 1, false), (true, 1, false), (false, 2, true)];
        assert_eq!(pieces.collect::<Vec<_>>(), expected);
    }

    #[test]
    fn a_skeleton_and_its_animations_are_read() {
        let path = write_pillar("bones");
        let model = Model::read(&path, None).unwrap();
        let more = Model::read(&path.with_file_name("wave.gltf"), None).unwrap();
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        // The skeleton and its mesh are one thing, although the file has them next to each other.
        assert_eq!(model.pieces.len(), 1);
        let piece = &model.pieces[0];
        let rig = piece.rig.as_ref().unwrap();
        assert!(rig.bends && rig.joints.len() >= 2);
        let names = |model: &Model| {
            let all = model.animations.iter();
            all.map(|one| one.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(names(&model), ["Lean", "Idle"]);
        assert!(more.pieces.is_empty() && names(&more) == ["wave"]);
        let (mesh, _) = &piece.parts[0];
        assert_eq!(mesh.skin.len(), mesh.vertices.len());
        // Without an animation, nothing is somewhere else than in the file.
        let highest = |pose: &crate::skeleton::Pose| {
            let joints = rig.joints(pose);
            let places = mesh.skin.iter().map(|vertex| vertex.moved(&joints).0);
            places.fold(
                [glam::Vec3::NEG_INFINITY, glam::Vec3::INFINITY],
                |[high, low], place| [high.max(place), low.min(place)],
            )
        };
        let [high, low] = highest(&rig.rest());
        assert!((high.y - low.y - 2.0).abs() < 1e-3, "{low} {high}");
        // Bent by 90 degrees, its upper half lies on its side, and it stays in its place.
        let clip = crate::skeleton::Clip::new(&model.animations[0], rig, true).unwrap();
        let mut pose = rig.rest();
        clip.apply(1.0, rig, &mut pose);
        let [bent, lowest] = highest(&pose);
        assert!((lowest.x - low.x + 0.75).abs() < 0.02, "{lowest}");
        assert!(
            (bent.z - high.z).abs() < 0.02 && bent.y - low.y < 1.4,
            "{bent}"
        );
        let goes = crate::skeleton::Clip::new(&model.animations[0], rig, false).unwrap();
        goes.apply(1.0, rig, &mut pose);
        assert!((highest(&pose)[0].z - high.z - 2.0).abs() < 0.02);
    }

    #[test]
    fn only_the_most_detailed_level_is_kept() {
        let names = [
            "Rock_LOD1",
            "rock_lod0",
            "Bush.LOD2",
            "Bush.LOD1",
            "Melod2",
            "Melod1",
        ];
        assert_eq!(
            coarser(names.into_iter()),
            [true, false, true, false, false, false]
        );
        assert_eq!(
            coarser(["LOD0", "LOD1", "Rock"].into_iter()),
            [false, true, false]
        );
    }

    #[test]
    fn simpler_versions_in_a_file_get_no_object() {
        let path = write_square("levels", [0, 1, 2, 0, 2, 3]);
        let text = fs::read_to_string(&path).unwrap();
        let text = text
            .replace(r#""nodes": [0]}]"#, r#""nodes": [0, 1]}]"#)
            .replace(
                r#""nodes": [{"mesh": 0, "translation": [0, 3, 0]}]"#,
                r#""nodes": [{"name": "a_LOD1", "mesh": 0}, {"name": "a_LOD0", "mesh": 0}]"#,
            );
        fs::write(&path, text).unwrap();
        let model = Model::open(&path, None).unwrap();
        let pieces: Vec<_> = model.pieces.iter().map(|piece| piece.coarser).collect();
        assert_eq!(pieces, [true, false]);
        assert_eq!(model.notes, [ONE_LEVEL]);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_file_becomes_a_mesh_with_an_image() {
        let path = write_square("good", [0, 1, 2, 0, 2, 3]);
        let model = Model::open(&path, None).unwrap();
        let [piece] = &model.pieces[..] else {
            panic!("one piece");
        };
        assert_eq!(piece.position, Vec3::Y * 3.0);
        let (mesh, material) = &piece.parts[0];
        assert_eq!(
            mesh.corners(),
            [Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)]
        );
        // The file has no directions, so they come from the triangles.
        assert_eq!(mesh.vertices[0].normal, [0.0, 0.0, 1.0]);
        assert_eq!(mesh.uvs.len(), mesh.vertices.len());
        assert_eq!((material.roughness, material.metallic), (0.5, 0.0));
        assert_eq!(material.images.color, Some(0));
        assert_eq!(model.images[0].size(), 2);
        assert!(model.images[0].pixels(0)[0] >= 254);
        assert_eq!(model.images[0].pixels(0)[1..4], [0, 0, 255]);
        assert!(mesh.cutout && material.images.cutoff == 0.5);
        assert!(model.notes.is_empty());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn an_image_that_is_used_in_two_ways_is_read_twice() {
        let path = write_square("twice", [0, 1, 2, 0, 2, 3]);
        let text = fs::read_to_string(&path).unwrap();
        let text = text.replace(
            r#""alphaMode": "MASK""#,
            r#""alphaMode": "MASK", "normalTexture": {"index": 0}"#,
        );
        fs::write(&path, text).unwrap();
        let model = Model::open(&path, None).unwrap();
        let images = model.pieces[0].parts[0].1.images;
        assert_eq!((images.color, images.normal), (Some(0), Some(1)));
        assert_eq!(model.images.len(), 2);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn what_glows_keeps_its_color_and_strength() {
        let path = write_square("glow", [0, 1, 2, 0, 2, 3]);
        let plain = fs::read_to_string(&path).unwrap();
        let read = |extra: &str, keeps_image: bool| {
            let image = r#""baseColorTexture": {"index": 0},"#;
            let start = r#""materials": [{"#;
            let text = plain.replace(start, &format!("{start}{extra}, "));
            let text = if keeps_image {
                text
            } else {
                text.replace(image, "")
            };
            fs::write(&path, text).unwrap();
            let model = Model::open(&path, None).unwrap();
            let material = model.pieces[0].parts[0].1;
            (material.color, material.emission, model.notes)
        };
        let lamp = r#""emissiveFactor": [1, 0.5, 0.25], "extensions":
            {"KHR_materials_emissive_strength": {"emissiveStrength": 8}}"#;
        assert_eq!(read(lamp, false), (Vec3::new(1.0, 0.5, 0.25), 8.0, vec![]));
        let sign = r#""emissiveFactor": [0, 0.5, 0]"#;
        assert_eq!(read(sign, false), (Vec3::Y, 0.5, vec![]));
        assert_eq!(read(sign, true), (Vec3::ONE, 0.0, vec![NO_GLOW]));
        let faint = r#""emissiveFactor": [0.01, 0, 0]"#;
        assert_eq!(read(faint, false), (Vec3::ONE, 0.0, vec![NO_GLOW]));
        let image = r#""emissiveFactor": [1, 1, 1], "emissiveTexture": {"index": 0}"#;
        assert_eq!(read(image, false), (Vec3::ONE, 0.0, vec![NO_GLOW_IMAGES]));
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn files_beside_a_model_are_known() {
        assert_eq!(
            without_percents("my%20wood%2Fa%c3%a4.png"),
            "my wood/aä.png"
        );
        assert_eq!(without_percents("100%.png%2"), "100%.png%2");
        let path = write_square("beside", [0, 1, 2, 0, 2, 3]);
        let files = Model::open(&path, None).unwrap().files;
        let beside = |name| Stamp::of(path.with_file_name(name));
        assert_eq!(files, [beside("square.bin"), beside("a.png")]);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn leaves_are_dull_and_let_light_through() {
        let path = write_square("leaf", [0, 1, 2, 0, 2, 3]);
        let text = fs::read_to_string(&path).unwrap();
        let text = text.replace(
            r#""alphaMode": "MASK""#,
            r#""alphaMode": "MASK", "extensions": {"KHR_materials_diffuse_transmission":
                {"diffuseTransmissionFactor": 0.4}, "KHR_materials_specular":
                {"specularTexture": {"index": 0}, "specularFactor": 0.5, "specularColorFactor": [0.5, 0.2, 0.2]}}"#,
        );
        fs::write(&path, text).unwrap();
        let model = Model::open(&path, None).unwrap();
        let leaf = model.pieces[0].parts[0].1;
        assert_eq!((leaf.translucent, leaf.dull), (0.4, 0.75));
        assert_eq!(model.notes.len(), 1);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn images_repeat_on_a_mesh_that_doesnt_say_where_they_go() {
        let path = write_square("tiled", [0, 1, 2, 0, 2, 3]);
        let text = fs::read_to_string(&path).unwrap();
        let model = Model::open(&path, None).unwrap();
        assert!(!model.pieces[0].parts[0].0.tiled);
        fs::write(&path, text.replace(r#", "TEXCOORD_0": 1"#, "")).unwrap();
        let model = Model::open(&path, None).unwrap();
        let mesh = &model.pieces[0].parts[0].0;
        assert!(mesh.tiled);
        // It faces z, the fifth side of a box.
        assert_eq!(mesh.uvs, vec![[5.0, 0.0]; mesh.vertices.len()]);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn broken_files_are_refused() {
        let path = write_square("broken", [0, 1, 2, 0, 2, 9]);
        assert!(Model::open(&path, None).is_err_and(|error| error.contains("doesn't have")));
        let text = fs::read_to_string(&path).unwrap();
        let text = text.replace(r#""mesh": 0,"#, r#""mesh": 0, "children": [0],"#);
        fs::write(&path, text).unwrap();
        assert!(Model::open(&path, None).is_err());
        fs::write(&path, "{").unwrap();
        assert!(Model::open(&path, None).is_err());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        assert!(Model::open(&path, None).is_err());
    }

    #[test]
    fn holes_do_not_darken_leaves() {
        // One green pixel next to three black ones that are cut out.
        let mut pixels = [0; 16];
        pixels[..4].copy_from_slice(&[40, 200, 60, 255]);
        assert_eq!(halved(&pixels, 2, true, true)[..3], [40, 200, 60]);
        // Without holes, all four count.
        assert_eq!(halved(&pixels, 2, true, false)[..3], [20, 100, 30]);
        // Nothing but holes stays as it is.
        let holes = [10, 20, 30, 0].repeat(4);
        assert_eq!(halved(&holes, 2, true, true), [10, 20, 30, 0]);
    }

    #[test]
    fn thin_leaves_stay_solid_in_the_distance() {
        // Every fourth column is solid, which is a quarter of each smaller image too.
        let leaf = |x: u32, _| [0, 0, 0, if x % 16 < 4 { 255 } else { 0 }].into();
        let image = Image::new(RgbaImage::from_fn(64, 64, leaf), true, 0.5);
        for level in 0..3 {
            assert!((solid_part(&image.pixels(level), 0.5, 1.0) - 0.25).abs() < 0.01);
        }
    }

    #[test]
    fn images_get_larger_and_smaller() {
        let image = Image::new(
            RgbaImage::from_fn(4, 4, |x, _| [x as u8 * 80; 4].into()),
            false,
            0.0,
        );
        assert_eq!(image.levels.len(), 3);
        // Even a single pixel takes a block.
        assert!(image.levels.iter().all(|level| level.len() == 16));
        assert_eq!(image.levels_for(2).len(), 2);
        let own = image.pixels(0);
        for size in [8, 16, 32] {
            let larger = image.levels_for(size);
            assert_eq!(larger.len(), size.ilog2() as usize + 1);
            for (level, blocks) in larger.iter().enumerate() {
                let side = size as usize >> level;
                assert_eq!(blocks.len(), side.max(4).pow(2));
                if side > 4 {
                    let expected = repeated::<4>(&own, 4, side / 4);
                    let found = decompress(blocks, side);
                    let mut pairs = found.iter().zip(&expected);
                    assert!(pairs.all(|(a, b)| a.abs_diff(*b) <= 2), "{size} {level}");
                }
            }
        }
    }

    #[test]
    fn tiny_images_start_in_the_corner_of_their_block() {
        // Where graphics cards read them.
        let pixels = [
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [255; 4],
        ];
        let blocks = compress(pixels.as_flattened());
        let block = decompress(&blocks, 4);
        let block = block.as_chunks::<4>().0;
        for (place, pixel) in [0, 1, 4, 5].into_iter().zip(pixels) {
            let pairs = block[place].into_iter().zip(pixel);
            assert!(
                pairs.into_iter().all(|(a, b)| a.abs_diff(b) <= 8),
                "{place}"
            );
        }
        assert_eq!(decompress(&blocks, 2)[4..8], block[1]);
    }

    #[test]
    fn a_cached_image_is_the_same_as_a_new_one() {
        let folder = std::env::temp_dir().join(format!("maximus-images-{}", std::process::id()));
        let cache = TextureCache::new(folder.clone());
        // Not a square, and its size isn't a power of two.
        let image =
            RgbaImage::from_fn(300, 200, |x, y| [x as u8, y as u8, 0, (x + y) as u8].into());
        let expected = Image::new(image.clone(), true, 0.5);
        for is_new in [true, false] {
            let (found, written) = Image::cached(image.clone(), true, 0.5, Some(&cache));
            assert_eq!(written, is_new);
            assert!(found.levels == expected.levels);
        }
        // With other settings it is another image.
        assert!(Image::cached(image.clone(), true, 0.4, Some(&cache)).1);
        assert!(Image::cached(image, false, 0.5, Some(&cache)).1);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn compressed_images_look_the_same() {
        // Large enough for several threads, and with soft changes, edges and see-through parts.
        let pixel = |x: u32, y: u32| {
            let wave = |v: u32, speed: f32| ((v as f32 * speed).sin() * 100.0 + 128.0) as u8;
            let edge = if (x / 37 + y / 23).is_multiple_of(2) {
                40
            } else {
                0
            };
            [
                wave(x, 0.05) - edge.min(28),
                wave(y, 0.03),
                edge,
                wave(x + y, 0.02),
            ]
            .into()
        };
        let original = RgbaImage::from_fn(512, 512, pixel);
        let image = Image::new(original.clone(), true, 0.0);
        assert_eq!(image.levels[0].len() * 4, original.len());
        let found = image.pixels(0);
        let squares = found.iter().zip(original.as_raw());
        let error: f64 = squares
            .map(|(a, b)| f64::from(a.abs_diff(*b)).powi(2))
            .sum();
        let error = (error / original.len() as f64).sqrt();
        assert!(error < 2.0, "{error} of 255");
    }
}
